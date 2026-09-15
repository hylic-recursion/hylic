# 16 — Pool: scoped fork-join over WorkPool

**Problem.** A tree-aware parallel executor that beats Rayon for
hylic-shaped workloads by exploiting tree structure (fork-depth limits,
branching-factor cutoffs) and avoiding Rayon's global pool. Lives in the
`hylic-parallel-lifts` crate as `WorkPool` (the scoped pool), `PoolExecView`
(per-execution view), `ViewHandle` (cloneable submitter), and
`fork_join_map` (recursive binary-split parallel map). Together they
underpin `ParLazy`'s phase-2 evaluation and `ParEager`'s
continuation-passing fold.

## Minified Rust problem statement

`hylic-parallel-lifts/src/pool.rs:24`:

```rust,ignore
pub struct WorkPoolSpec {
    pub n_workers: usize,
}

pub struct WorkPool {
    pub(crate) views: Arc<Mutex<Vec<Arc<StealQueue<TaskRef>>>>>,
    pub(crate) signal: Arc<WakeSignal>,
    shutdown: AtomicBool,
}

impl WorkPool {
    pub fn with<R>(spec: WorkPoolSpec, f: impl FnOnce(&Arc<Self>) -> R) -> R {
        /* std::thread::scope spawns workers, ShutdownGuard wakes them on drop */
    }
}
```

`hylic-parallel-lifts/src/view.rs:65`:

```rust,ignore
pub struct PoolExecView {
    deque: Arc<StealQueue<TaskRef>>,
    signal: Arc<WakeSignal>,
    views: Arc<Mutex<Vec<Arc<StealQueue<TaskRef>>>>>,
}

impl PoolExecView {
    pub fn join<A: Send, B: Send>(
        &self,
        f1: impl FnOnce() -> A + Send,
        f2: impl FnOnce() -> B + Send,
    ) -> (A, B) { /* push f2 as TaskSlot; run f1 inline; race */ }
}
```

## Scoped fork-join: WorkPool::with

`WorkPool::with(spec, |pool| ...)` spawns `n_workers` threads in a
`std::thread::scope`, runs the user closure with `&Arc<Self>`, and
joins all threads at scope exit. The shutdown protocol
(`hylic-parallel-lifts/src/pool.rs:52`):

```rust,ignore
struct ShutdownGuard<'a>(&'a WorkPool);
impl Drop for ShutdownGuard<'_> {
    fn drop(&mut self) {
        {
            let _guard = self.0.signal.lock.lock().unwrap();
            self.0.shutdown.store(true, Ordering::Release);
        }
        self.0.signal.wake_all();
    }
}
```

The shutdown store is held under the condvar mutex to close the
lost-wakeup window between a worker's "is shutdown set?" check and its
`condvar.wait`. Without that, a worker entering `wait` after the
publisher checks the flag but before calling `wake_all` would miss the
wakeup and block forever.

## PoolExecView: per-execution view

A view registers a fresh `StealQueue<TaskRef>` into the pool's
`views: Arc<Mutex<Vec<...>>>`. Workers steal across views — multiple
concurrent executions on the same pool naturally compose. The view's
`Drop` impl (`hylic-parallel-lifts/src/view.rs:152`) `swap_remove`s the
deque from the pool's view list (matching by `Arc::as_ptr`) so workers
stop trying to steal from an unregistered queue.

## join: stack-scoped ownership race

`PoolExecView::join` (`hylic-parallel-lifts/src/view.rs:83`):

```rust,ignore
pub fn join<A: Send, B: Send>(
    &self,
    f1: impl FnOnce() -> A + Send,
    f2: impl FnOnce() -> B + Send,
) -> (A, B) {
    let slot = TaskSlot::new(f2);
    let pos = self.deque.push(slot.as_task_ref());
    self.signal.wake_one();

    let result_a = catch_unwind(AssertUnwindSafe(f1));

    if self.deque.try_reclaim(pos) {
        slot.run_locally();
    } else {
        while !slot.is_done() {
            if !self.help_once() {
                std::hint::spin_loop();
            }
        }
    }

    let b = slot.take_result();
    match result_a {
        Ok(a) => (a, b),
        Err(e) => resume_unwind(e),
    }
}
```

`TaskSlot<F, R>` is allocated on the caller's stack — no heap. A
`TaskRef` (data pointer + monomorphised execute fn) is pushed onto the
deque; the publisher then runs `f1` inline. After `f1` returns, the
publisher races a worker for ownership of the `TaskSlot` via
`StealQueue::try_reclaim(pos)`. If the publisher wins, it runs `f2`
locally. If a worker won, the publisher cooperatively `help_once` until
the worker signals done. This is the same StackJob pattern as Rayon's
`join`; the safety argument lives in
`hylic-parallel-lifts/src/task_ref.rs:10`.

## Tree-aware fork cutoff: fork_join_map

`hylic-parallel-lifts/src/fork_join.rs:24`:

