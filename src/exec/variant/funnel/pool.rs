//! Thread pool for the funnel executor.
//!
//! `Pool::with(n, |pool| ...)` — scoped pool via `thread::scope`.
//! Threads join when the closure returns.
//!
//! Per-fold memory (arenas, stores) is NOT pre-allocated. Only threads
//! are shared across folds. Each `run_fold` allocates its own typed state.
//!
//! Fold dispatch is serialized per pool (one fold at a time). Workers
//! run in parallel within each fold. See public-surface/07-pool-concurrency.md.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};

use super::infra::eventcount::EventCount;

// ── Job (type-erased, stack-local) ───────────────────

// ANCHOR: job_struct
#[repr(C)]
pub(crate) struct Job {
    pub call: unsafe fn(*const (), usize),
    pub data: *const (),
}
// ANCHOR_END: job_struct

// SAFETY: Job is a raw fn-pointer + *const (). Soundness is upheld by
// dispatch, which seals the job pointer and latches on `in_job` before
// the Job's referent (stack-local FoldState) can be dropped. See
// dispatch + pool_thread for the full protocol.
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

// ── PoolState ────────────────────────────────────────

// ANCHOR: pool_state
pub(crate) struct PoolState {
    pub shutdown: AtomicBool,
    pub job_ptr: AtomicPtr<()>,
    pub wake: EventCount,
    /// Threads currently between loading job_ptr and returning from
    /// the job call. dispatch waits for this to reach 0 before returning.
    pub in_job: AtomicU32,
    /// A worker unwound out of a job. Its queue may still hold tasks nobody
    /// will pop, so the pool serves no further fold.
    pub poisoned: AtomicBool,
    pub n_threads: usize,
    pub dispatch_lock: Mutex<()>,
}
// ANCHOR_END: pool_state

impl PoolState {
    fn new(n_threads: usize) -> Self {
        PoolState {
            shutdown: AtomicBool::new(false),
            job_ptr: AtomicPtr::new(std::ptr::null_mut()),
            wake: EventCount::new(),
            in_job: AtomicU32::new(0),
            poisoned: AtomicBool::new(false),
            n_threads,
            dispatch_lock: Mutex::new(()),
        }
    }
}

// ── Pool handle ──────────────────────────────────────

/// Handle to a funnel thread pool. Workers are pre-spawned and parked.
/// Per-fold memory (arenas, queue stores) is allocated fresh each fold.
pub struct Pool<'scope> {
    pub(crate) state: &'scope PoolState,
}

impl Pool<'_> {
    /// Scoped pool: spawns `n_workers` threads, calls `f`, joins all threads.
    ///
    /// The workers are told to leave when `f` returns, unwinding included:
    /// `thread::scope` joins every worker before it propagates a panic, and a
    /// parked worker only leaves on `shutdown`.
    pub fn with<R>(n_workers: usize, f: impl for<'s> FnOnce(&Pool<'s>) -> R) -> R {
        let state = PoolState::new(n_workers);
        std::thread::scope(|s| {
            for i in 0..n_workers {
                let state_ref = &state;
                s.spawn(move || pool_thread(state_ref, i));
            }
            let _leaving = Shutdown(&state);
            f(&Pool { state: &state })
        })
    }

    /// Number of worker threads in this pool.
    pub fn n_workers(&self) -> usize {
        self.state.n_threads
    }
}

/// Sets `shutdown` and wakes every worker when dropped.
struct Shutdown<'a>(&'a PoolState);

impl Drop for Shutdown<'_> {
    fn drop(&mut self) {
        self.0.shutdown.store(true, Ordering::Release);
        self.0.wake.notify_all();
    }
}

/// Decrements `in_job` when dropped, so a worker that unwinds out of a job
/// still leaves the job region; a worker that unwinds poisons the pool.
struct Leaving<'a>(&'a PoolState);

impl Drop for Leaving<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.poisoned.store(true, Ordering::Release);
        }
        self.0.in_job.fetch_sub(1, Ordering::Release);
    }
}

/// Seals the job and waits for every worker to leave it when dropped, so
/// the stack-local `Job` and fold state outlive every reference to them,
/// unwinding included. The wait has no limit: leaving it early would free the
/// state under a worker.
struct Sealing<'a>(&'a PoolState);

impl Drop for Sealing<'_> {
    fn drop(&mut self) {
        self.0.job_ptr.store(std::ptr::null_mut(), Ordering::SeqCst);

        let mut backoff = Backoff::new();
        while self.0.in_job.load(Ordering::SeqCst) > 0 {
            backoff.snooze();
        }
    }
}

/// Spins briefly, then yields the core on every further call.
pub(crate) struct Backoff(u32);

