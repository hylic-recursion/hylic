//! FoldView: per-fold shared state.
//! Borrows PoolState (scoped, not Arc). Owns per-fold atomics.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering, fence};

use super::super::infra::eventcount::EventCount;
use super::super::pool::PoolState;

pub(crate) struct FoldView<'a> {
    pub pool_state: &'a PoolState,
    pub fold_done: AtomicBool,
    pub idle_count: AtomicU32,
    pub n_workers: usize,
}

/// Counted as idle until dropped.
pub(crate) struct Idle<'a>(&'a AtomicU32);

impl Drop for Idle<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

impl FoldView<'_> {
    pub fn event(&self) -> &EventCount {
        &self.pool_state.wake
    }

    /// Before a worker looks for work a last time.
    pub fn going_idle(&self) -> Idle<'_> {
        self.idle_count.fetch_add(1, Ordering::Relaxed);
        fence(Ordering::SeqCst);
        Idle(&self.idle_count)
    }

    /// After a push. The fence pairs with `going_idle`: this thread sees the
    /// worker, or the worker sees the push.
    pub fn notify_idle(&self) {
        fence(Ordering::SeqCst);
        if self.idle_count.load(Ordering::Relaxed) > 0 {
            self.pool_state.wake.notify_one();
        }
    }
}
