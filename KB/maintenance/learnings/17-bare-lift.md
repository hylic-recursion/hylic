# 17 — Bare lift application: `LiftBare` and zero-cost

**Problem.** Apply a single `Lift` to a `(treeish, fold)` pair without
any pipeline machinery. The `LiftBare` blanket trait gives
`apply_bare` (returns the transformed pair) and
`run_on(&exec, treeish, fold, &root)` (apply + run in one call).

## Minified Rust problem statement

`hylic/src/ops/lift/bare.rs:13` (ANCHOR `lift_bare_trait`):

```rust
pub trait LiftBare<D, N, H, R>: Lift<D, N, H, R>
where D: ShapeCapable<N> + Domain<Self::N2>,
      N: Clone + 'static, H: Clone + 'static, R: Clone + 'static,
      Self::N2:   Clone + 'static,
      Self::MapH: Clone + 'static,
      Self::MapR: Clone + 'static,
{
    fn apply_bare(
        &self,
        treeish: <D as Domain<N>>::Graph<N>,
        fold:    <D as Domain<N>>::Fold<H, R>,
    ) -> (<D as Domain<Self::N2>>::Graph<Self::N2>,
          <D as Domain<Self::N2>>::Fold<Self::MapH, Self::MapR>)
    {
        self.apply(treeish, fold, |t, f| (t, f))
    }
    /* run_on */
}
```

Blanket impl at `hylic/src/ops/lift/bare.rs:57`: `impl<L, D, N, H, R>
LiftBare<D, N, H, R> for L where L: Lift<D, N, H, R>, …`. Every
`Lift` is automatically a `LiftBare`. There is no per-impl work.

## What `apply_bare` does that `Lift::apply` does not

`Lift::apply<T>(treeish, fold, cont) -> T` is the CPS form (see doc 03).
Composition needs CPS to thread unnamed associated types; the bare path
does not need it. `apply_bare` is the trivial dimap:

```rust
self.apply(treeish, fold, |t, f| (t, f))
```

The library's continuation collapses to identity. The result type
escapes the `apply<T>` continuation as the GAT-typed pair
`(<D as Domain<N2>>::Graph<N2>, <D as Domain<N2>>::Fold<MapH, MapR>)`
and is returned to the caller. No extra cost; the closure is
monomorphised inline.

## `run_on` — apply and run in one call

`hylic/src/ops/lift/bare.rs:37`:

```rust
fn run_on<E>(
    &self,
    exec:    &E,
    treeish: <D as Domain<N>>::Graph<N>,
    fold:    <D as Domain<N>>::Fold<H, R>,
    root:    &Self::N2,
) -> Self::MapR
where
    E: Executor<
        Self::N2, Self::MapR, D,
        <D as Domain<Self::N2>>::Graph<Self::N2>,
    >,
    <D as Domain<Self::N2>>::Graph<Self::N2>: TreeOps<Self::N2>,
{
    let (t, f) = self.apply_bare(treeish, fold);
    exec.run(&f, &t, root)
}
```

Note: `Executor` is parametrised over `(N, R, D, G)`, so the bound is
`Executor<Self::N2, Self::MapR, D, <D as Domain<Self::N2>>::Graph<Self::N2>>`.
The graph parameter is `D::Graph<N2>` — the GAT crossing is explicit
in the bound.

## When to use bare vs pipeline

- **Single lift.** No pipeline indirection, no Stage-1/Stage-2 typestate
  ceremony. Construct via `Shared::wrap_init_lift::<N, H, R, _>(w)` and
  call `.run_on(&dom::FUSED, treeish, fold, &root)`.
- **Library-on-hylic-only.** A consumer that depends on `hylic` (not
  `hylic-pipeline`) can still build and apply lifts. Bare keeps the
  dependency surface minimal.
