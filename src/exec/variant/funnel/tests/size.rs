use super::*;
use crate::treeish_visit;

fn counts<P: FunnelPolicy>(graph: &(impl Coalgebra<u32> + Sync), root: u32) {
    let fold = fold(|_: &u32| 1u64, |h: &mut u64, r: u64| *h += r, |h: u64| h);
    let expected = (1u64 << 20) - 1;
    assert_eq!(with_exec::<P, _>(4, |exec| exec.run(graph, &fold, root)), expected);
}

#[test]
fn a_million_nodes() {
    let binary = treeish_visit(|n: &u32, f: &mut dyn FnMut(u32)| {
        if *n > 0 {
            f(n - 1);
            f(n - 1);
        }
    });
    let chain = treeish_visit(|n: &u32, f: &mut dyn FnMut(u32)| {
        if *n > 0 {
            f(n - 1);
        }
    });
    counts::<policy::Default>(&binary, 19);
    counts::<policy::SharedDefault>(&binary, 19);
    counts::<policy::Default>(&chain, (1 << 20) - 2);
}

#[test]
fn deep_behind_a_full_queue() {
    const DEPTH: u32 = 200_000;
    let graph = treeish_visit(|&(leaves, depth): &(u32, u32), f: &mut dyn FnMut((u32, u32))| {
        (0..leaves).for_each(|_| f((0, 0)));
        if depth > 0 {
            f((1, depth - 1));
        }
    });
    let fold = fold(|_: &(u32, u32)| 1u64, |h: &mut u64, r: u64| *h += r, |h: u64| h);
    let sum = with_exec::<policy::Default, _>(0, |exec| exec.run(&graph, &fold, (5000, DEPTH)));
    assert_eq!(sum, 5001 + 2 * DEPTH as u64);
}
