//! The laws. `subtract` and `show` tell every order of children apart.

use crate::prelude::*;
use std::cell::Cell;
use std::fmt::Debug;
use std::rc::Rc;
use std::sync::Arc;

/// Every parallel run gives what the sequential one does, which it returns.
fn run<N, G, A>(h: &Hylo<N, G, A>, root: N) -> A::Out
where
    N: Send + Clone,
    G: Coalgebra<N> + Sync,
    A: Algebra<N> + Sync,
    A::Heap: Send,
    A::Out: Send + PartialEq + Debug,
{
    let expected = h.run(&Fused, root.clone());
    for n_workers in [0, 1, 4] {
        funnel::Pool::with(n_workers, |pool| {
            for _ in 0..if cfg!(miri) { 1 } else { 20 } {
                let default = funnel::Spec::default(n_workers).attach(pool);
                let arrival = funnel::Spec::for_wide_light(n_workers).attach(pool);
                assert_eq!(h.run(&default, root.clone()), expected);
                assert_eq!(h.run(&arrival, root.clone()), expected);
            }
        });
    }
    expected
}

fn tree() -> impl EnterCoalgebra<u64, [u64]> + Sync {
    treeish(|n: &u64| (0..*n).rev().take(4).collect::<Vec<_>>())
}

fn subtract() -> impl EnterAlgebra<u64, i64, Heap = i64, Out = i64> + Sync {
    fold(
        |n: &u64| *n as i64,
        |h: &mut i64, r: i64| *h = h.wrapping_mul(31).wrapping_sub(r),
        |h| h ^ 5,
    )
}

fn show() -> impl EnterAlgebra<u64, String, Heap = String, Out = String> + Sync {
    fold(
        u64::to_string,
        |h: &mut String, r: String| *h += &format!("({r})"),
        |h| h,
    )
}

const ROOT: u64 = if cfg!(miri) { 4 } else { 9 };

#[test]
fn parallel_is_sequential() {
    run(&hylo(tree(), subtract()), ROOT);
    assert_eq!(run(&hylo(tree(), show()), 3), "3(2(1(0))(0))(1(0))(0)");
}

#[test]
fn zip_is_both() {
    let both = run(&hylo(tree(), subtract()).zip(show()), ROOT);
    assert_eq!(
        both,
        (
            hylo(tree(), subtract()).run(&Fused, ROOT),
            hylo(tree(), show()).run(&Fused, ROOT)
        )
    );
}

#[test]
fn what_a_lift_keeps() {
    let h = || hylo(tree(), subtract());
    let plain = h().run(&Fused, ROOT);
    assert_eq!(run(&h().zipmap(|r| r % 7), ROOT), (plain, plain % 7));
    assert_eq!(h().explain().run(&Fused, ROOT).out, plain);
    assert_eq!(run(&h().describe(|_| {}), ROOT), plain);
    assert_eq!(run(&h().memoize_by(|n| *n), ROOT), plain);
    assert_eq!(
        run(&h().iso(|r| r.to_string(), |s: String| s.parse().unwrap()), ROOT),
        plain.to_string()
    );
    let named = h().map_n(|n: u64| n.to_string(), |s: &String| s.parse().unwrap());
    assert_eq!(run(&named, ROOT.to_string()), plain);
    let with_path = h().with_path();
    assert_eq!(with_path.run(&Fused, Path::root(ROOT)), plain);
    assert_eq!(with_path.run(&funnel::Spec::default(2), Path::root(ROOT)), plain);
}

#[test]
fn wraps_nest() {
    let h = hylo(tree(), show())
        .wrap_init(|n, init| format!("i{}", init(n)))
        .wrap_init(|n, init| format!("j{}", init(n)))
        .wrap_accumulate(|h, r, accumulate| accumulate(h, format!("a{r}")))
        .wrap_finalize(|h, finalize| finalize(h + "f"))
        .filter(|n| *n != 0)
        .wrap_visit(|n, f, visit| {
            if *n != 1 {
                visit(n, f)
            }
        });
    assert_eq!(run(&h, 3), "ji3(aji2(aji1f)f)(aji1f)f");
}

#[test]
fn a_function_is_a_lift() {
    fn doubled<N, G: Coalgebra<N>, A: Algebra<N, Out = i64>>(
        h: Hylo<N, G, A>,
    ) -> Hylo<N, G, impl Algebra<N, Heap = A::Heap, Out = (i64, i64)>> {
        h.zipmap(|r| r.wrapping_mul(2))
    }
    let (r, twice) = hylo(tree(), subtract()).lift(doubled).run(&Fused, ROOT);
    assert_eq!(r.wrapping_mul(2), twice);
}

