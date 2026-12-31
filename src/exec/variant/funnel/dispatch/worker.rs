//! Worker infrastructure: per-worker context, worker loop, job bridge.

use super::super::cps::cont::FunnelTask;
use super::super::cps::walk::{WalkCtx, execute_task};
use super::super::policy::FunnelPolicy;
use super::super::policy::queue::{TaskOps, WorkStealing};
use super::super::policy::wake::WakeStrategy;
use super::view::FoldView;
use crate::{Algebra, Coalgebra};
use std::cell::Cell;
use std::sync::atomic::Ordering;

// ── WorkerCtx (per-worker: shared ctx + queue handle + wake state) ──

pub(crate) struct WorkerCtx<'a, N: Send + 'a, H: Send + 'a, R: Send + 'a, F, G, P: FunnelPolicy> {
    pub(crate) ctx: &'a WalkCtx<'a, F, G, H, R, P>,
    pub(crate) handle: <P::Queue as WorkStealing>::Handle<'a, N, H, R>,
    pub(crate) wake_state: Cell<<P::Wake as WakeStrategy>::State>,
}

impl<
    'a,
    N: Send + 'a,
    H: Send + 'a,
    R: Send + 'a,
    F: Algebra<N, Heap = H, Out = R> + Sync,
    G: Coalgebra<N> + Sync,
    P: FunnelPolicy,
> WorkerCtx<'a, N, H, R, F, G, P>
{
    pub(crate) fn view(&self) -> &FoldView<'a> {
        self.ctx.view_ref()
    }

    // ANCHOR: push_task
    pub(crate) fn push_task(&self, task: FunnelTask<N, H, R>) {
        self.handle.push(task);
        let mut state = self.wake_state.get();
        if P::Wake::should_notify(&mut state) {
            self.view().notify_idle();
        }
        self.wake_state.set(state);
    }
    // ANCHOR_END: push_task

    pub(crate) fn reset_wake(&self) {
        let mut state = self.wake_state.get();
        P::Wake::reset(&mut state);
        self.wake_state.set(state);
    }
}

// ── FoldState ──

pub(crate) struct FoldState<'a, N: Send, H: Send, R: Send, F, G, P: FunnelPolicy> {
    pub(crate) ctx: &'a WalkCtx<'a, F, G, H, R, P>,
    pub(crate) store: &'a <P::Queue as WorkStealing>::Store<N, H, R>,
}

pub(crate) fn worker_entry<N, H, R, F, G, P: FunnelPolicy>(state: &FoldState<'_, N, H, R, F, G, P>, thread_idx: usize)
where
    F: Algebra<N, Heap = H, Out = R> + Sync,
    G: Coalgebra<N> + Sync,
    N: Send,
    H: Send,
    R: Send,
{
    worker_loop::<N, H, R, F, G, P>(state.ctx, state.ctx.view_ref(), state.store, thread_idx);
}

// ── Worker loop ──────────────────────────────────────

// ANCHOR: worker_loop
fn worker_loop<N, H, R, F, G, P: FunnelPolicy>(
    ctx: &WalkCtx<'_, F, G, H, R, P>,
    view: &FoldView<'_>,
    store: &<P::Queue as WorkStealing>::Store<N, H, R>,
    my_idx: usize,
) where
    F: Algebra<N, Heap = H, Out = R> + Sync,
    G: Coalgebra<N> + Sync,
    N: Send,
    H: Send,
    R: Send,
{
    let handle = P::Queue::handle(store, my_idx);
    let wake_state = Cell::new(P::Wake::init_state(&<P::Wake as WakeStrategy>::Spec::default()));
    let wctx = WorkerCtx::<N, H, R, F, G, P> {
        ctx,
        handle,
        wake_state,
    };
    loop {
        if let Some(task) = wctx.handle.try_acquire() {
            execute_task(&wctx, task);
            continue;
        }
        let event = view.event();
        let token = event.prepare();
        if view.fold_done.load(Ordering::Acquire) {
            return;
        }
        if let Some(task) = wctx.handle.try_acquire() {
            execute_task(&wctx, task);
            continue;
        }
        view.idle_count.fetch_add(1, Ordering::Relaxed);
        event.wait(token);
        view.idle_count.fetch_sub(1, Ordering::Relaxed);
    }
}
// ANCHOR_END: worker_loop
