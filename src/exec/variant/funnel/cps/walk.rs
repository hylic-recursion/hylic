//! CPS walk: defunctionalized tasks, streaming sweep.
//!
//! walk_cps is void — delivers results through defunctionalized continuations.
//! fire_cont uses P::Accumulate for compile-time dispatch.
//! fold_done set inside fire_cont(Cont::Root) — CPS completion signal.
//!
//! Generic over P: FunnelPolicy — queue, accumulation, and wake strategies
//! are all resolved at monomorphization time.

use super::super::dispatch::view::FoldView;
use super::super::dispatch::worker::WorkerCtx;
use super::super::infra::arena::{Arena, ArenaIdx};
use super::super::infra::cont_arena::ContArena;
use super::super::policy::FunnelPolicy;
use super::super::policy::accumulate::AccumulateStrategy;
use super::chain::SlotRef;
use super::cont::{ChainNode, Cont, FunnelTask};
use crate::{Algebra, Coalgebra};
use std::sync::atomic::Ordering;

// ── Shared immutable context (created once, passed by &ref) ──
// All references. No raw pointers. Lifetime 'a = run_fold's stack frame.

pub(crate) struct WalkCtx<'a, F, G, H, R, P: FunnelPolicy> {
    pub(crate) fold: &'a F,
    pub(crate) graph: &'a G,
    pub(crate) view: &'a FoldView<'a>,
    pub(crate) chain_arena: &'a Arena<ChainNode<H, R>>,
    pub(crate) cont_arena: &'a ContArena<Cont<H, R>>,
    pub(crate) _policy: std::marker::PhantomData<fn() -> P>,
}

impl<'a, F, G, H, R, P: FunnelPolicy> WalkCtx<'a, F, G, H, R, P> {
    pub(crate) fn fold_ref(&self) -> &'a F {
        self.fold
    }
    pub(crate) fn graph_ref(&self) -> &'a G {
        self.graph
    }
    pub(crate) fn view_ref(&self) -> &'a FoldView<'a> {
        self.view
    }
    pub(crate) fn chain_arena(&self) -> &'a Arena<ChainNode<H, R>> {
        self.chain_arena
    }
    pub(crate) fn cont_arena(&self) -> &'a ContArena<Cont<H, R>> {
        self.cont_arena
    }
}

// ANCHOR: fire_cont
pub(crate) fn fire_cont<N, H, R, F, G, P: FunnelPolicy>(
    ctx: &WalkCtx<'_, F, G, H, R, P>,
    mut cont: Cont<H, R>,
    mut result: R,
) where
    F: Algebra<N, Heap = H, Out = R> + Sync,
    G: Coalgebra<N> + Sync,
    N: Send,
    H: Send,
    R: Send,
{
    loop {
        match cont {
            Cont::Root(cell_ptr) => {
                // SAFETY: cell_ptr points to stack-local RootCell in run_fold.
                // dispatch waits for this thread before run_fold returns.
                let cell = unsafe { &*cell_ptr };
                cell.set(result);
                let view = ctx.view_ref();
                view.fold_done.store(true, Ordering::Release);
                view.event().notify_all();
                return;
            }
            Cont::Direct { mut heap, parent_idx } => {
                let fold = ctx.fold_ref();
                fold.accumulate(&mut heap, result);
                result = fold.finalize(heap);
                // SAFETY: parent_idx came from cont_arena.alloc in
                // walk_cps; Direct conts are consumed exactly once
                // (the child's fire_cont path), so this take is the
                // sole reader.
                cont = unsafe { ctx.cont_arena().take(parent_idx) };
            }
            Cont::Slot { node: node_idx, slot } => {
                let arena = ctx.chain_arena();
                // SAFETY: node_idx came from chain_arena.alloc in
                // walk_cps and outlives every Cont::Slot that holds it
                // (arena is freed by run_fold after all workers join).
                let node = unsafe { arena.get(node_idx) };
                let fold = ctx.fold_ref();
                let delivered = P::Accumulate::deliver(&node.chain, slot, result, fold);
                match delivered {
                    Some(finalized) => {
                        cont = node.take_parent_cont();
                        result = finalized;
                    }
                    None => return,
                }
            }
        }
    }
}
// ANCHOR_END: fire_cont

