//! FoldChain: per-node fold accumulator with a ticket and a streaming sweep.
//!
//! `remaining` is the total minus the deliveries. It is negative until the
//! total is set, and the event that brings it to 0 finalizes. Tickets are
//! AcqRel: the finalizer sees what came before every other ticket.
//!
//! `sweep` holds the cursor and, in its top bit, the gate.

use super::super::pool::Backoff;
use crate::Algebra;
use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicPtr, AtomicUsize, Ordering};

pub const INITIAL_CAP: usize = 8;

// ── SlotCell ─────────────────────────────────────────

struct SlotCell<R> {
    result: UnsafeCell<Option<R>>,
    filled: AtomicBool,
}

impl<R> SlotCell<R> {
    const fn empty() -> Self {
        SlotCell {
            result: UnsafeCell::new(None),
            filled: AtomicBool::new(false),
        }
    }
}

// ── SlotBuf ──────────────────────────────────────────

struct SlotBuf<R> {
    slots: [SlotCell<R>; INITIAL_CAP],
    next: AtomicPtr<OverflowBuf<R>>,
}

impl<R> SlotBuf<R> {
    fn new() -> Self {
        SlotBuf {
            slots: std::array::from_fn(|_| SlotCell::empty()),
            next: AtomicPtr::new(std::ptr::null_mut()),
        }
    }
}

struct OverflowBuf<R> {
    slots: Box<[SlotCell<R>]>,
    next: AtomicPtr<OverflowBuf<R>>,
    capacity: usize,
}

impl<R> OverflowBuf<R> {
    fn new(capacity: usize) -> Self {
        let slots: Vec<SlotCell<R>> = (0..capacity).map(|_| SlotCell::empty()).collect();
        OverflowBuf {
            slots: slots.into_boxed_slice(),
            next: AtomicPtr::new(std::ptr::null_mut()),
            capacity,
        }
    }
}

// ── SlotRef ──────────────────────────────────────────

#[derive(Clone, Copy)]
pub struct SlotRef(pub(crate) usize);

const SWEEPING: usize = 1 << (usize::BITS - 1);

/// Marks the chain done when a sweep unwinds.
struct Unwinding<'a>(&'a AtomicBool);

impl Drop for Unwinding<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.store(true, Ordering::Release);
        }
    }
}

// ANCHOR: fold_chain_struct
pub struct FoldChain<H, R> {
    heap: UnsafeCell<Option<H>>,
    first: SlotBuf<R>,
    appended: AtomicUsize,
    remaining: AtomicIsize,
    sweep: AtomicUsize,
    done: AtomicBool, // finalized
}
// ANCHOR_END: fold_chain_struct

// SAFETY: the heap is the gate holder's, and a slot its writer's until filled.
unsafe impl<H: Send, R: Send> Sync for FoldChain<H, R> {}

impl<H, R> FoldChain<H, R> {
    pub fn new(heap: H) -> Self {
        FoldChain {
            heap: UnsafeCell::new(Some(heap)),
            first: SlotBuf::new(),
            appended: AtomicUsize::new(0),
            remaining: AtomicIsize::new(0),
            sweep: AtomicUsize::new(0),
            done: AtomicBool::new(false),
        }
    }

    /// Called by one thread, the one that visits the node.
    pub fn append_slot(&self) -> SlotRef {
        let index = self.appended.load(Ordering::Relaxed);
        if index >= INITIAL_CAP {
            self.ensure_overflow(index);
        }
        self.appended.store(index + 1, Ordering::Release);
        SlotRef(index)
    }

    // ANCHOR: tickets
    fn deliver_ticket(&self) -> bool {
        self.remaining.fetch_sub(1, Ordering::AcqRel) == 1
    }

    fn total_ticket(&self) -> bool {
        let total = self.appended.load(Ordering::Relaxed) as isize;
        self.remaining.fetch_add(total, Ordering::AcqRel) == -total
    }
    // ANCHOR_END: tickets

