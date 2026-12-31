//! `ContArena<T>`: growable bump-allocated slab for parent continuations.
//!
//! Backed by SegmentedSlab.
//! `Cont::Direct` stores its parent continuation by ContIdx instead of Box.
//! Eliminates the `Box<Cont>` allocation on every single-child node.
//!
//! Unlike Arena, ContArena uses `take()` (move-out) instead of `get()`
//! (shared reference). Every slot is taken once during the fire_cont cascade.

use super::segmented_slab::SegmentedSlab;

/// Index into a ContArena. Copy, no refcount.
#[derive(Clone, Copy)]
pub struct ContIdx(pub usize);

pub(crate) struct ContArena<T>(SegmentedSlab<T>);

// SAFETY: a value is moved in by one thread and out by one.
unsafe impl<T: Send> Sync for ContArena<T> {}

impl<T> ContArena<T> {
    pub fn new() -> Self {
        ContArena(SegmentedSlab::new())
    }

    #[inline]
    pub fn alloc(&self, value: T) -> ContIdx {
        ContIdx(self.0.alloc(value))
    }

    /// Take the value out of the slot (moved out).
    ///
    /// # Safety
    /// Must be called exactly once per allocated slot.
    #[inline]
    pub unsafe fn take(&self, idx: ContIdx) -> T {
        // SAFETY: forwarded to SegmentedSlab::take — same contract
        // (idx allocated, take called exactly once per slot).
        unsafe { self.0.take(idx.0) }
    }
}
