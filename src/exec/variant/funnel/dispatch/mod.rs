//! Dispatch: pool↔algorithm bridge. Creates typed state, dispatches to workers.

pub(crate) mod view;
pub(crate) mod worker;

use self::view::FoldView;
use self::worker::{FoldState, WorkerCtx, worker_entry};
use super::Spec;
use super::cps::cont::{ChainNode, Cont, RootCell};
use super::cps::walk::{WalkCtx, execute_task, expand, walk_cps};
use super::infra::arena::Arena;
use super::infra::cont_arena::ContArena;
use super::policy::FunnelPolicy;
use super::policy::queue::{TaskOps, WorkStealing};
use super::policy::wake::WakeStrategy;
use super::pool::{Backoff, Job, PoolState, dispatch};
use crate::{Algebra, Coalgebra};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// Ends the fold for the workers when the caller unwinds: they leave
/// `worker_loop` on `fold_done`, and they are parked until woken.
struct Finishing<'a>(&'a FoldView<'a>);

impl Drop for Finishing<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.fold_done.store(true, Ordering::Release);
            self.0.event().notify_all();
        }
    }
}

// ANCHOR: run_fold
pub(crate) fn run_fold<N, H, R, F, G, P: FunnelPolicy>(
    fold: &F,
    graph: &G,
    heap: H,
    roots: impl FnOnce(&mut dyn FnMut(N)),
    pool_state: &PoolState,
    spec: &Spec<P>,
) -> R
where
    F: Algebra<N, Heap = H, Out = R> + Sync,
    G: Coalgebra<N> + Sync,
    N: Send,
    H: Send,
    R: Send,
{
    let store = P::Queue::create_store(&spec.queue, pool_state.n_threads);
    let chain_arena = Arena::<ChainNode<H, R>>::new();
    let cont_arena = ContArena::<Cont<H, R>>::new();
    let root_cell = RootCell::new();

    let view = FoldView {
        pool_state,
        fold_done: AtomicBool::new(false),
        idle_count: AtomicU32::new(0),
        n_workers: pool_state.n_threads,
    };

    let ctx = WalkCtx {
        fold,
        graph,
        view: &view,
        chain_arena: &chain_arena,
        cont_arena: &cont_arena,
        _policy: std::marker::PhantomData,
    };

    let state = FoldState::<N, H, R, F, G, P> {
        ctx: &ctx,
        store: &store,
    };
    let work = |thread_idx| worker_entry::<N, H, R, F, G, P>(&state, thread_idx);
    let job = Job(&work);

    dispatch(pool_state, &job, || {
        let _finishing = Finishing(&view);
        let caller_idx = view.n_workers;
        let handle = P::Queue::handle(&store, caller_idx);
        let wake_state = Cell::new(P::Wake::init_state(&spec.wake));
        let wctx = WorkerCtx::<N, H, R, F, G, P> {
            ctx: &ctx,
            handle,
            wake_state,
        };

        if let Some((node, cont)) = expand(&wctx, heap, roots, Cont::Root(&root_cell)) {
            walk_cps(&wctx, node, cont);
        }

        let mut backoff = Backoff::new();
        while !root_cell.is_done() {
            if let Some(task) = wctx.handle.try_acquire() {
                execute_task(&wctx, task);
                backoff = Backoff::new();
            } else {
                if pool_state.poisoned.load(Ordering::Acquire) {
                    panic!("a worker panicked; the fold cannot complete");
                }
                backoff.snooze();
            }
        }

        root_cell.take()
    })
}
// ANCHOR_END: run_fold