impl Backoff {
    pub(crate) fn new() -> Self {
        Backoff(0)
    }

    pub(crate) fn snooze(&mut self) {
        if self.0 < 4096 {
            self.0 += 1;
            std::hint::spin_loop();
        } else {
            std::thread::yield_now();
        }
    }
}

// ANCHOR: dispatch
// CPS lifecycle: publish → body → seal → latch.
// The body just does fold work and returns a result.
// All pool-thread synchronization is dispatch's responsibility.
pub(crate) fn dispatch<R>(state: &PoolState, job: &Job, body: impl FnOnce() -> R) -> R {
    let _guard = state.dispatch_lock.lock().unwrap();
    if state.poisoned.load(Ordering::Acquire) {
        panic!("the pool lost a worker to a panic and serves no further fold");
    }

    // Seal, then latch, when the body returns or unwinds: in_job brackets
    // the entire load-job_ptr → call-worker_entry → return sequence, so
    // in_job==0 guarantees no thread holds a reference to the stack-local
    // Job or FoldState.
    let _sealing = Sealing(state);

    // Publish: make job visible to workers
    state.job_ptr.store(job as *const Job as *mut (), Ordering::Release);
    state.wake.notify_all();

    // Body: caller participates in the fold
    body()
}
// ANCHOR_END: dispatch

// ANCHOR: pool_thread
fn pool_thread(state: &PoolState, thread_idx: usize) {
    let mut last_epoch = 0u32;
    loop {
        loop {
            let token = state.wake.prepare();
            if state.shutdown.load(Ordering::Acquire) {
                return;
            }
            if token.epoch() != last_epoch {
                last_epoch = token.epoch();
                break;
            }
            state.wake.wait(token);
        }
        // The increment and the load of job_ptr here, and the seal and the
        // load of in_job in Sealing, are all SeqCst. In their single order
        // either this load sees the seal, or Sealing sees the increment and
        // waits until this thread has left the job.
        state.in_job.fetch_add(1, Ordering::SeqCst);
        let _leaving = Leaving(state);
        let ptr = state.job_ptr.load(Ordering::SeqCst);
        if !ptr.is_null() {
            // SAFETY: non-null ptr was published by dispatch, which
            // holds the dispatch_lock and keeps the Job until `in_job`
            // returns to zero. The load missed the seal, so by the SeqCst
            // order above Sealing sees the increment and waits: the
            // referent is live.
            let job = unsafe { &*(ptr as *const Job) };
            // SAFETY: `job.call` is the worker_entry function for the
            // matching FoldState; `job.data` is a `*const FoldState<…>`
            // cast erased at the Job boundary. The caller (dispatch)
            // guarantees the FoldState is live for the duration of
            // this call via the same `in_job` latch.
            unsafe {
                (job.call)(job.data, thread_idx);
            }
        }
    }
}
// ANCHOR_END: pool_thread

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    struct LiveFlag {
        alive: AtomicBool,
        violations: AtomicUsize,
    }

    unsafe fn check_live(data: *const (), _thread_idx: usize) {
        let flag = unsafe { &*(data as *const LiveFlag) };
        if !flag.alive.load(Ordering::Acquire) {
            flag.violations.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Regression test for #1: verifies that `dispatch` cannot return (allowing
    /// the caller to invalidate stack-local `Job` / `FoldState` data) while a
    /// worker thread still observes a non-null `job_ptr` and invokes `job.call`.
    ///
    /// Under the pre-fix `Release`/`Acquire` ordering on `job_ptr`/`in_job`,
    /// StoreLoad reordering in `dispatch` on x86-64 TSO (as well as ARM64/RISC-V)
    /// reproduces `violations > 0` in release builds.
    #[test]
    fn dispatch_seal_latch_forbids_worker_access_after_return() {
        let n_workers = std::thread::available_parallelism()
            .map(|n| n.get().clamp(2, 4))
            .unwrap_or(2);
        let flag = LiveFlag {
            alive: AtomicBool::new(false),
            violations: AtomicUsize::new(0),
        };
        let iters: u32 = if cfg!(debug_assertions) { 20_000 } else { 200_000 };

        Pool::with(n_workers, |pool| {
            for i in 0..iters {
                flag.alive.store(true, Ordering::Release);
                let job = Job {
                    call: check_live,
                    data: (&flag as *const LiveFlag) as *const (),
                };
                dispatch(pool.state, &job, || {
                    for _ in 0..(i & 7) {
                        std::hint::spin_loop();
                    }
                });
                flag.alive.store(false, Ordering::Release);
                assert_eq!(
                    flag.violations.load(Ordering::Acquire),
                    0,
                    "worker accessed job data after dispatch() returned (iteration {i})"
                );
            }
        });
    }
}
