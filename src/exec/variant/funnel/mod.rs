//! Funnel: bare-metal CPS parallel hylomorphism executor.
//!
//! Generic over P: FunnelPolicy, which bundles three behavioral axes:
//! - Queue topology (PerWorker, Shared)
//! - Accumulation strategy (OnArrival, OnFinalize)
//! - Wake policy (EveryPush, OncePerBatch, EveryK)
//!
//! All axes are monomorphized. Zero runtime overhead for strategy dispatch.

#![allow(missing_docs)] // module-level: public items are per-domain/per-policy mirrors of documented primitives

pub(crate) mod cps;
pub(crate) mod dispatch;
pub(crate) mod infra;
pub mod policy;
pub mod pool;

pub use infra::steal_queue::StealQueue;
pub use policy::{accumulate, queue, wake};
pub use pool::Pool;

use super::super::{Each, Executor};
use crate::{Algebra, Coalgebra};
use accumulate::AccumulateStrategy;
use policy::FunnelPolicy;
use queue::WorkStealing;
use wake::WakeStrategy;

// ANCHOR: funnel_spec
pub struct Spec<P: FunnelPolicy = policy::Default> {
    /// Pool size for `.run()` and `.session()`. Not consulted when
    /// attaching to an explicit pool via `.attach()`.
    pub default_pool_size: usize,
    pub queue: <P::Queue as WorkStealing>::Spec,
    pub accumulate: <P::Accumulate as AccumulateStrategy>::Spec,
    pub wake: <P::Wake as WakeStrategy>::Spec,
}
// ANCHOR_END: funnel_spec

impl<P: FunnelPolicy> Clone for Spec<P> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<P: FunnelPolicy> Copy for Spec<P> {}

impl<P: FunnelPolicy> std::fmt::Debug for Spec<P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Spec")
            .field("default_pool_size", &self.default_pool_size)
            .finish()
    }
}

impl<P: FunnelPolicy> std::fmt::Debug for Session<'_, P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("n_workers", &self.pool_state.n_threads)
            .finish()
    }
}

// ── Default constructor (THE one source of defaults) ──

impl Spec<policy::Default> {
    pub fn default(n_workers: usize) -> Self {
        Spec {
            default_pool_size: n_workers,
            queue: queue::per_worker::PerWorkerSpec,
            accumulate: accumulate::on_finalize::OnFinalizeSpec,
            wake: wake::every_push::EveryPushSpec,
        }
    }
}

// ── Named presets (transformations of default) ────

impl Spec<policy::PerWorkerArrival> {
    pub fn for_perworker_arrival(n_workers: usize) -> Self {
        Spec::default(n_workers).with_accumulate::<accumulate::OnArrival>(accumulate::on_arrival::OnArrivalSpec)
    }
}

impl Spec<policy::SharedDefault> {
    pub fn for_shared_default(n_workers: usize) -> Self {
        Spec::default(n_workers).with_queue::<queue::Shared>(queue::shared::SharedSpec)
    }
}

impl Spec<policy::WideLight> {
    pub fn for_wide_light(n_workers: usize) -> Self {
        Spec::default(n_workers)
            .with_queue::<queue::Shared>(queue::shared::SharedSpec)
            .with_accumulate::<accumulate::OnArrival>(accumulate::on_arrival::OnArrivalSpec)
    }
}

impl Spec<policy::LowOverhead> {
    pub fn for_low_overhead(n_workers: usize) -> Self {
        Spec::default(n_workers).with_wake::<wake::OncePerBatch>(wake::once_per_batch::OncePerBatchSpec)
    }
}

impl Spec<policy::HighThroughput> {
    pub fn for_high_throughput(n_workers: usize) -> Self {
        Spec::default(n_workers).with_wake::<wake::EveryK<4>>(wake::every_k::EveryKSpec)
    }
}