    /// Deliver a result, take a ticket, try to sweep.
    /// Returns Some(R) if this call finalized the chain.
    pub fn deliver_and_sweep<N>(
        &self,
        slot: SlotRef,
        result: R,
        fold: &impl Algebra<N, Heap = H, Out = R>,
    ) -> Option<R> {
        let cell = self.slot_at(slot.0);
        // SAFETY: each slot is delivered exactly once (slots come from
        // append_slot + SlotRef, never cloned). The Release store on
        // `filled` publishes the write to whoever sweeps via Acquire.
        unsafe {
            *cell.result.get() = Some(result);
        }
        cell.filled.store(true, Ordering::Release);

        let am_finalizer = self.deliver_ticket();

        if let Some(r) = self.try_sweep(fold) {
            return Some(r);
        }

        if am_finalizer {
            let mut backoff = Backoff::new();
            loop {
                if self.done.load(Ordering::Acquire) {
                    return None;
                }
                if let Some(r) = self.try_sweep(fold) {
                    return Some(r);
                }
                backoff.snooze();
            }
        }

        None
    }

    /// Mark total known, take a ticket, try to sweep.
    /// Returns Some(R) if this call finalized the chain.
    pub fn set_total_and_sweep<N>(&self, fold: &impl Algebra<N, Heap = H, Out = R>) -> Option<R> {
        let am_finalizer = self.total_ticket();

        if let Some(r) = self.try_sweep(fold) {
            return Some(r);
        }

        if am_finalizer {
            let mut backoff = Backoff::new();
            loop {
                if self.done.load(Ordering::Acquire) {
                    return None;
                }
                if let Some(r) = self.try_sweep(fold) {
                    return Some(r);
                }
                backoff.snooze();
            }
        }

        None
    }

    // ── OnFinalize mode: store + ticket only, bulk sweep by last event ──

    /// Deliver a result. If last event: bulk-sweep all, finalize, return Some.
    pub fn deliver_and_finalize<N>(
        &self,
        slot: SlotRef,
        result: R,
        fold: &impl Algebra<N, Heap = H, Out = R>,
    ) -> Option<R> {
        let cell = self.slot_at(slot.0);
        // SAFETY: each slot is delivered exactly once.
        unsafe {
            *cell.result.get() = Some(result);
        }

        self.deliver_ticket().then(|| self.bulk_finalize(fold))
    }

    /// Mark total known. If all deliveries done: bulk finalize.
    pub fn set_total_and_finalize<N>(&self, fold: &impl Algebra<N, Heap = H, Out = R>) -> Option<R> {
        self.total_ticket().then(|| self.bulk_finalize(fold))
    }

    fn bulk_finalize<N>(&self, fold: &impl Algebra<N, Heap = H, Out = R>) -> R {
        self.done.store(true, Ordering::Relaxed);
        // SAFETY: bulk_finalize runs exactly once — chosen by the
        // ticket system as the "last event" thread. No other code
        // touches the heap concurrently (OnFinalize mode does not
        // sweep incrementally).
        let heap = unsafe { &mut *self.heap.get() };
        for pos in 0..self.appended.load(Ordering::Relaxed) {
            // SAFETY: written before its ticket, and read once.
            let result = unsafe { (*self.slot_at(pos).result.get()).take() }.expect("swept once");
            fold.accumulate(heap.as_mut().expect("not finalized"), result);
        }
        fold.finalize(heap.take().expect("finalized once"))
    }

    // ── OnArrival mode: fused sweep (cursor + gate in one word) ──

    /// Try to sweep contiguous filled slots from cursor.
    /// CAS on `sweep` acquires the gate and reads cursor atomically.
    /// Store on `sweep` advances cursor and releases gate in one write.
    fn try_sweep<N>(&self, fold: &impl Algebra<N, Heap = H, Out = R>) -> Option<R> {
        let s = self.sweep.load(Ordering::Relaxed);
        if s & SWEEPING != 0 {
            return None;
        }
        if self
            .sweep
            .compare_exchange(s, s | SWEEPING, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return None;
        }
        if self.done.load(Ordering::Relaxed) {
            self.sweep.store(s, Ordering::Release);
            return None;
        }

        // SAFETY: the SWEEPING gate was just CAS'd by this thread, so
        // we hold exclusive access to the heap for the duration of
        // this function. No other sweeper enters until we Release the
        // gate via the final sweep.store.
        let heap = unsafe { &mut *self.heap.get() };
        let _open = Unwinding(&self.done);
        let mut pos = s; // s is the cursor (SWEEPING bit was 0)
        let complete = self.remaining.load(Ordering::Acquire) == 0;
        let appended = self.appended.load(Ordering::Acquire);

        while pos < appended {
            if !self.slot_at(pos).filled.load(Ordering::Acquire) {
                break;
            }
            // SAFETY: filled=true (Acquire) pairs with the writer's
            // Release, so the slot is fully initialized. The sweep
            // cursor is monotonic — each position is consumed exactly
            // once across all try_sweep invocations.
            let result = unsafe { (*self.slot_at(pos).result.get()).take() }.expect("swept once");
            fold.accumulate(heap.as_mut().expect("not finalized"), result);
            pos += 1;
        }

        if complete {
            self.done.store(true, Ordering::Release);
            let result = fold.finalize(heap.take().expect("finalized once"));
            self.sweep.store(pos, Ordering::Release);
            return Some(result);
        }

        self.sweep.store(pos, Ordering::Release); // advance cursor + release gate
        None
    }

