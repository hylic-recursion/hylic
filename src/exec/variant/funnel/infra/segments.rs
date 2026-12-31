//! `Segments<S>`: slots that never move, in segments that double in size.

use std::sync::OnceLock;

const FIRST_BITS: u32 = 6;
const COUNT: usize = (usize::BITS - FIRST_BITS) as usize;

pub(crate) struct Segments<S> {
    table: [OnceLock<Box<[S]>>; COUNT],
    new: fn() -> S,
}

impl<S> Segments<S> {
    pub fn new(new: fn() -> S) -> Self {
        Segments {
            table: std::array::from_fn(|_| OnceLock::new()),
            new,
        }
    }

    /// The slot at `index`; allocates its segment on first use.
    #[inline]
    pub fn slot(&self, index: usize) -> &S {
        let (nth, offset) = locate(index);
        let segment = match self.table[nth].get() {
            Some(segment) => segment,
            None => self.install(nth),
        };
        &segment[offset]
    }

    #[cold]
    fn install(&self, nth: usize) -> &[S] {
        self.table[nth].get_or_init(|| {
            (0..1usize << (FIRST_BITS as usize + nth))
                .map(|_| (self.new)())
                .collect()
        })
    }
}

#[inline(always)]
fn locate(index: usize) -> (usize, usize) {
    let from_first = index + (1 << FIRST_BITS);
    let bits = from_first.ilog2();
    ((bits - FIRST_BITS) as usize, from_first - (1 << bits))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn segments_double() {
        assert_eq!(locate(0), (0, 0));
        assert_eq!(locate(63), (0, 63));
        assert_eq!(locate(64), (1, 0));
        assert_eq!(locate(191), (1, 127));
        assert_eq!(locate(192), (2, 0));
        assert_eq!(locate(u32::MAX as usize), (26, 63));
    }

    #[test]
    fn every_index_has_its_own_slot() {
        let slots = Segments::new(|| AtomicUsize::new(0));
        let start = Barrier::new(4);
        std::thread::scope(|s| {
            for t in 0..4 {
                let (slots, start) = (&slots, &start);
                s.spawn(move || {
                    start.wait();
                    for i in (t..1000).step_by(4) {
                        slots.slot(i).store(i, Ordering::Relaxed);
                    }
                });
            }
        });
        assert!((0..1000).all(|i| slots.slot(i).load(Ordering::Relaxed) == i));
    }
}
