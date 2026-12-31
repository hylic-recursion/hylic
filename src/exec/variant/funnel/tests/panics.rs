//! A panic inside a fold closure ends the run with that panic. Whether the
//! panicking node was walked by the caller or by a stolen task, the pool is
//! torn down and the panic reaches the caller.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::*;
use crate::treeish;

fn panicking_at(val: i32) -> impl Algebra<&'static N, Heap = i32, Out = i32> + Sync {
    fold(
        move |n: &&N| {
            if n.val == val {
                panic!("the fold panicked at {val}");
            }
            n.val
        },
        |a: &mut i32, c: i32| {
            *a += c;
        },
        |h: i32| h,
    )
}

fn propagates<P: FunnelPolicy>(val: i32) {
    let graph = n_graph();
    let tree = big_tree(60, 4);

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        with_exec::<P, _>(n_threads(), |exec| exec.run(&graph, &panicking_at(val), tree))
    }));

    assert!(outcome.is_err(), "a panic at {val} was swallowed");
}

/// The root is always walked by the caller thread.
#[test]
fn a_panic_on_the_caller_propagates() {
    propagates::<policy::Default>(1);
    propagates::<policy::SharedDefault>(1);
}

/// A leaf far from the spine is walked by whichever worker stole it.
#[test]
fn a_panic_on_a_worker_propagates() {
    propagates::<policy::Default>(60);
    propagates::<policy::SharedDefault>(60);
}

#[test]
fn a_panic_while_accumulating_propagates() {
    let fold = fold(
        |n: &&N| n.val,
        |_: &mut i32, _: i32| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            panic!("the accumulator panicked");
        },
        |h: i32| h,
    );
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        with_exec::<policy::WideLight, _>(2, |exec| exec.run(&n_graph(), &fold, big_tree(3, 2)))
    }));

    assert!(outcome.is_err(), "a panic in accumulate was swallowed");
}

/// Whatever a fold held when it panicked is dropped.
#[test]
fn a_panic_leaks_nothing() {
    use std::sync::atomic::{AtomicIsize, Ordering};
    static ALIVE: AtomicIsize = AtomicIsize::new(0);
    struct Counted;
    fn counted() -> Counted {
        ALIVE.fetch_add(1, Ordering::Relaxed);
        Counted
    }
    impl Drop for Counted {
        fn drop(&mut self) {
            ALIVE.fetch_sub(1, Ordering::Relaxed);
        }
    }

    fn panics_at<P: FunnelPolicy>(at: u32, n_workers: usize) {
        // Binary, with a chain below each leaf.
        let graph = treeish(|(n, _): &(u32, Counted)| {
            let next = match n {
                0..=14 => vec![2 * n + 1, 2 * n + 2],
                15..=46 => vec![n + 16],
                _ => vec![],
            };
            next.into_iter().map(|n| (n, counted())).collect::<Vec<_>>()
        });
        let fold = fold(
            move |(n, _): &(u32, Counted)| {
                assert_ne!(*n, at);
                vec![counted()]
            },
            |h: &mut Vec<Counted>, r: Vec<Counted>| h.extend(r),
            |h| h,
        );
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            with_exec::<P, _>(n_workers, |exec| exec.run(&graph, &fold, (0, counted())).len())
        }));
        assert_eq!(outcome.is_err(), at < 63);
        assert_eq!(ALIVE.load(Ordering::Relaxed), 0, "at {at} with {n_workers} workers");
    }
    for at in if cfg!(miri) {
        &[1, 16, 40][..]
    } else {
        &[0, 1, 14, 16, 40, 62, 99]
    }
    .iter()
    .copied()
    {
        for n_workers in [0, 1, 3] {
            panics_at::<policy::Default>(at, n_workers);
            panics_at::<policy::SharedDefault>(at, n_workers);
            panics_at::<policy::WideLight>(at, n_workers);
        }
    }
}