    #[cfg(test)]
    fn is_done(&self) -> bool {
        self.done.load(Ordering::Relaxed)
    }

    fn slot_at(&self, index: usize) -> &SlotCell<R> {
        if index < INITIAL_CAP {
            return &self.first.slots[index];
        }
        let mut remaining = index - INITIAL_CAP;
        let mut ptr = self.first.next.load(Ordering::Acquire);
        loop {
            assert!(!ptr.is_null(), "slot_at: index {} beyond allocated buffers", index);
            // SAFETY: overflow buffers, once installed, are never
            // freed while this FoldChain is live — Drop walks them
            // via &mut self. Acquire load pairs with the Release CAS
            // in ensure_overflow.
            let buf = unsafe { &*ptr };
            if remaining < buf.capacity {
                return &buf.slots[remaining];
            }
            remaining -= buf.capacity;
            ptr = buf.next.load(Ordering::Acquire);
        }
    }

    fn ensure_overflow(&self, idx: usize) {
        let mut covered = INITIAL_CAP;
        let mut tail_next = &self.first.next;
        loop {
            let ptr = tail_next.load(Ordering::Acquire);
            if ptr.is_null() {
                let new_cap = covered;
                let new_buf = Box::into_raw(Box::new(OverflowBuf::new(new_cap)));
                match tail_next.compare_exchange(std::ptr::null_mut(), new_buf, Ordering::AcqRel, Ordering::Acquire) {
                    // SAFETY: CAS Ok transfers ownership of new_buf to
                    // `tail_next`; the box will be freed by Drop.
                    Ok(_) => {
                        covered += new_cap;
                        if idx < covered {
                            return;
                        }
                        tail_next = unsafe { &(*new_buf).next };
                    }
                    // SAFETY (Err): we lost the race, so new_buf is
                    // ours to free. `existing` was installed by the
                    // winner and lives for &self's lifetime.
                    Err(existing) => {
                        unsafe {
                            drop(Box::from_raw(new_buf));
                        }
                        let buf = unsafe { &*existing };
                        covered += buf.capacity;
                        if idx < covered {
                            return;
                        }
                        tail_next = &buf.next;
                    }
                }
            } else {
                // SAFETY: non-null overflow pointers live for &self's
                // lifetime (freed only in Drop via &mut self).
                let buf = unsafe { &*ptr };
                covered += buf.capacity;
                if idx < covered {
                    return;
                }
                tail_next = &buf.next;
            }
        }
    }
}

