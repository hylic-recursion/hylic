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

pub struct SharedStore<N, H, R> {
    queue: StealQueue<FunnelTask<N, H, R>>,
}

pub struct SharedHandle<'a, N, H, R> {
    queue: &'a StealQueue<FunnelTask<N, H, R>>,
}

impl WorkStealing for Shared {
    type Spec = SharedSpec;
    type Store<N: Send, H: Send, R: Send> = SharedStore<N, H, R>;
    type Handle<'a, N: Send + 'a, H: Send + 'a, R: Send + 'a> = SharedHandle<'a, N, H, R>;

    fn create_store<N: Send, H: Send, R: Send>(_spec: &Self::Spec, _n_workers: usize) -> Self::Store<N, H, R> {
        SharedStore {
            queue: StealQueue::new(),
        }
    }

    fn handle<'a, N: Send + 'a, H: Send + 'a, R: Send + 'a>(
        store: &'a Self::Store<N, H, R>,
        _worker_idx: usize,
    ) -> Self::Handle<'a, N, H, R> {
        SharedHandle { queue: &store.queue }
    }
}

impl<N: Send, H: Send, R: Send> TaskOps<N, H, R> for SharedHandle<'_, N, H, R> {
    fn push(&self, task: FunnelTask<N, H, R>) {
        self.queue.push(task);
    }

    fn try_acquire(&self) -> Option<FunnelTask<N, H, R>> {
        self.queue.steal()
    }
}
