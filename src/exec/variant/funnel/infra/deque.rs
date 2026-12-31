//! `WorkerDeque<T>`: typed Chase-Lev work-stealing deque.
//!
//! Owner: push to bottom (LIFO), pop from bottom (LIFO). Single-thread, no atomics.
//! Stealers: steal from top (FIFO). CAS on top for contention resolution.
//!
//! Fixed capacity (power of 2). Tasks stored inline — no Box, no indirection.
//!
//! Cache-padded: bottom and top are on separate 128-byte cache lines.
//! Push/pop only touch the owner's line; steal only touches the stealer's
//! line. No false sharing under concurrent push+steal.
//!
//! A read before the ownership CAS yields `MaybeUninit<T>`; only the winner
//! assumes it.

use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicIsize, Ordering, fence};

struct Slot<T>(UnsafeCell<MaybeUninit<T>>);

impl<T> Slot<T> {
    fn new() -> Self {
        Slot(UnsafeCell::new(MaybeUninit::uninit()))
    }

    /// # Safety
    /// Nobody owns what the slot holds.
    unsafe fn write(&self, value: T) {
        // SAFETY: forwarded from fn contract.
        unsafe {
            (*self.0.get()).write(value);
        }
    }

    /// # Safety
    /// The result is a `T` only for the thread that wins the position.
    unsafe fn read_speculative(&self) -> MaybeUninit<T> {
        // SAFETY: forwarded from fn contract.
        unsafe { std::ptr::read(self.0.get()) }
    }
}

#[repr(align(128))]
struct CachePad<T>(T);

pub(crate) struct WorkerDeque<T> {
    buffer: Box<[Slot<T>]>,
    mask: isize,
    bottom: CachePad<AtomicIsize>,
    top: CachePad<AtomicIsize>,
}

unsafe impl<T: Send> Send for WorkerDeque<T> {}
unsafe impl<T: Send> Sync for WorkerDeque<T> {}

impl<T> WorkerDeque<T> {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.next_power_of_two().max(2);
        let buffer: Vec<Slot<T>> = (0..cap).map(|_| Slot::new()).collect();
        WorkerDeque {
            buffer: buffer.into_boxed_slice(),
            mask: (cap - 1) as isize,
            bottom: CachePad(AtomicIsize::new(0)),
            top: CachePad(AtomicIsize::new(0)),
        }
    }

    /// Owner pushes to the bottom. Returns Err(item) if full.
    pub fn push(&self, item: T) -> Result<(), T> {
        let b = self.bottom.0.load(Ordering::Relaxed);
        let t = self.top.0.load(Ordering::Acquire);
        if b - t > self.mask {
            return Err(item);
        }
        // SAFETY: we are the sole owner (push is single-threaded); the
        // slot at position `b` is not yet visible to stealers because
        // `bottom` has not been incremented.
        unsafe {
            self.buffer[(b & self.mask) as usize].write(item);
        }
        fence(Ordering::Release);
        self.bottom.0.store(b + 1, Ordering::Relaxed);
        Ok(())
    }

    /// Owner pops from the bottom (LIFO). No CAS in the common case.
    pub fn pop(&self) -> Option<T> {
        let b = self.bottom.0.load(Ordering::Relaxed) - 1;
        self.bottom.0.store(b, Ordering::Relaxed);
        fence(Ordering::SeqCst);
        let t = self.top.0.load(Ordering::Relaxed);

        if t <= b {
            // SAFETY: the slot at position `b` was written by a prior
            // push and never consumed (pop is single-threaded; steal
            // operates on `top`, not `bottom`). If t < b the slot
            // belongs to us; if t == b a stealer may race for it.
            let item = unsafe { self.buffer[(b & self.mask) as usize].read_speculative() };
            if t == b {
                if self
                    .top
                    .0
                    .compare_exchange(t, t + 1, Ordering::SeqCst, Ordering::Relaxed)
                    .is_err()
                {
                    self.bottom.0.store(t + 1, Ordering::Relaxed);
                    return None;
                }
                self.bottom.0.store(t + 1, Ordering::Relaxed);
            }
            // SAFETY: the position is ours.
            Some(unsafe { item.assume_init() })
        } else {
            self.bottom.0.store(t, Ordering::Relaxed);
            None
        }
    }

    /// Stealer takes from the top (FIFO). CAS for contention.
    pub fn steal(&self) -> Option<T> {
        loop {
            let t = self.top.0.load(Ordering::Acquire);
            fence(Ordering::SeqCst);
            let b = self.bottom.0.load(Ordering::Acquire);

            if t >= b {
                return None;
            }

            // SAFETY: slot at position `t` was written by a push before
            // bottom reached `t + 1`.
            let item = unsafe { self.buffer[(t & self.mask) as usize].read_speculative() };
            if self
                .top
                .0
                .compare_exchange_weak(t, t + 1, Ordering::SeqCst, Ordering::Relaxed)
                .is_ok()
            {
                // SAFETY: the CAS won the position.
                return Some(unsafe { item.assume_init() });
            }
        }
    }
}

