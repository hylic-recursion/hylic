//! Work-stealing queue abstraction.
//!
//! Each strategy implements `WorkStealing` with associated types for
//! per-fold resources (Store) and per-worker handles (Handle).
//! The rest of the system interacts through `TaskOps` — push, try_acquire.

#![allow(missing_docs)] // module-level: public items are per-domain/per-policy mirrors of documented primitives

pub mod per_worker;
pub mod shared;

pub use per_worker::PerWorker;
pub use shared::Shared;

use crate::exec::funnel::cps::cont::FunnelTask;

// ANCHOR: task_ops
/// Per-worker task operations. Each WorkStealing::Handle implements this.
pub trait TaskOps<N, H, R> {
    fn push(&self, task: FunnelTask<N, H, R>);
    fn try_acquire(&self) -> Option<FunnelTask<N, H, R>>;
}
// ANCHOR_END: task_ops

// ANCHOR: work_stealing_trait
/// A work-stealing strategy. Associates typed Store and Handle via GATs.
pub trait WorkStealing: 'static {
    type Spec: Copy + Default + Send + Sync;
    type Store<N: Send, H: Send, R: Send>: Send + Sync;
    type Handle<'a, N: Send + 'a, H: Send + 'a, R: Send + 'a>: TaskOps<N, H, R>
    where
        Self: 'a;

    fn create_store<N: Send, H: Send, R: Send>(spec: &Self::Spec, n_workers: usize) -> Self::Store<N, H, R>;

    fn handle<'a, N: Send + 'a, H: Send + 'a, R: Send + 'a>(
        store: &'a Self::Store<N, H, R>,
        worker_idx: usize,
    ) -> Self::Handle<'a, N, H, R>;
}
// ANCHOR_END: work_stealing_trait
