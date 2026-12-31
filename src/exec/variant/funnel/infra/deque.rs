//! `WorkerDeque<T>`: a Chase-Lev work-stealing deque without a ring.
//!
//! The owner pushes and pops at the bottom, stealers take from the top. A
//! position that a stealer may be reading is never written again: the owner
//! takes the last task by moving `top` past it.

use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicIsize, Ordering, fence};

use super::segments::Segments;

#[repr(align(128))]
struct CachePad<T>(T);

pub(crate) struct WorkerDeque<T> {
    slots: Segments<UnsafeCell<MaybeUninit<T>>>,
    bottom: CachePad<AtomicIsize>,
    top: CachePad<AtomicIsize>,
}

// SAFETY: a task leaves by one thread, the one that wins its position.
unsafe impl<T: Send> Sync for WorkerDeque<T> {}

impl<T> WorkerDeque<T> {
    pub fn new() -> Self {
        WorkerDeque {
            slots: Segments::new(|| UnsafeCell::new(MaybeUninit::uninit())),
            bottom: CachePad(AtomicIsize::new(0)),
            top: CachePad(AtomicIsize::new(0)),
        }
    }

    /// A `T` only for the thread that wins the position.
    fn read(&self, position: isize) -> MaybeUninit<T> {
        // SAFETY: below `bottom`, so written, and not written again.
        unsafe { std::ptr::read(self.slots.slot(position as usize).get()) }
    }

    /// Owner only.
    pub fn push(&self, item: T) {
        let b = self.bottom.0.load(Ordering::Relaxed);
        // SAFETY: no stealer reads at `bottom` or beyond.
        unsafe {
            (*self.slots.slot(b as usize).get()).write(item);
        }
        fence(Ordering::Release);
        self.bottom.0.store(b + 1, Ordering::Relaxed);
    }

    /// Owner only, last in first out.
    pub fn pop(&self) -> Option<T> {
        let b = self.bottom.0.load(Ordering::Relaxed) - 1;
        self.bottom.0.store(b, Ordering::Relaxed);
        fence(Ordering::SeqCst);
        let t = self.top.0.load(Ordering::Relaxed);

        if t > b {
            self.bottom.0.store(b + 1, Ordering::Relaxed);
            return None;
        }
        if t == b {
            let won = self
                .top
                .0
                .compare_exchange(t, t + 1, Ordering::SeqCst, Ordering::Relaxed)
                .is_ok();
            self.bottom.0.store(b + 1, Ordering::Relaxed);
            if !won {
                return None;
            }
        }
        // SAFETY: the position is ours.
        Some(unsafe { self.read(b).assume_init() })
    }

    /// First in first out.
    pub fn steal(&self) -> Option<T> {
        loop {
            let t = self.top.0.load(Ordering::Acquire);
            fence(Ordering::SeqCst);
            let b = self.bottom.0.load(Ordering::Acquire);

            if t >= b {
                return None;
            }

            let item = self.read(t);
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
        let d = WorkerDeque::new();
        d.push(1);
        d.push(2);
        d.push(3);
        assert_eq!(d.pop(), Some(3));
        assert_eq!(d.pop(), Some(2));
        assert_eq!(d.pop(), Some(1));
        assert_eq!(d.pop(), None);
    }

    #[test]
    fn steal_fifo() {
        let d = WorkerDeque::new();
        d.push(1);
        d.push(2);
        d.push(3);
        assert_eq!(d.steal(), Some(1));
        assert_eq!(d.steal(), Some(2));
        assert_eq!(d.steal(), Some(3));
        assert_eq!(d.steal(), None);
    }

    #[test]
    fn has_no_capacity() {
        let d = WorkerDeque::new();
        assert_eq!(d.steal(), None);
        (0..100).for_each(|i| d.push(i));
        assert_eq!(d.steal(), Some(0));
        assert_eq!(d.pop(), Some(99));
        assert_eq!(std::iter::from_fn(|| d.steal()).sum::<i32>(), (1..99).sum());
    }

    #[test]
    fn stolen_from_while_pushing_and_popping() {
        const N: usize = if cfg!(miri) { 30 } else { 20_000 };
        let d = WorkerDeque::<Box<usize>>::new();
        let taken = AtomicUsize::new(0);
        let take = |item: Option<Box<usize>>| match item {
            Some(i) => _ = taken.fetch_add(*i, Ordering::Relaxed),
            None => std::thread::yield_now(),
        };
        std::thread::scope(|s| {
            for _ in 0..2 {
                s.spawn(|| {
                    while taken.load(Ordering::Relaxed) < (1..=N).sum() {
                        take(d.steal());
                    }
                });
            }
            for i in 1..=N {
                d.push(Box::new(i));
                if i % 3 == 0 {
                    take(d.pop());
                }
            }
        });
        assert_eq!(taken.into_inner(), (1..=N).sum());
    }

    #[test]
    fn owner_pop_vs_stealer() {
        for _ in 0..500 {
            let d = Arc::new(WorkerDeque::new());
            d.push(42);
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
            let d = Arc::new(WorkerDeque::new());
            let counter = Arc::new(AtomicU64::new(0));
            let c2 = counter.clone();
            d.push(c2);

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
        let d = Arc::new(WorkerDeque::new());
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
            if pushed < n * 2 {
                d.push(pushed);
                pushed += 1;
            }
            if d.pop().is_some() {
                stolen.fetch_add(1, Ordering::Relaxed);
            }
        }
        stealer.join().unwrap();
    }
}
