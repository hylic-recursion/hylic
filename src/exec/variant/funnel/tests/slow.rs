//! A fold waits for its workers however long their work takes. In each test the
//! caller runs out of work while a worker is still busy with the fold.

use std::thread::{self, ThreadId};
use std::time::Duration;

use super::*;
use crate::domain::shared as dom;

const SLOW: Duration = Duration::from_secs(2);
const LETS_A_WORKER_STEAL: Duration = Duration::from_millis(50);

fn root_with_two_leaves() -> crate::graph::Treeish<u32> {
    crate::graph::treeish(|n: &u32| if *n == 0 { vec![] } else { vec![0; 2] })
}

#[test]
fn a_slow_leaf_on_a_worker() {
    let caller = thread::current().id();
    let fold = dom::fold(
        move |n: &u32| {
            if *n == 0 {
                let on_caller = thread::current().id() == caller;
                thread::sleep(if on_caller { LETS_A_WORKER_STEAL } else { SLOW });
            }
            1u32
        },
        |h: &mut u32, r: &u32| *h += r,
        |h: &u32| *h,
    );
    let sum = with_exec::<policy::Default, _>(2, |exec| exec.run(&fold, &root_with_two_leaves(), &1));
    assert_eq!(sum, 3);
}

/// The first accumulate holds the gate of the chain while the other child's
/// delivery waits to finalize it.
#[test]
fn a_slow_accumulate_on_arrival() {
    let fold = dom::fold(
        |_: &u32| {
            thread::sleep(LETS_A_WORKER_STEAL);
            1u32
        },
        |h: &mut u32, r: &u32| {
            thread::sleep(SLOW);
            *h += r;
        },
        |h: &u32| *h,
    );
    let sum = with_exec::<policy::WideLight, _>(2, |exec| exec.run(&fold, &root_with_two_leaves(), &1));
    assert_eq!(sum, 3);
}

/// Dropped on a worker after its result has been delivered.
#[derive(Clone)]
struct SlowToDrop {
    is_leaf: bool,
    caller: ThreadId,
}

impl Drop for SlowToDrop {
    fn drop(&mut self) {
        if self.is_leaf && thread::current().id() != self.caller {
            thread::sleep(SLOW);
        }
    }
}

#[test]
fn a_slow_drop_on_a_worker() {
    let caller = thread::current().id();
    let graph = crate::graph::treeish(|n: &SlowToDrop| {
        let leaf = SlowToDrop {
            is_leaf: true,
            caller: n.caller,
        };
        if n.is_leaf { vec![] } else { vec![leaf.clone(), leaf] }
    });
    let fold = dom::fold(
        move |n: &SlowToDrop| {
            if n.is_leaf && thread::current().id() == caller {
                thread::sleep(LETS_A_WORKER_STEAL);
            }
            1u32
        },
        |h: &mut u32, r: &u32| *h += r,
        |h: &u32| *h,
    );
    let root = SlowToDrop { is_leaf: false, caller };
    let sum = with_exec::<policy::Default, _>(2, |exec| exec.run(&fold, &graph, &root));
    assert_eq!(sum, 3);
}