impl Spec<policy::StreamingWide> {
    pub fn for_streaming_wide(n_workers: usize) -> Self {
        Spec::default(n_workers)
            .with_queue::<queue::Shared>(queue::shared::SharedSpec)
            .with_accumulate::<accumulate::OnArrival>(accumulate::on_arrival::OnArrivalSpec)
            .with_wake::<wake::OncePerBatch>(wake::once_per_batch::OncePerBatchSpec)
    }
}

impl Spec<policy::DeepNarrow> {
    pub fn for_deep_narrow(n_workers: usize) -> Self {
        Spec::default(n_workers)
            .with_queue::<queue::PerWorker>(queue::per_worker::PerWorkerSpec)
            .with_wake::<wake::EveryK<2>>(wake::every_k::EveryKSpec)
    }
}

impl<P: FunnelPolicy> Spec<P> {
    pub fn new(
        n_workers: usize,
        queue: <P::Queue as WorkStealing>::Spec,
        accumulate: <P::Accumulate as AccumulateStrategy>::Spec,
        wake: <P::Wake as WakeStrategy>::Spec,
    ) -> Self {
        Spec {
            default_pool_size: n_workers,
            queue,
            accumulate,
            wake,
        }
    }
}

// ── Running ─────────────────────────────────────────

impl<P: FunnelPolicy> Spec<P> {
    /// An executor on a pool that exists.
    pub fn attach<'p>(self, pool: &Pool<'p>) -> Session<'p, P> {
        Session {
            pool_state: pool.state,
            spec: self,
        }
    }

    /// An executor on a pool of its own, for as long as `f` runs.
    pub fn session<T>(self, f: impl for<'p> FnOnce(&Session<'p, P>) -> T) -> T {
        Pool::with(self.default_pool_size, |pool| f(&self.attach(pool)))
    }
}

// ANCHOR: funnel_session
/// A `Spec` on a pool.
///
/// It refuses what cannot cross threads, in a closure or as a heap:
///
/// ```compile_fail,E0277
/// # use hylic::prelude::*; use std::rc::Rc;
/// let one = Rc::new(1);
/// let h = hylo(treeish(|n: &u64| 0..*n), fold(move |_: &u64| *one, |h: &mut i32, r: i32| *h += r, |h| h));
/// h.run(&funnel::Spec::default(2), 3);
/// ```
///
/// ```compile_fail,E0277
/// # use hylic::prelude::*; use std::rc::Rc;
/// let h = hylo(treeish(|n: &u64| 0..*n), fold(|n: &u64| Rc::new(*n), |_: &mut Rc<u64>, _: u64| {}, |h: Rc<u64>| *h));
/// h.run(&funnel::Spec::default(2), 3);
/// ```
pub struct Session<'p, P: FunnelPolicy = policy::Default> {
    pool_state: &'p pool::PoolState,
    spec: Spec<P>,
}
// ANCHOR_END: funnel_session

// ANCHOR: funnel_bounds
impl<N, G, A, P> Executor<N, G, A> for Session<'_, P>
where
    N: Send,
    G: Coalgebra<N> + Sync,
    A: Algebra<N> + Sync,
    A::Heap: Send,
    A::Out: Send,
    P: FunnelPolicy,
{
    fn forest(&self, graph: &G, algebra: &A, heap: A::Heap, roots: &mut Each<N>) -> A::Out {
        dispatch::run_fold::<N, _, _, _, _, P>(algebra, graph, heap, roots, self.pool_state, &self.spec)
    }
}
// ANCHOR_END: funnel_bounds

/// A pool for this one run.
impl<N, G, A, P> Executor<N, G, A> for Spec<P>
where
    N: Send,
    G: Coalgebra<N> + Sync,
    A: Algebra<N> + Sync,
    A::Heap: Send,
    A::Out: Send,
    P: FunnelPolicy,
{
    fn forest(&self, graph: &G, algebra: &A, heap: A::Heap, roots: &mut Each<N>) -> A::Out {
        self.session(|s| s.forest(graph, algebra, heap, roots))
    }
}

#[cfg(test)]
mod tests;