#[test]
fn a_run_borrows() {
    let children = [vec![1, 2], vec![3], vec![3], vec![]];
    let names = ["a", "b", "c", "d"].map(String::from);
    let h = hylo(
        treeish(|n: &usize| children[*n].iter().copied()),
        fold(
            |n: &usize| vec![&names[*n][..]],
            |h: &mut Vec<_>, r: Vec<_>| h.extend(r),
            |h| h,
        ),
    );
    assert_eq!(run(&h, 0).concat(), "abdcd");
}

#[test]
fn nothing_needs_clone() {
    struct Node(u32);
    struct Leaf(Vec<Leaf>);
    fn size(leaf: &Leaf) -> usize {
        1 + leaf.0.iter().map(size).sum::<usize>()
    }
    let h = hylo(
        treeish(|n: &Node| (0..n.0).map(Node).collect::<Vec<_>>()),
        fold(|_: &Node| vec![], |h: &mut Vec<Leaf>, r| h.push(r), Leaf),
    );
    assert_eq!(size(&h.run(&Fused, Node(6))), 64);
    assert_eq!(size(&h.run(&funnel::Spec::default(3), Node(6))), 64);
}

#[test]
fn fused_takes_what_cannot_be_sent() {
    let seen = Rc::new(Cell::new(0));
    let h = hylo(tree(), subtract()).wrap_init(|n, init| {
        seen.set(seen.get() + 1);
        init(n)
    });
    h.run(&Fused, 2);
    assert_eq!(seen.get(), 4);
}

#[test]
fn a_pair_has_a_name() {
    struct Held {
        pair: Hylo<u64, SharedTreeish<u64>, SharedFold<u64, String, String>>,
    }
    fn send<T: Send + Sync + 'static>(t: T) -> T {
        t
    }
    let held = send(Held {
        pair: hylo(
            Arc::new(treeish(|n: &u64| 0..*n)) as SharedTreeish<u64>,
            Arc::new(fold(u64::to_string, |h: &mut String, r: String| *h += &r, |h| h)) as _,
        ),
    });
    assert_eq!(run(&held.pair, 3), "30102010");
    assert_eq!(held.pair.run_from(&Fused, &[2, 0][..], "top".to_string()), "top20100");
}

// ── Entries ──

fn seeded() -> Hylo<
    u64,
    impl EnterCoalgebra<u64, [String]> + Sync,
    impl EnterAlgebra<u64, String, Heap = String, Out = String> + Sync,
> {
    let grow = |s: String| s.parse::<u64>().unwrap();
    hylo(
        grown(|n: &u64| (0..*n).map(|i| i.to_string()).collect::<Vec<_>>(), grow),
        show(),
    )
}

fn enter<G, A>(h: Hylo<u64, G, A>) -> A::Out
where
    G: EnterCoalgebra<u64, [String]> + Sync,
    A: EnterAlgebra<u64, String> + Sync,
    A::Heap: Send,
    A::Out: Send,
{
    let seeds = ["2", "1"].map(String::from);
    for exec in [funnel::Spec::default(0), funnel::Spec::default(3)] {
        h.run_from(&exec, &seeds[..], "top".to_string());
    }
    h.run_from(&funnel::Spec::for_wide_light(3), &seeds[..], "top".to_string())
}

#[test]
fn an_entry_is_a_node_without_a_name() {
    assert_eq!(enter(seeded()), "top(2(0)(1(0)))(1(0))");
    let none: [String; 0] = [];
    assert_eq!(
        seeded().run_from(&funnel::Spec::default(1), &none[..], "top".into()),
        "top"
    );
}