- **Benchmarking parallel lifts in isolation.** `ParLazy` and `ParEager`
  from `hylic-parallel-lifts` are `Lift` impls. `run_on` measures them
  without the pipeline frame. The user-facing book section in
  `hylic-docs/book/src/pipeline/overview.md:147` ("Parallel lifts
  are being benchmarked") refers to this exact use.
- **Composing several lifts without a pipeline.** Use
  `ComposedLift::compose(l1, l2)` and apply the composition.

## SeedLift never goes through the bare path

`Lift::apply` takes `(treeish, fold, cont)`; on most lifts this is
self-contained. `SeedLift` is a different beast — it composes
entry-seed dispatch on top of `(grow, seeds, fold)` and is assembled
internally by `Stage2Pipeline::run` at call time, with the `grow`
closure pulled from the `SeedPipeline` slot
(`hylic/src/ops/lift/seed_lift.rs:42`, ANCHOR `seed_lift_struct`).

`apply_bare` synthesises a panic-grow that the lift in question must
not invoke at runtime. Stated in the book at
`hylic-docs/book/src/pipeline/overview.md:168`:

```text
let panic_grow = <D as Domain<N>>::make_grow::<(), N>(|_: &()| {
    unreachable!("LiftBare::apply_bare synthesises a panic-grow; no Lift impl invokes grow at runtime")
});
self.apply::<(), _>(panic_grow, treeish, fold, |_g, t, f| (t, f))
```

(That snippet refers to a hypothetical 3-slot `Lift::apply` with grow
threaded through; the actual `Lift::apply` in the source is 2-slot —
grow lives only on `SeedLift`, composed via `Stage2Pipeline::run` not
via the `Lift` trait. The book preserves the panic-grow design as
documentation of the invariant: no `Lift` impl reads grow at runtime.)

## `ComposedLift::compose` — no pipeline needed

`hylic/src/ops/lift/composed.rs:24`:

```rust
impl<L1, L2> ComposedLift<L1, L2> {
    pub fn compose(inner: L1, outer: L2) -> Self {
        ComposedLift { inner, outer }
    }
}
```

The `Lift` impl on `ComposedLift` is the canonical CPS
trampoline (`composed.rs:43`): `inner.apply(treeish, fold, |t1, f1|
outer.apply(t1, f1, cont))`. Compose any number of lifts this way,
then `.run_on(&exec, treeish, fold, &root)`.

## Zero-cost — when the closure-fold layer disappears

`apply_bare` still routes through the GAT-typed `Fold`/`Graph` — for
Shared that's `Arc<dyn Fn…>` storage; for Local it's `Rc<dyn Fn…>`;
for Owned, `Box<dyn Fn…>`. Every `init`/`accumulate`/`finalize` call
goes through a `dyn Fn` pointer.

For zero-cost — i.e. monomorphised, statically-dispatched fold — the
consumer writes a custom `FoldOps + TreeOps` impl directly and bypasses
the `Domain::Fold` indirection entirely. The cookbook chapter
`hylic-docs/book/src/cookbook/zero_cost_performance.md` covers this.
The bare-lift path is *not* the zero-cost path; the trait-based
zero-cost path requires a custom executor that consumes
`FoldOps + TreeOps` directly, not `D::Fold` slots.

## See also

- [03-lift-and-cps.md](./03-lift-and-cps.md) — why `apply` is CPS
- [04-shape-lift.md](./04-shape-lift.md) — `wrap_init_lift`,
  `n_lift`, `phases_lift` constructors that produce `Lift` values
- [08-seed-lift-seed-node.md](./08-seed-lift-seed-node.md) — why
  SeedLift is library-internal and not bare-applicable
- [18-crate-split.md](./18-crate-split.md) — `Executor` /
  `ExecutorSpec` separation; what `&E: Executor<…>` actually requires
- `hylic-docs/book/src/concepts/lifts.md` — the `Lift` algebra
- `hylic-docs/book/src/pipeline/overview.md:118` — "Alternative: bare
  lift application"
- `hylic-docs/book/src/cookbook/zero_cost_performance.md` — when to
  drop the closure-fold entirely
