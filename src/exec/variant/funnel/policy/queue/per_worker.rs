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

#[derive(Clone, Copy, Default)]
pub struct PerWorkerSpec;

pub struct PerWorkerStore<N, H, R> {
    deques: Vec<WorkerDeque<FunnelTask<N, H, R>>>,
    work_available: Box<[AtomicU64]>,
}

pub struct PerWorkerHandle<'a, N, H, R> {
    my_deque: &'a WorkerDeque<FunnelTask<N, H, R>>,
    all_deques: &'a [WorkerDeque<FunnelTask<N, H, R>>],
    my_idx: usize,
    work_available: &'a [AtomicU64],
}

impl WorkStealing for PerWorker {
    type Spec = PerWorkerSpec;
    type Store<N: Send, H: Send, R: Send> = PerWorkerStore<N, H, R>;
    type Handle<'a, N: Send + 'a, H: Send + 'a, R: Send + 'a> = PerWorkerHandle<'a, N, H, R>;

    fn create_store<N: Send, H: Send, R: Send>(_spec: &Self::Spec, n_workers: usize) -> Self::Store<N, H, R> {
        PerWorkerStore {
            deques: (0..n_workers + 1).map(|_| WorkerDeque::new()).collect(),
            work_available: (0..=n_workers / 64).map(|_| AtomicU64::new(0)).collect(),
        }
    }

    fn handle<'a, N: Send + 'a, H: Send + 'a, R: Send + 'a>(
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
impl<N: Send, H: Send, R: Send> TaskOps<N, H, R> for PerWorkerHandle<'_, N, H, R> {
    fn push(&self, task: FunnelTask<N, H, R>) {
        self.my_deque.push(task);
        self.work_available[self.my_idx / 64].fetch_or(1 << (self.my_idx % 64), Ordering::Release);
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
                let deque = &self.all_deques[nth * 64 + bit];
                if let Some(task) = deque.steal() {
                    return Some(task);
                }
                // The owner may have pushed before the bit went.
                word.fetch_and(!(1 << bit), Ordering::Acquire);
                if let Some(task) = deque.steal() {
                    word.fetch_or(1 << bit, Ordering::Relaxed);
                    return Some(task);
                }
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

    /// The owner pushes once and leaves it: the thief has to find it.
    #[test]
    fn a_push_during_a_search_is_found() {
        let rounds = if cfg!(miri) { 20 } else { 20_000 };
        for _ in 0..rounds {
            let store = PerWorker::create_store::<usize, (), ()>(&PerWorkerSpec, 1);
            let root = RootCell::new();
            let task = |child| FunnelTask::Walk {
                child,
                cont: Cont::Root(&root),
            };
            let owner = PerWorker::handle(&store, 0);
            owner.push(task(0));
            owner.try_acquire();
            std::thread::scope(|s| {
                let thief = s.spawn(|| PerWorker::handle(&store, 1).try_acquire().is_some());
                owner.push(task(1));
                if !thief.join().unwrap() {
                    assert!(PerWorker::handle(&store, 1).try_acquire().is_some(), "hidden");
                }
            });
        }
    }

    use crate::exec::funnel::cps::cont::Cont;
    use crate::exec::funnel::cps::cont::RootCell;

    #[test]
    fn every_deque_is_stolen_from() {
        for n_workers in [1, 63, 64, 130] {
            let store = PerWorker::create_store::<usize, (), ()>(&PerWorkerSpec, n_workers);
            let root = RootCell::new();
            for owner in 0..=n_workers {
                let task = FunnelTask::Walk {
                    child: owner,
                    cont: Cont::Root(&root),
                };
                PerWorker::handle(&store, owner).push(task);
                let thief = PerWorker::handle(&store, (owner + 1) % (n_workers + 1));
                let Some(FunnelTask::Walk { child, .. }) = thief.try_acquire() else {
                    panic!("nothing to steal from {owner} of {n_workers}");
                };
                assert_eq!(child, owner);
            }
        }
    }
}