#[test]
fn lifts_reach_the_entry() {
    assert_eq!(enter(seeded().filter(|n| *n != 1)), "top(2(0))");
    assert_eq!(enter(seeded().memoize_by(|n| *n)), enter(seeded()));
    assert_eq!(enter(seeded().zipmap(String::len)).1, 21);
    assert_eq!(enter(seeded().iso(|r| r.len(), |n| "x".repeat(n))), 21);
    assert_eq!(enter(seeded().wrap_init(|_, _| "n".into())), "top(n(n)(n(n)))(n(n))");
    assert_eq!(
        enter(seeded().wrap_finalize(|h, _| h + ".")),
        "top(2(0.)(1(0.).).)(1(0.).)."
    );
    assert_eq!(enter(seeded().wrap_accumulate(|h, r, _| *h += &r)), "top201010");
    assert_eq!(enter(seeded().wrap_visit(|_, _, _| {})), "top(2)(1)");

    let explained = enter(seeded().explain());
    assert_eq!(explained.trace.node, None);
    assert_eq!(explained.trace.initial, "top");
    assert_eq!(explained.trace.steps[0].result.trace.node, Some(2));

    let halved = seeded().map_n(|n: u64| n * 2, |m: &u64| m / 2);
    let seeds = ["2".to_string(), "1".into()];
    assert_eq!(halved.run_from(&Fused, &seeds[..], "top".to_string()), enter(seeded()));
    let both = seeded().zip(subtract());
    assert_eq!(
        both.run_from(&Fused, &seeds[..], ("top".to_string(), 0)).0,
        enter(seeded())
    );
}

// ── The prelude ──

#[test]
fn paths_lead_back() {
    let deepest = fold(
        |p: &Path<u64>| {
            let mut way = vec![*p.node()];
            let mut at = p.clone();
            while let Some((parent, nth)) = at.parent().map(|(p, nth)| (p.clone(), nth)) {
                assert_eq!(children(&treeish(|n: &u64| 0..*n), parent.node())[nth], *at.node());
                way.push(*parent.node());
                at = parent;
            }
            way
        },
        |h: &mut Vec<u64>, r: Vec<u64>| {
            if r.len() > h.len() {
                *h = r
            }
        },
        |h| h,
    );
    let graph = hylo(treeish(|n: &u64| 0..*n), count()).with_path().graph;
    assert_eq!(hylo(graph, deepest).run(&Fused, Path::root(3)), [0, 1, 2, 3]);
}

#[test]
fn text() {
    let tree = || treeish(|n: &u64| 0..*n);
    let line = TreeFormatCfg::default_oneline(u64::to_string);
    assert_eq!(hylo(tree(), line.make_fold()).run(&Fused, 2), "2[0, 1[0]]");
    let lines = TreeFormatCfg::default();
    assert_eq!(
        run(&hylo(tree(), lines.make_fold()), 2),
        "2[\n  0,\n  1[\n    0\n    ]\n  ]"
    );
    assert_eq!(run(&hylo(tree(), count()).zip(depth()), 4), (16, 5));
}

#[test]
fn a_trace_is_text() {
    let h = hylo(treeish(|n: &u64| 0..*n), count()).explain().run(&Fused, 1);
    assert_eq!(h.trace.brief().lines().count(), 1);
    let brief = std::sync::Mutex::new(vec![]);
    let described = hylo(treeish(|n: &u64| 0..*n), count()).describe(|t| {
        brief.lock().unwrap().push(t.full());
    });
    described.run(&Fused, 1);
    assert_eq!(
        brief.into_inner().unwrap(),
        ["0\n  init 1\n  heap 1", "1\n  init 1\n  [0] 1 => 2\n  heap 2"]
    );
}

struct Dir {
    size: u64,
    children: Vec<Dir>,
}

impl Dir {
    fn children(&self) -> &[Dir] {
        &self.children
    }
}

/// Each form of ψ, and the bare triple as φ.
#[test]
fn functions_are_the_halves() {
    let table = [vec![1, 2], vec![], vec![]];
    let steps = (|_: &usize| 1, |n: &mut u32, r| *n += r, |n| n);
    assert_eq!(hylo(|n: usize| table[n].iter().copied(), steps).run(&Fused, 0), 3);
    assert_eq!(hylo(|n: &usize| table[*n].clone(), steps).run(&Fused, 0), 3);
    assert_eq!(
        hylo(
            |n: &usize, f: &mut dyn FnMut(usize)| table[*n].iter().copied().for_each(f),
            steps
        )
        .run(&Fused, 0),
        3
    );
    assert_eq!(
        hylo(treeish(|n: &usize| table[*n].iter().copied()), steps)
            .filter(|n| *n != 1)
            .run_from(&Fused, &[0, 1][..], 0),
        2
    );

    let leaf = |size| Dir { size, children: vec![] };
    let root = Dir {
        size: 1,
        children: vec![leaf(2), leaf(3)],
    };
    let sizes = (|d: &&Dir| d.size, |sum: &mut u64, child| *sum += child, |sum| sum);
    assert_eq!(hylo(Dir::children, sizes).run(&Fused, &root), 6);
    assert_eq!(
        hylo(treeish_in(|d: &Dir| &d.children), sizes).run(&funnel::Spec::default(2), &root),
        6
    );
}