impl<T> Drop for WorkerDeque<T> {
    fn drop(&mut self) {
        while self.pop().is_some() {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::{Arc, Barrier};

    #[test]
    fn push_pop_lifo() {
        let d = WorkerDeque::new(8);
        assert!(d.push(1).is_ok());
        assert!(d.push(2).is_ok());
        assert!(d.push(3).is_ok());
        assert_eq!(d.pop(), Some(3));
        assert_eq!(d.pop(), Some(2));
        assert_eq!(d.pop(), Some(1));
        assert_eq!(d.pop(), None);
    }

    #[test]
    fn steal_fifo() {
        let d = WorkerDeque::new(8);
        d.push(1).unwrap();
        d.push(2).unwrap();
        d.push(3).unwrap();
        assert_eq!(d.steal(), Some(1));
        assert_eq!(d.steal(), Some(2));
        assert_eq!(d.steal(), Some(3));
        assert_eq!(d.steal(), None);
    }

    #[test]
    fn push_full() {
        let d = WorkerDeque::new(4);
        assert!(d.push(1).is_ok());
        assert!(d.push(2).is_ok());
        assert!(d.push(3).is_ok());
        assert!(d.push(4).is_ok());
        assert_eq!(d.push(5), Err(5));
    }

    #[test]
    fn owner_pop_vs_stealer() {
        for _ in 0..500 {
            let d = Arc::new(WorkerDeque::new(8));
            d.push(42).unwrap();
            let d2 = d.clone();
            let barrier = Arc::new(Barrier::new(2));
            let b2 = barrier.clone();
            let stealer = std::thread::spawn(move || {
                b2.wait();
                d2.steal()
            });
            barrier.wait();
            let popped = d.pop();
            let stolen = stealer.join().unwrap();
            match (popped, stolen) {
                (Some(42), None) | (None, Some(42)) => {}
                other => panic!("invalid: {:?}", other),
            }
        }
    }

    #[test]
    fn no_double_free_on_race() {
        use std::sync::atomic::AtomicU64;
        for _ in 0..500 {
            let d = Arc::new(WorkerDeque::new(8));
            let counter = Arc::new(AtomicU64::new(0));
            let c2 = counter.clone();
            d.push(c2).unwrap();

            let d2 = d.clone();
            let barrier = Arc::new(Barrier::new(2));
            let b2 = barrier.clone();
            let stealer = std::thread::spawn(move || {
                b2.wait();
                d2.steal()
            });
            barrier.wait();
            let popped = d.pop();
            let stolen = stealer.join().unwrap();

            match (&popped, &stolen) {
                (Some(_), None) | (None, Some(_)) => {}
                other => panic!("both or neither: {:?}", other),
            }
            drop(popped);
            drop(stolen);
        }
    }

    #[test]
    fn concurrent_push_steal() {
        let d = Arc::new(WorkerDeque::new(256));
        let n = 5000usize;
        let stolen = Arc::new(AtomicUsize::new(0));

        let d2 = d.clone();
        let s2 = stolen.clone();
        let stealer = std::thread::spawn(move || {
            loop {
                if d2.steal().is_some() {
                    if s2.fetch_add(1, Ordering::Relaxed) + 1 >= n {
                        return;
                    }
                } else if s2.load(Ordering::Relaxed) >= n {
                    return;
                }
                std::hint::spin_loop();
            }
        });

        let mut pushed = 0;
        while stolen.load(Ordering::Relaxed) < n {
            if pushed < n * 2 && d.push(pushed).is_ok() {
                pushed += 1;
            }
            if d.pop().is_some() {
                stolen.fetch_add(1, Ordering::Relaxed);
            }
        }
        stealer.join().unwrap();
    }
}