```rust,ignore
pub fn fork_join_map<T, R: Send, F: Fn(&T) -> R + Send + Sync>(
    view: &PoolExecView, items: &[T], f: &F,
    depth: usize, max_depth: usize,
) -> Vec<R> { /* recurses into binary-split inner */ }

fn fork_join_map_inner<...>(view: &PoolExecView, items: &SyncRef<'_, [T]>, ...)
    -> Vec<R> {
    if items.len() <= 1 || depth >= max_depth {
        return items.iter().map(|x| f(x)).collect();
    }
    let mid = items.len() / 2;
    let (l, r) = view.join(
        || fork_join_map_inner(view, &SyncRef(&items[..mid]), f, depth+1, max_depth),
        || fork_join_map_inner(view, &SyncRef(&items[mid..]), f, depth+1, max_depth),
    );
    let mut result = l; result.extend(r); result
}
```

Bounded `max_depth` keeps the task graph predictable. At the bottom (depth
hits the limit, or the slice is one element), the recursion cuts to a
sequential `iter().map`. The combination "fork at top levels, recurse
inline at bottom" is what makes this beat Rayon on deep narrow trees:
Rayon's parallel iterator would enqueue at every level, paying steal-queue
synchronisation overhead at depths where no work remains.

## Completion<R> and Collector<H, R>

Used by ParEager (see doc 15). `hylic-parallel-lifts/src/completion.rs:15`:

```rust,ignore
pub(crate) struct Completion<R> {
    inner: Arc<CompletionInner<R>>,
}

struct CompletionInner<R> {
    result: Mutex<Option<R>>,
    parent: Mutex<Option<Box<dyn FnOnce(R) + Send>>>,
}
```

`set(value)` stores the result *and* calls the parent callback in the
same critical section. `attach_parent` either fires immediately (result
already present) or stashes for `set` to fire. `wait(handle)`
cooperatively pumps tasks via `handle.help_once()` until the result
lands — `hylic-parallel-lifts/src/completion.rs:58`:

```rust,ignore
pub(crate) fn wait(&self, handle: impl TaskSubmitter) -> R {
    loop {
        if let Some(r) = self.get() { return r; }
        if !handle.help_once() { std::hint::spin_loop(); }
    }
}
```

`Collector<H, R>` (in `lift/eager.rs`) wires `parent_completion:
Completion<R>` to its children's deliveries; the last `child_done`
caller runs the parent's accumulate+finalize on its own thread — no
further pool submission for interior nodes.

## StealQueue internals: monotonic, no pop

`WorkPool` is built on `hylic::exec::funnel::StealQueue`
(`hylic/src/exec/variant/funnel/infra/steal_queue/mod.rs:17`). Both
`bottom` and `top` are monotonic — `push` increments bottom (line `:34`),
`steal` advances top. There is no `pop`; the publisher cannot take items
back. To "cancel" a published item the publisher calls
`try_reclaim(pos)`, which CAS-flips the slot AVAILABLE→RECLAIMED
(`hylic/src/exec/variant/funnel/infra/steal_queue/mod.rs:101`). The race
lives on the slot, not the deque endpoint: workers CAS AVAILABLE→STOLEN,
publisher CAS-es AVAILABLE→RECLAIMED, exactly one wins. The four slot
states (EMPTY, AVAILABLE, STOLEN, RECLAIMED) form an acyclic transition
graph — no Chase-Lev "bottom-going-both-ways" race because there is no
pop.

## Difference vs Funnel

Funnel (doc 5) is a single-traversal CPS hylomorphism: unfold and fold
fused, no tree materialised, work-stealing happens at fold-cell granularity.
Pool is structural fork-join over a known-shape: `treeish.apply` collects
children into a `Vec`, then `fork_join_map` parallelises over the slice.
The two share the underlying `StealQueue<TaskRef>` and condvar-based
worker-parking primitive (`WakeSignal` —
`hylic-parallel-lifts/src/pool.rs:11`); they differ in *what* gets
queued. Funnel queues fold-continuation tickets; Pool queues raw closures
via `TaskRef`. Funnel uses a sweeping CAS gate (doc 7) for cross-worker
synchronisation; Pool uses simple per-slot CAS plus `Completion` for
join-style sync.

## See also

- [05 — Funnel executor](./05-funnel-executor.md): the alternative
  parallel architecture and its design tradeoffs.
- [06 — Funnel policies](./06-funnel-policies.md): how Funnel parameterises
  its pool versus Pool's `WorkPoolSpec`.
- [07 — CPS walk and FoldChain rake](./07-cps-walk-foldchain.md): the
  Funnel sync primitive that Pool replaces with `Completion`.
- [15 — Parallel lifts](./15-parallel-lifts.md): the consumers of this
  pool — ParLazy and ParEager.
- [19 — Accepted debts](./19-accepted-debts.md): the `unsafe Send` on
  `TaskRef` and the per-slot CAS state machine.
- `hylic-docs/book/src/cookbook/parallel_execution.md`: user-facing
  parallel recipes.
- `hylic-docs/book/src/cookbook/zero_cost_performance.md`: when to pick
  Pool vs Funnel.
- `hylic-docs/book/src/executor-design/`: lower-level design notes for
  the StealQueue and pool architecture.
