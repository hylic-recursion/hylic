//! PerWorker strategy: Chase-Lev deques + bitmask steal.
//!
//! Each worker owns a deque. Push is local (LIFO, no atomic).
//! Steal uses a bitmask to find non-empty deques, one word per 64.

#![allow(missing_docs)] // module-level: public items are per-domain/per-policy mirrors of documented primitives

use std::sync::atomic::{AtomicU64, Ordering};

use super::{TaskOps, WorkStealing};
use crate::exec::funnel::cps::cont::FunnelTask;
use crate::exec::funnel::infra::deque::WorkerDeque;

pub struct PerWorker;

#[derive(Clone, Copy)]
pub struct PerWorkerSpec {
    pub deque_capacity: usize,
}

impl Default for PerWorkerSpec {
    fn default() -> Self {
        PerWorkerSpec { deque_capacity: 4096 }
    }
}

// SAFETY: POD config struct (one usize), no interior mutability.
unsafe impl Send for PerWorkerSpec {}
unsafe impl Sync for PerWorkerSpec {}

pub struct PerWorkerStore<N, H, R> {
    deques: Vec<WorkerDeque<FunnelTask<N, H, R>>>,
    work_available: Box<[AtomicU64]>,
}

// SAFETY: WorkerDeque<FunnelTask<N,H,R>>: Send+Sync under N,R: Send
// (per its own unsafe impl); AtomicU64 is already Send+Sync.
unsafe impl<N: Send, H, R: Send> Send for PerWorkerStore<N, H, R> {}
unsafe impl<N: Send, H, R: Send> Sync for PerWorkerStore<N, H, R> {}

pub struct PerWorkerHandle<'a, N, H, R> {
    my_deque: &'a WorkerDeque<FunnelTask<N, H, R>>,
    all_deques: &'a [WorkerDeque<FunnelTask<N, H, R>>],
    my_idx: usize,
    work_available: &'a [AtomicU64],
}

impl WorkStealing for PerWorker {
    type Spec = PerWorkerSpec;
    type Store<N: Send + 'static, H: 'static, R: Send + 'static> = PerWorkerStore<N, H, R>;
    type Handle<'a, N: Send + 'static, H: 'static, R: Send + 'static> = PerWorkerHandle<'a, N, H, R>;

    fn create_store<N: Send + 'static, H: 'static, R: Send + 'static>(
        spec: &Self::Spec,
        n_workers: usize,
    ) -> Self::Store<N, H, R> {
        let cap = if spec.deque_capacity == 0 {
            4096
        } else {
            spec.deque_capacity
        };
        PerWorkerStore {
            deques: (0..n_workers + 1).map(|_| WorkerDeque::new(cap)).collect(),
            work_available: (0..=n_workers / 64).map(|_| AtomicU64::new(0)).collect(),
        }
    }

    fn reset_store<N: Send + 'static, H: 'static, R: Send + 'static>(store: &mut Self::Store<N, H, R>) {
        for word in &mut store.work_available[..] {
            *word.get_mut() = 0;
        }
    }

    fn handle<'a, N: Send + 'static, H: 'static, R: Send + 'static>(
        store: &'a Self::Store<N, H, R>,
        worker_idx: usize,
    ) -> Self::Handle<'a, N, H, R> {
        PerWorkerHandle {
            my_deque: &store.deques[worker_idx],
            all_deques: &store.deques,
            my_idx: worker_idx,
            work_available: &store.work_available,
        }
    }
}

// ANCHOR: per_worker_task_ops
impl<N: Send + 'static, H: 'static, R: Send + 'static> TaskOps<N, H, R> for PerWorkerHandle<'_, N, H, R> {
    fn push(&self, task: FunnelTask<N, H, R>) -> Option<FunnelTask<N, H, R>> {
        match self.my_deque.push(task) {
            Ok(()) => {
                self.work_available[self.my_idx / 64].fetch_or(1 << (self.my_idx % 64), Ordering::Relaxed);
                None
            }
            Err(task) => Some(task),
        }
    }

    fn try_acquire(&self) -> Option<FunnelTask<N, H, R>> {
        // Local deque first — LIFO pop, cache-warm, no contention.
        if let Some(task) = self.my_deque.pop() {
            return Some(task);
        }
        // Bitmask-guided steal from other deques.
        for (nth, word) in self.work_available.iter().enumerate() {
            let mut bits = word.load(Ordering::Relaxed);
            if nth == self.my_idx / 64 {
                bits &= !(1 << (self.my_idx % 64));
            }
            while bits != 0 {
                let bit = bits.trailing_zeros() as usize;
                if let Some(task) = self.all_deques[nth * 64 + bit].steal() {
                    return Some(task);
                }
                word.fetch_and(!(1 << bit), Ordering::Relaxed);
                bits &= bits - 1;
            }
        }
        None
    }
}
// ANCHOR_END: per_worker_task_ops

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::funnel::cps::cont::Cont;
    use crate::exec::funnel::cps::cont::RootCell;

    #[test]
    fn every_deque_is_stolen_from() {
        for n_workers in [1, 63, 64, 130] {
            let store = PerWorker::create_store::<usize, (), ()>(&PerWorkerSpec::default(), n_workers);
            let root = RootCell::new();
            for owner in 0..=n_workers {
                let task = FunnelTask::Walk {
                    child: owner,
                    cont: Cont::Root(&root),
                };
                assert!(PerWorker::handle(&store, owner).push(task).is_none());
                let thief = PerWorker::handle(&store, (owner + 1) % (n_workers + 1));
                let Some(FunnelTask::Walk { child, .. }) = thief.try_acquire() else {
                    panic!("nothing to steal from {owner} of {n_workers}");
                };
                assert_eq!(child, owner);
            }
        }
    }
}
