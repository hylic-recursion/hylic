//! Shared strategy: single StealQueue for all workers.
//!
//! All threads push to one queue. All threads steal from it.
//! No per-worker deques. No bitmask. Simple and contention-friendly
//! for small trees.

#![allow(missing_docs)] // module-level: public items are per-domain/per-policy mirrors of documented primitives

use super::{TaskOps, WorkStealing};
use crate::exec::funnel::cps::cont::FunnelTask;
use crate::exec::funnel::infra::steal_queue::StealQueue;

pub struct Shared;

#[derive(Clone, Copy, Default)]
pub struct SharedSpec;

// SAFETY: unit spec with no fields — trivially thread-safe.
unsafe impl Send for SharedSpec {}
unsafe impl Sync for SharedSpec {}

pub struct SharedStore<N, H, R> {
    queue: StealQueue<FunnelTask<N, H, R>>,
}

// SAFETY: StealQueue<FunnelTask<N,H,R>> is Send+Sync when the item is
// Send; FunnelTask<N,H,R>: Send when N,R: Send (per its own unsafe impl
// on FunnelTask).
unsafe impl<N: Send, H, R: Send> Send for SharedStore<N, H, R> {}
unsafe impl<N: Send, H, R: Send> Sync for SharedStore<N, H, R> {}

pub struct SharedHandle<'a, N, H, R> {
    queue: &'a StealQueue<FunnelTask<N, H, R>>,
}

impl WorkStealing for Shared {
    type Spec = SharedSpec;
    type Store<N: Send + 'static, H: 'static, R: Send + 'static> = SharedStore<N, H, R>;
    type Handle<'a, N: Send + 'static, H: 'static, R: Send + 'static> = SharedHandle<'a, N, H, R>;

    fn create_store<N: Send + 'static, H: 'static, R: Send + 'static>(
        _spec: &Self::Spec,
        _n_workers: usize,
    ) -> Self::Store<N, H, R> {
        SharedStore {
            queue: StealQueue::new(),
        }
    }

    fn reset_store<N: Send + 'static, H: 'static, R: Send + 'static>(store: &mut Self::Store<N, H, R>) {
        // StealQueue is monotonic — can't reset indices. Create a new one.
        store.queue = StealQueue::new();
    }

    fn handle<'a, N: Send + 'static, H: 'static, R: Send + 'static>(
        store: &'a Self::Store<N, H, R>,
        _worker_idx: usize,
    ) -> Self::Handle<'a, N, H, R> {
        SharedHandle {
            queue: &store.queue,
        }
    }
}

impl<N: Send + 'static, H: 'static, R: Send + 'static> TaskOps<N, H, R> for SharedHandle<'_, N, H, R> {
    fn push(&self, task: FunnelTask<N, H, R>) -> Option<FunnelTask<N, H, R>> {
        self.queue.push(task);
        None // StealQueue grows via segments, never full.
    }

    fn try_acquire(&self) -> Option<FunnelTask<N, H, R>> {
        self.queue.steal()
    }
}
