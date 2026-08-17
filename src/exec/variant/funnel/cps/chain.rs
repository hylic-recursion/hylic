//! FoldChain: per-node fold accumulator with packed-ticket streaming sweep.
//!
//! Ticket system: `state: AtomicU64` packs events_done (low 32) and total
//! (high 32). Each event's fetch_add atomically reads both and writes its
//! contribution. Exactly one event sees the complete state — the finalizer.
//!
//! Streaming sweep: `sweep: AtomicU32` fuses cursor (bits 0-30) and sweep
//! gate (bit 31) into one word. CAS sets the gate and reads cursor
//! atomically. Store advances cursor and releases gate in one write.
//! No separate sweeping flag, no separate cursor store.

use crate::ops::FoldOps;
use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering};

pub const INITIAL_CAP: usize = 8;

// ── SlotCell ─────────────────────────────────────────

struct SlotCell<R> {
    result: UnsafeCell<MaybeUninit<R>>,
    filled: AtomicBool,
}

impl<R> SlotCell<R> {
    const fn empty() -> Self {
        SlotCell {
            result: UnsafeCell::new(MaybeUninit::uninit()),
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
pub struct SlotRef(pub(crate) u32);
unsafe impl Send for SlotRef {}
unsafe impl Sync for SlotRef {}

// ANCHOR: state_packing
fn pack_total(total: u32) -> u64 {
    (total as u64) << 32
}
fn unpack(state: u64) -> (u32, u32) {
    (state as u32, (state >> 32) as u32)
}
// ANCHOR_END: state_packing

/// Bit 31 of `sweep`: gate flag. Set = someone is sweeping the heap.
const SWEEPING: u32 = 1 << 31;

// ANCHOR: fold_chain_struct
pub struct FoldChain<H, R> {
    heap: UnsafeCell<H>,
    first: SlotBuf<R>,
    appended: AtomicU32,
    state: AtomicU64, // low32: events_done, high32: total (0=unknown)
    sweep: AtomicU32, // bit31: sweeping gate, bits 0-30: cursor position
    done: AtomicBool, // finalized
}
// ANCHOR_END: fold_chain_struct

unsafe impl<H, R: Send> Send for FoldChain<H, R> {}
unsafe impl<H, R: Send> Sync for FoldChain<H, R> {}

impl<H, R> FoldChain<H, R> {
    pub fn new(heap: H) -> Self {
        FoldChain {
            heap: UnsafeCell::new(heap),
            first: SlotBuf::new(),
            appended: AtomicU32::new(0),
            state: AtomicU64::new(0),
            sweep: AtomicU32::new(0),
            done: AtomicBool::new(false),
        }
    }

    pub fn append_slot(&self) -> SlotRef {
        let index = self.appended.fetch_add(1, Ordering::Relaxed);
        if (index as usize) >= INITIAL_CAP {
            self.ensure_overflow(index as usize);
        }
        SlotRef(index)
    }

    /// Deliver a result, take a ticket, try to sweep.
    /// Returns Some(R) if this call finalized the chain.
    // ANCHOR: deliver_ticket
    pub fn deliver_and_sweep<N>(&self, slot: SlotRef, result: R, fold: &impl FoldOps<N, H, R>) -> Option<R> {
        let cell = self.slot_at(slot.0);
        // SAFETY: each slot is delivered exactly once (slots come from
        // append_slot + SlotRef, never cloned). The Release store on
        // `filled` publishes the write to whoever sweeps via Acquire.
        unsafe {
            (*cell.result.get()).write(result);
        }
        cell.filled.store(true, Ordering::Release);

        let prev = self.state.fetch_add(1, Ordering::Relaxed);
        let (done_before, total) = unpack(prev);
        let am_finalizer = total > 0 && done_before + 1 >= total;
        // ANCHOR_END: deliver_ticket

        if let Some(r) = self.try_sweep(fold) {
            return Some(r);
        }

        if am_finalizer {
            let mut spins = 0u32;
            loop {
                if self.done.load(Ordering::Acquire) {
                    return None;
                }
                if let Some(r) = self.try_sweep(fold) {
                    return Some(r);
                }
                spins += 1;
                if spins > 50_000_000 {
                    panic!("deliver_and_sweep finalizer stuck: gate holder not releasing");
                }
                std::hint::spin_loop();
            }
        }

        None
    }

    /// Mark total known, take a ticket, try to sweep.
    /// Returns Some(R) if this call finalized the chain.
    pub fn set_total_and_sweep<N>(&self, fold: &impl FoldOps<N, H, R>) -> Option<R> {
        let total = self.appended.load(Ordering::Relaxed);

        let prev = self.state.fetch_add(pack_total(total), Ordering::Relaxed);
        let (done_before, _) = unpack(prev);
        let am_finalizer = done_before >= total;

        if let Some(r) = self.try_sweep(fold) {
            return Some(r);
        }

        if am_finalizer {
            let mut spins = 0u32;
            loop {
                if self.done.load(Ordering::Acquire) {
                    return None;
                }
                if let Some(r) = self.try_sweep(fold) {
                    return Some(r);
                }
                spins += 1;
                if spins > 50_000_000 {
                    panic!("set_total_and_sweep finalizer stuck: gate holder not releasing");
                }
                std::hint::spin_loop();
            }
        }

        None
    }

    // ── OnFinalize mode: store + ticket only, bulk sweep by last event ──

    /// Deliver a result. If last event: bulk-sweep all, finalize, return Some.
    pub fn deliver_and_finalize<N>(&self, slot: SlotRef, result: R, fold: &impl FoldOps<N, H, R>) -> Option<R> {
        let cell = self.slot_at(slot.0);
        // SAFETY: each slot is delivered exactly once; Release on
        // `filled` pairs with Acquire in bulk_finalize / try_sweep.
        unsafe {
            (*cell.result.get()).write(result);
        }
        cell.filled.store(true, Ordering::Release);

        let prev = self.state.fetch_add(1, Ordering::Relaxed);
        let (done_before, total) = unpack(prev);
        if total > 0 && done_before + 1 >= total {
            return Some(self.bulk_finalize(fold));
        }
        None
    }

    /// Mark total known. If all deliveries done: bulk finalize.
    pub fn set_total_and_finalize<N>(&self, fold: &impl FoldOps<N, H, R>) -> Option<R> {
        let total = self.appended.load(Ordering::Relaxed);
        let prev = self.state.fetch_add(pack_total(total), Ordering::Relaxed);
        let (done_before, _) = unpack(prev);
        if done_before >= total {
            return Some(self.bulk_finalize(fold));
        }
        None
    }

    fn bulk_finalize<N>(&self, fold: &impl FoldOps<N, H, R>) -> R {
        self.done.store(true, Ordering::Relaxed);
        // SAFETY: bulk_finalize runs exactly once — chosen by the
        // ticket system as the "last event" thread. No other code
        // touches the heap concurrently (OnFinalize mode does not
        // sweep incrementally).
        let heap = unsafe { &mut *self.heap.get() };
        let total = self.appended.load(Ordering::Relaxed);
        for pos in 0..total {
            let mut spins = 0u32;
            while !self.slot_at(pos).filled.load(Ordering::Acquire) {
                spins += 1;
                if spins > 50_000_000 {
                    panic!(
                        "bulk_finalize: slot {} not filled after ticket confirmed all events",
                        pos
                    );
                }
                std::hint::spin_loop();
            }
            // SAFETY: each slot is filled exactly once (checked above
            // via filled.load Acquire, pairing with the Release at the
            // writer). Each slot is read exactly once — the ticket
            // system guarantees bulk_finalize runs only after all
            // deliveries complete, and this is the only reader.
            let result = unsafe { (*self.slot_at(pos).result.get()).assume_init_read() };
            fold.accumulate(heap, &result);
        }
        // SAFETY: bulk_finalize holds exclusive access to the heap
        // via the single-finalizer ticket guarantee.
        fold.finalize(unsafe { &*self.heap.get() })
    }

    // ── OnArrival mode: fused sweep (cursor + gate in one AtomicU32) ──

    /// Try to sweep contiguous filled slots from cursor.
    /// CAS on `sweep` acquires the gate and reads cursor atomically.
    /// Store on `sweep` advances cursor and releases gate in one write.
    fn try_sweep<N>(&self, fold: &impl FoldOps<N, H, R>) -> Option<R> {
        let s = self.sweep.load(Ordering::Relaxed);
        if s & SWEEPING != 0 {
            return None;
        }
        if self
            .sweep
            .compare_exchange(
                s,
                s | SWEEPING,
                Ordering::Acquire,
                Ordering::Relaxed,
            )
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
        let mut pos = s; // s is the cursor (SWEEPING bit was 0)
        let appended = self.appended.load(Ordering::Relaxed);

        while pos < appended {
            if !self.slot_at(pos).filled.load(Ordering::Acquire) {
                break;
            }
            // SAFETY: filled=true (Acquire) pairs with the writer's
            // Release, so the slot is fully initialized. The sweep
            // cursor is monotonic — each position is consumed exactly
            // once across all try_sweep invocations.
            let result = unsafe { (*self.slot_at(pos).result.get()).assume_init_read() };
            fold.accumulate(heap, &result);
            pos += 1;
        }

        // Check completion: cursor reached total?
        let (_, total) = unpack(self.state.load(Ordering::Relaxed));
        if total > 0 && pos >= total {
            self.done.store(true, Ordering::Release);
            // SAFETY: still holding the SWEEPING gate; exclusive heap access.
            let result = fold.finalize(unsafe { &*self.heap.get() });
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

    fn slot_at(&self, index: u32) -> &SlotCell<R> {
        let idx = index as usize;
        if idx < INITIAL_CAP {
            return &self.first.slots[idx];
        }
        let mut remaining = idx - INITIAL_CAP;
        let mut ptr = self.first.next.load(Ordering::Acquire);
        loop {
            assert!(
                !ptr.is_null(),
                "slot_at: index {} beyond allocated buffers",
                index
            );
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
                match tail_next.compare_exchange(
                    std::ptr::null_mut(),
                    new_buf,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                ) {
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
    impl FoldOps<(), i32, i32> for SumFold {
        fn init(&self, _: &()) -> i32 {
            0
        }
        fn accumulate(&self, h: &mut i32, r: &i32) {
            *h += r;
        }
        fn finalize(&self, h: &i32) -> i32 {
            *h
        }
    }

    #[test]
    fn deliver_then_total() {
        let c = FoldChain::new(0i32);
        let s = c.append_slot();
        assert_eq!(
            c.deliver_and_sweep(s, 42, &SumFold),
            None
        ); // total unknown
        assert_eq!(
            c.set_total_and_sweep(&SumFold),
            Some(42)
        ); // set_total is last event
    }

    #[test]
    fn total_then_deliver() {
        let c = FoldChain::new(0i32);
        let s = c.append_slot();
        assert_eq!(c.set_total_and_sweep(&SumFold), None); // slot not filled
        assert_eq!(
            c.deliver_and_sweep(s, 42, &SumFold),
            Some(42)
        ); // deliver is last event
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
        assert_eq!(
            c.deliver_and_sweep(s2, 30, &SumFold),
            Some(60)
        );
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
        assert_eq!(
            c.deliver_and_sweep(s0, 10, &SumFold),
            Some(60)
        );
    }

    #[test]
    fn all_before_total() {
        let c = FoldChain::new(0i32);
        let s0 = c.append_slot();
        let s1 = c.append_slot();
        c.deliver_and_sweep(s0, 10, &SumFold);
        c.deliver_and_sweep(s1, 20, &SumFold);
        assert!(!c.is_done());
        assert_eq!(
            c.set_total_and_sweep(&SumFold),
            Some(30)
        );
    }

    #[test]
    fn overflow() {
        let c = FoldChain::new(0i32);
        let slots: Vec<SlotRef> = (0..20u32).map(|_| c.append_slot()).collect();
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
            assert_eq!(
                result,
                Some(30),
                "exactly one delivery must finalize"
            );
        }
    }

    #[test]
    fn done_prevents_reentry() {
        let c = FoldChain::new(0i32);
        let s = c.append_slot();
        c.set_total_and_sweep(&SumFold);
        assert_eq!(
            c.deliver_and_sweep(s, 42, &SumFold),
            Some(42)
        );
        assert!(c.is_done());
        assert_eq!(c.try_sweep::<()>(&SumFold), None);
    }
}
