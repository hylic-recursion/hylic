# 01 — Fold, Treeish, Executor: the three axes

A hylomorphism is `unfold ∘ fold` over an intermediate tree. `hylic`
splits *what to compute* (the algebra), *what the tree looks like*
(the coalgebra), and *how the recursion is scheduled* (the executor)
into three independent values, each transformable on its own.

## The three traits, verbatim

```rust
// hylic/src/ops/fold.rs:10
pub trait FoldOps<N, H, R> {
    fn init(&self, node: &N) -> H;
    fn accumulate(&self, heap: &mut H, result: &R);
    fn finalize(&self, heap: &H) -> R;
}

// hylic/src/ops/tree.rs:8
pub trait TreeOps<N> {
    fn visit(&self, node: &N, cb: &mut dyn FnMut(&N));
    fn apply(&self, node: &N) -> Vec<N> where N: Clone { /* default */ }
}

// hylic/src/exec/mod.rs:45
pub trait Executor<N: 'static, R: 'static, D: Domain<N>, G: TreeOps<N> + 'static> {
    fn run<H: 'static>(&self, fold: &D::Fold<H, R>, graph: &G, root: &N) -> R;
}
```

That is the entire user-visible recursion shape. Every other type in
the library reduces to "build one of these three, possibly by
transforming another one of these three".

## Why three, not one

A single trait `Hylo<N, H, R>` with `init/visit/accumulate/finalize`
collapses three independent concerns into one. Then:

- you cannot reuse a tree shape (`TreeOps`) under two different folds
  without re-stating both;
- you cannot swap the executor (sequential vs parallel) without
  touching the algebra;
- and you cannot transform one axis (e.g. `wrap_init`) without
  needing to know about the other two.

Splitting them lets each axis carry its own *transforms* — and those
transforms compose orthogonally. See doc 03 for how `Lift` exploits
this orthogonality.

## The "at each node" interleave

`Executor::run` is the contract: given a `FoldOps<N, H, R>` and a
`TreeOps<N>`, the executor visits the tree and at each node performs

```
heap = fold.init(&node);
for each child in graph.visit(&node):
    let r = recurse(child);
    fold.accumulate(&mut heap, &r);
let r = fold.finalize(&heap);
```

This is the cata side of the hylomorphism; the ana side is whatever
the `TreeOps` impl does (often: produce children from a seed via a
closure). Sequential `Fused` and parallel `Funnel` differ only in
*how* `recurse(child)` is scheduled — depth-first stack vs CPS
work-stealing pool.

## Closure-based wrappers

`FoldOps`/`TreeOps` are *traits*, not structs. The library ships
two concrete impls of each:

```rust
// hylic/src/domain/shared/fold.rs:19
pub struct Fold<N, H, R> {
    pub(crate) impl_init:       Arc<dyn Fn(&N) -> H + Send + Sync>,
    pub(crate) impl_accumulate: Arc<dyn Fn(&mut H, &R) + Send + Sync>,
    pub(crate) impl_finalize:   Arc<dyn Fn(&H) -> R + Send + Sync>,
}

// hylic/src/graph/edgy.rs:18
pub struct Edgy<NodeT, EdgeT> {
    impl_visit: Arc<dyn Fn(&NodeT, &mut dyn FnMut(&EdgeT)) + Send + Sync>,
}
```

`Treeish<N> = Edgy<N, N>` is the standard tree carrier. Each is a
trivial `FoldOps`/`TreeOps` impl that delegates to the stored
`Arc<dyn Fn …>`. The shape is intentionally simple — the *interesting*
content of a fold lives in the closures, and `map_phases` /
`map_endpoints` are the slot-level rewrite primitives that produce a
new instance with replaced closures (see doc 04).

## The Executor side: `Exec<D, S>`

Executors are values, not types. The user-facing wrapper is

```rust
// hylic/src/exec/mod.rs:75
pub struct Exec<D, S>(pub(crate) S, PhantomData<D>);
```

`D` is a *domain* (Shared / Local / Owned — see doc 02), `S` is the
strategy (`fused::Spec`, `funnel::Spec`, …). The `Exec::run` inherent
method is the inferred-over-everything entry point:

```rust
// hylic/src/exec/mod.rs:95
pub fn run<N: 'static, H: 'static, R: 'static, G: TreeOps<N> + 'static>(
    &self, fold: &<D as Domain<N>>::Fold<H, R>, graph: &G, root: &N,
) -> R
where D: Domain<N>, S: Executor<N, R, D, G>
```

The full `<D as Domain<N>>::Fold<H, R>` projection is load-bearing:
it is what ties the fold's storage discipline (Arc / Rc / Box) to the
domain choice without making the user spell out the closure types.

## Lifecycle: `Spec` vs `Session`

For executors that hold resources (a thread pool, a counter), the
spec/session split lets the same `Exec<D, S>` shape express both the
configuration and the live, attached executor:

```rust
// hylic/src/exec/mod.rs:57
pub trait ExecutorSpec: Copy {
    type Resource<'r> where Self: 'r;
    type Session<'s>: 's where Self: 's;
    fn attach(self, resource: Self::Resource<'_>) -> Self::Session<'_>;
    fn with_session<R>(&self, f: impl for<'s> FnOnce(&Self::Session<'s>) -> R) -> R;
}
```

`Funnel::Spec` carries policy choices (queue, wake, accumulate); its
`Session` borrows a `funnel::Pool`. `Fused::Spec` is a unit type with
trivial session, illustrating that the trait is opt-in.

`Exec` is `repr(transparent)`-ish (no `repr` attribute, but a
`PhantomData` + a single field — the layout is the strategy's): the
domain is a phantom marker, the strategy is the only runtime payload.

## Why orthogonality matters in practice

Three independent values means three independent transformation
axes. A user can:

- `wrap_init` the fold to log every heap construction (axis 1);
- `filter_edges` the treeish to drop children that fail a predicate
  (axis 2);
- swap `fused::Spec` for `funnel::Spec::default(8)` to parallelize
  (axis 3),

without any of those edits touching the other two values. The
*composition* of the first two — a single `Lift` chain that combines
edge-filtering with init-wrapping — is doc 03's subject.

## See also

- [02-domain-system.md](./02-domain-system.md) — how `D` selects the
  closure storage discipline.
- [03-lift-and-cps.md](./03-lift-and-cps.md) — the cross-axis
  transform that lets Lifts operate on the `(treeish, fold)` pair
  generically.
- [05-funnel-executor.md](./05-funnel-executor.md) — the parallel
  executor strategy.
- [17-bare-lift.md](./17-bare-lift.md) — applying a Lift directly to
  a `(treeish, fold)` pair, no pipeline.
- `hylic-docs/book/src/concepts/separation.md` — the user-facing
  exposition of the same axes.
- `hylic-docs/book/src/intro.md`, `quickstart.md`.
