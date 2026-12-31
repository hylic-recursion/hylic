//! `SegmentedSlab<T>`: a concurrent bump allocator whose values never move.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::segments::Segments;

pub(crate) struct SegmentedSlab<T> {
    slots: Segments<UnsafeCell<Option<T>>>,
    next: AtomicUsize,
}

// SAFETY: a slot is written once, by the thread that claimed its index.
unsafe impl<T: Send + Sync> Sync for SegmentedSlab<T> {}

impl<T> SegmentedSlab<T> {
    pub fn new() -> Self {
        SegmentedSlab {
            slots: Segments::new(|| UnsafeCell::new(None)),
            next: AtomicUsize::new(0),
        }
    }

    #[inline]
    pub fn alloc(&self, value: T) -> usize {
        let idx = self.next.fetch_add(1, Ordering::Relaxed);
        // SAFETY: idx was just claimed, so the slot is ours.
        unsafe {
            *self.slots.slot(idx).get() = Some(value);
        }
        idx
    }

    /// # Safety
    /// `idx` came from `alloc` on this slab, and is never taken.
    #[inline]
    pub unsafe fn get_ref(&self, idx: usize) -> &T {
        // SAFETY: written by `alloc`, and only read since.
        unsafe { (*self.slots.slot(idx).get()).as_ref() }.expect("allocated")
    }

    /// # Safety
    /// `idx` came from `alloc` on this slab, and is taken once.
    #[inline]
    pub unsafe fn take(&self, idx: usize) -> T {
        // SAFETY: the one access after `alloc`.
        unsafe { (*self.slots.slot(idx).get()).take() }.expect("taken once")
    }
}

#[cfg(test)]
mod tests {
    // SAFETY (throughout this module): every `get_ref` / `take` call
    // reads an index returned by a prior `alloc` on the same slab, so
    // the allocation precondition is locally obvious at each site.
    use super::*;

    #[test]
    fn basic_alloc_and_get() {
        let slab = SegmentedSlab::new();
        let i0 = slab.alloc(42);
        let i1 = slab.alloc(99);
        assert_eq!(unsafe { *slab.get_ref(i0) }, 42);
        assert_eq!(unsafe { *slab.get_ref(i1) }, 99);
    }

    #[test]
    fn alloc_and_take() {
        let slab = SegmentedSlab::new();
        let i0 = slab.alloc(String::from("hello"));
        let i1 = slab.alloc(String::from("world"));
        assert_eq!(unsafe { slab.take(i0) }, "hello");
        assert_eq!(unsafe { slab.take(i1) }, "world");
    }

    #[test]
    fn cross_segment_alloc() {
        let slab = SegmentedSlab::new();
        let mut indices = Vec::new();
        // Allocate across 4 segments (256 elements)
        for i in 0..256u32 {
            indices.push(slab.alloc(i));
        }
        for (i, &idx) in indices.iter().enumerate() {
            assert_eq!(unsafe { *slab.get_ref(idx) }, i as u32);
        }
    }

    #[test]
    fn concurrent_alloc() {
        let slab = std::sync::Arc::new(SegmentedSlab::new());
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));
        let handles: Vec<_> = (0..4)
            .map(|t| {
                let s = slab.clone();
                let b = barrier.clone();
                std::thread::spawn(move || {
                    b.wait();
                    let mut indices = Vec::new();
                    for i in 0..250 {
                        indices.push(s.alloc(t * 1000 + i));
                    }
                    indices
                })
            })
            .collect();
        let all: Vec<Vec<usize>> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        for (t, indices) in all.iter().enumerate() {
            for (i, &idx) in indices.iter().enumerate() {
                assert_eq!(unsafe { *slab.get_ref(idx) }, t * 1000 + i);
            }
        }
    }

    #[test]
    fn concurrent_segment_allocation() {
        // 4 threads all allocate into a fresh slab simultaneously.
        // The first allocs from each thread may race on segment 0.
        for _ in 0..50 {
            let slab = std::sync::Arc::new(SegmentedSlab::new());
            let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));
            let handles: Vec<_> = (0..4)
                .map(|t| {
                    let s = slab.clone();
                    let b = barrier.clone();
                    std::thread::spawn(move || {
                        b.wait();
                        s.alloc(t)
                    })
                })
                .collect();
            let indices: Vec<usize> = handles.into_iter().map(|h| h.join().unwrap()).collect();
            // All indices should be distinct
            let mut sorted = indices.clone();
            sorted.sort();
            sorted.dedup();
            assert_eq!(sorted.len(), 4, "duplicate indices: {:?}", indices);
        }
    }

    #[test]
    fn drop_values() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static DROP_COUNT: AtomicUsize = AtomicUsize::new(0);
        struct Dropper;
        impl Drop for Dropper {
            fn drop(&mut self) {
                DROP_COUNT.fetch_add(1, Ordering::Relaxed);
            }
        }
        DROP_COUNT.store(0, Ordering::Relaxed);
        {
            let slab = SegmentedSlab::new();
            slab.alloc(Dropper);
            slab.alloc(Dropper);
            slab.alloc(Dropper);
        }
        assert_eq!(DROP_COUNT.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn stable_references_across_alloc() {
        // The key invariant: get_ref returns stable references that
        // survive subsequent alloc calls (including cross-segment).
        let slab = SegmentedSlab::new();
        let i0 = slab.alloc(42u64);
        let r0 = unsafe { slab.get_ref(i0) };
        // Allocate enough to trigger new segment allocation
        for i in 1..200 {
            slab.alloc(i);
        }
        // Original reference must still be valid
        assert_eq!(*r0, 42);
    }
}