impl<H, R> Drop for FoldChain<H, R> {
    fn drop(&mut self) {
        let mut ptr = *self.first.next.get_mut();
        while !ptr.is_null() {
            // SAFETY: overflow pointers all come from Box::into_raw
            // in ensure_overflow. &mut self guarantees no concurrent
            // access to the chain.
            let buf = unsafe { Box::from_raw(ptr) };
            ptr = buf.next.load(Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct SumFold;
    impl Algebra<()> for SumFold {
        type Heap = i32;
        type Out = i32;
        fn init(&self, _: &()) -> i32 {
            0
        }
        fn accumulate(&self, h: &mut i32, r: i32) {
            *h += r;
        }
        fn finalize(&self, h: i32) -> i32 {
            h
        }
    }

    #[test]
    fn deliver_then_total() {
        let c = FoldChain::new(0i32);
        let s = c.append_slot();
        assert_eq!(c.deliver_and_sweep(s, 42, &SumFold), None); // total unknown
        assert_eq!(c.set_total_and_sweep(&SumFold), Some(42)); // set_total is last event
    }

    #[test]
    fn total_then_deliver() {
        let c = FoldChain::new(0i32);
        let s = c.append_slot();
        assert_eq!(c.set_total_and_sweep(&SumFold), None); // slot not filled
        assert_eq!(c.deliver_and_sweep(s, 42, &SumFold), Some(42)); // deliver is last event
    }

    #[test]
    fn three_in_order() {
        let c = FoldChain::new(0i32);
        let s0 = c.append_slot();
        let s1 = c.append_slot();
        let s2 = c.append_slot();
        c.set_total_and_sweep(&SumFold);
        c.deliver_and_sweep(s0, 10, &SumFold);
        c.deliver_and_sweep(s1, 20, &SumFold);
        assert_eq!(c.deliver_and_sweep(s2, 30, &SumFold), Some(60));
    }

    #[test]
    fn three_reverse() {
        let c = FoldChain::new(0i32);
        let s0 = c.append_slot();
        let s1 = c.append_slot();
        let s2 = c.append_slot();
        c.set_total_and_sweep(&SumFold);
        c.deliver_and_sweep(s2, 30, &SumFold);
        c.deliver_and_sweep(s1, 20, &SumFold);
        assert_eq!(c.deliver_and_sweep(s0, 10, &SumFold), Some(60));
    }

    #[test]
    fn all_before_total() {
        let c = FoldChain::new(0i32);
        let s0 = c.append_slot();
        let s1 = c.append_slot();
        c.deliver_and_sweep(s0, 10, &SumFold);
        c.deliver_and_sweep(s1, 20, &SumFold);
        assert!(!c.is_done());
        assert_eq!(c.set_total_and_sweep(&SumFold), Some(30));
    }

    #[test]
    fn overflow() {
        let c = FoldChain::new(0i32);
        let slots: Vec<SlotRef> = (0..20).map(|_| c.append_slot()).collect();
        c.set_total_and_sweep(&SumFold);
        let mut last = None;
        for (i, s) in slots.iter().enumerate() {
            last = c.deliver_and_sweep(*s, (i + 1) as i32, &SumFold);
        }
        assert_eq!(last, Some(210));
    }

    #[test]
    fn concurrent_delivery() {
        use std::sync::{Arc, Barrier};
        for _ in 0..200 {
            let c = Arc::new(FoldChain::new(0i32));
            let s0 = c.append_slot();
            let s1 = c.append_slot();
            c.set_total_and_sweep(&SumFold);

            let c2 = c.clone();
            let barrier = Arc::new(Barrier::new(2));
            let b2 = barrier.clone();

            let t = std::thread::spawn(move || {
                b2.wait();
                c2.deliver_and_sweep(s1, 20, &SumFold)
            });
            barrier.wait();
            let r1 = c.deliver_and_sweep(s0, 10, &SumFold);
            let r2 = t.join().unwrap();

            let result = r1.or(r2);
            assert_eq!(result, Some(30), "exactly one delivery must finalize");
        }
    }

    /// Fails under Miri with weaker orderings.
    #[test]
    fn finalizer_sees_every_append() {
        late_appends(FoldChain::deliver_and_finalize, FoldChain::set_total_and_finalize);
        late_appends(FoldChain::deliver_and_sweep, FoldChain::set_total_and_sweep);
    }

    type Chain = FoldChain<i32, i32>;

    fn late_appends(
        deliver: fn(&Chain, SlotRef, i32, &SumFold) -> Option<i32>,
        set_total: fn(&Chain, &SumFold) -> Option<i32>,
    ) {
        const CHILDREN: usize = 10;
        let chain = FoldChain::new(0i32);
        let appended = std::array::from_fn::<_, CHILDREN, _>(|_| AtomicBool::new(false));
        let results: Vec<i32> = std::thread::scope(|s| {
            let deliveries: Vec<_> = (0..CHILDREN)
                .map(|i| {
                    let (chain, appended) = (&chain, &appended);
                    s.spawn(move || {
                        while !appended[i].load(Ordering::Acquire) {
                            std::thread::yield_now();
                        }
                        deliver(chain, SlotRef(i), 1, &SumFold)
                    })
                })
                .collect();
            for flag in &appended {
                chain.append_slot();
                flag.store(true, Ordering::Release);
            }
            let from_total = set_total(&chain, &SumFold);
            let delivered = deliveries.into_iter().map(|d| d.join().unwrap());
            delivered.chain([from_total]).flatten().collect()
        });
        assert_eq!(results, [CHILDREN as i32]);
    }

    #[test]
    fn done_prevents_reentry() {
        let c = FoldChain::new(0i32);
        let s = c.append_slot();
        c.set_total_and_sweep(&SumFold);
        assert_eq!(c.deliver_and_sweep(s, 42, &SumFold), Some(42));
        assert!(c.is_done());
        assert_eq!(c.try_sweep::<()>(&SumFold), None);
    }
}