// ANCHOR: walk_cps
pub(crate) fn walk_cps<N, H, R, F, G, P: FunnelPolicy>(wctx: &WorkerCtx<N, H, R, F, G, P>, node: N, cont: Cont<H, R>)
where
    F: Algebra<N, Heap = H, Out = R> + Sync,
    G: Coalgebra<N> + Sync,
    N: Send,
    H: Send,
    R: Send,
{
    let mut next = Some((node, cont));
    while let Some((node, cont)) = next {
        let heap = wctx.ctx.fold_ref().init(&node);
        next = expand(wctx, heap, |f| wctx.ctx.graph_ref().visit(&node, f), cont);
    }
}

/// Pushes every child but the first, which it returns.
pub(crate) fn expand<N, H, R, F, G, P: FunnelPolicy>(
    wctx: &WorkerCtx<N, H, R, F, G, P>,
    heap: H,
    children: impl FnOnce(&mut dyn FnMut(N)),
    cont: Cont<H, R>,
) -> Option<(N, Cont<H, R>)>
where
    F: Algebra<N, Heap = H, Out = R> + Sync,
    G: Coalgebra<N> + Sync,
    N: Send,
    H: Send,
    R: Send,
{
    let ctx = wctx.ctx;
    let fold = ctx.fold_ref();
    let mut own = Some((heap, cont));
    let mut first: Option<N> = None;
    let mut chain: Option<(ArenaIdx, &ChainNode<H, R>)> = None;

    wctx.reset_wake();
    children(&mut |child: N| {
        if first.is_none() {
            first = Some(child);
            return;
        }
        let (idx, node) = *chain.get_or_insert_with(|| {
            let (heap, cont) = own.take().expect("moved once");
            let idx = ctx.chain_arena().alloc(ChainNode::new(heap, cont));
            // SAFETY: idx was just allocated, and nodes are never taken.
            let node = unsafe { ctx.chain_arena().get(idx) };
            node.chain.append_slot();
            (idx, node)
        });
        let slot = node.chain.append_slot();
        wctx.push_task(FunnelTask::Walk {
            child,
            cont: Cont::Slot { node: idx, slot },
        });
    });

    match (first, own, chain) {
        (None, Some((heap, cont)), _) => {
            fire_cont::<N, H, R, F, G, P>(ctx, cont, fold.finalize(heap));
            None
        }
        (Some(child), Some((heap, parent)), _) => {
            let parent_idx = ctx.cont_arena().alloc(parent);
            Some((child, Cont::Direct { heap, parent_idx }))
        }
        (Some(child), None, Some((node, chain_node))) => {
            // The first child has not delivered, so this is never the last event.
            let finalized = P::Accumulate::set_total(&chain_node.chain, fold);
            debug_assert!(finalized.is_none());
            Some((child, Cont::Slot { node, slot: SlotRef(0) }))
        }
        _ => unreachable!("a second child has a first"),
    }
}
// ANCHOR_END: walk_cps

// ANCHOR: execute_task
pub(crate) fn execute_task<N, H, R, F, G, P: FunnelPolicy>(
    wctx: &WorkerCtx<N, H, R, F, G, P>,
    task: FunnelTask<N, H, R>,
) where
    F: Algebra<N, Heap = H, Out = R> + Sync,
    G: Coalgebra<N> + Sync,
    N: Send,
    H: Send,
    R: Send,
{
    match task {
        FunnelTask::Walk { child, cont } => walk_cps(wctx, child, cont),
    }
}
// ANCHOR_END: execute_task
