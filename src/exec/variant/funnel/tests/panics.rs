//! A panic inside a fold closure ends the run with that panic. Whether the
//! panicking node was walked by the caller or by a stolen task, the pool is
//! torn down and the panic reaches the caller.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::*;
use crate::domain::shared as dom;

fn panicking_at(val: i32) -> dom::Fold<N, i32, i32> {
    dom::fold(
        move |n: &N| {
            if n.val == val {
                panic!("the fold panicked at {val}");
            }
            n.val
        },
        |a: &mut i32, c: &i32| {
            *a += c;
        },
        |h: &i32| *h,
    )
}

fn propagates<P: FunnelPolicy>(val: i32) {
    let graph = n_graph();
    let tree = big_tree(60, 4);

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        with_exec::<P, _>(n_threads(), |exec| exec.run(&panicking_at(val), &graph, &tree))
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

/// Under OnArrival the panic leaves a sweep half done, and another thread may
/// be waiting to finalize the same chain.
#[test]
fn a_panic_while_accumulating_propagates() {
    let fold = dom::fold(
        |n: &N| n.val,
        |_: &mut i32, _: &i32| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            panic!("the accumulator panicked");
        },
        |h: &i32| *h,
    );
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        with_exec::<policy::WideLight, _>(2, |exec| exec.run(&fold, &n_graph(), &big_tree(3, 2)))
    }));

    assert!(outcome.is_err(), "a panic in accumulate was swallowed");
}
