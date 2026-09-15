# 04 — `ShapeLift`: the universal store-three-xforms lift

Every library lift other than `SeedLift` reduces to "store a
treeish-side rewrite and a fold-side rewrite, apply them in
`Lift::apply`". `ShapeLift` is that universal carrier, and the
sugars (`wrap_init_lift`, `zipmap_lift`, `n_lift`, `phases_lift`,
`treeish_lift`, `map_r_bi_lift`, `filter_edges_lift`, …) are
constructor functions that build a `ShapeLift` with the right two
xforms for the operation.

## The struct, verbatim

```rust
// hylic/src/ops/lift/shape.rs:18
pub struct ShapeLift<D, N, H, R, N2, H2, R2>
where D: ShapeCapable<N> + Domain<N2>,
      N:  Clone + 'static, H:  Clone + 'static, R:  Clone + 'static,
      N2: Clone + 'static, H2: Clone + 'static, R2: Clone + 'static,
{
    pub(crate) treeish_xform: D::TreeishXform<N2>,
    pub(crate) fold_xform:    D::FoldXform<H, R, N2, H2, R2>,
}
```

Two slots. The `Lift` impl reads them and dispatches via
`ShapeCapable::apply_treeish_xform` / `apply_fold_xform`:

```rust
// hylic/src/ops/lift/shape.rs:67
fn apply<T>(
    &self,
    treeish: <D as Domain<N>>::Graph<N>,
    fold:    <D as Domain<N>>::Fold<H, R>,
    cont: impl FnOnce(
        <D as Domain<N2>>::Graph<N2>,
        <D as Domain<N2>>::Fold<H2, R2>,
    ) -> T,
) -> T {
    cont(
        D::apply_treeish_xform::<N2>(&self.treeish_xform, treeish),
        D::apply_fold_xform::<H, R, N2, H2, R2>(&self.fold_xform, fold),
    )
}
```

That is the entire body. Everything interesting in a library lift is
in *what closures got stored in those two GAT slots* by the
constructor.

## The slot types depend on the domain

For `Shared`:

```rust
// hylic/src/domain/shared/shape_capable.rs:38
impl<N: 'static> ShapeCapable<N> for Shared {
    type GrowXform<N2: 'static> =
        Arc<dyn Fn(&N) -> N2 + Send + Sync>;

    type TreeishXform<N2: 'static> =
        Arc<dyn Fn(&Edgy<N, N>) -> Edgy<N2, N2> + Send + Sync>;

    type FoldXform<H, R, N2, H2, R2> =
        Arc<dyn Fn(Fold<N, H, R>) -> Fold<N2, H2, R2> + Send + Sync>
        where H: 'static, R: 'static, N2: 'static, H2: 'static, R2: 'static;
    /* + apply_*_xform, identity_*_xform, fuse_grow_with_seeds, EntryHeap */
}
```

For `Local` the same shape with `Rc` and no `Send + Sync`. `Owned`
does not implement `ShapeCapable` — `Box`'s single-owner discipline
can't satisfy `Clone + 'static` on the xform GATs.

## The three primitives — `phases_lift`, `treeish_lift`, `n_lift`

Each domain ships three primitives that cover the three orthogonal
cases (fold-only, treeish-only, coordinated N-change).

### `phases_lift` — fold-side rewrite

```rust
// hylic/src/domain/shared/shape_lifts/primitives.rs:53
pub fn phases_lift<N, H, R, NewH, NewR, MI, MA, MF>(
    mi: MI, ma: MA, mf: MF,
) -> ShapeLift<Shared, N, H, R, N, NewH, NewR>
where
    N: Clone + 'static, H: Clone + 'static, R: Clone + 'static,
    NewH: Clone + 'static, NewR: Clone + 'static,
    MI: Fn(Arc<dyn Fn(&N) -> H + Send + Sync>)
        -> Arc<dyn Fn(&N) -> NewH + Send + Sync>
        + Send + Sync + 'static,
    MA: Fn(Arc<dyn Fn(&mut H, &R) + Send + Sync>)
        -> Arc<dyn Fn(&mut NewH, &NewR) + Send + Sync>
        + Send + Sync + 'static,
    MF: Fn(Arc<dyn Fn(&H) -> R + Send + Sync>)
        -> Arc<dyn Fn(&NewH) -> NewR + Send + Sync>
        + Send + Sync + 'static,
```

Builds a `FoldXform` closure that maps each phase via `mi`, `ma`,
`mf` (using `FoldTransformsByRef::map_phases` on the input fold) and
pairs it with `identity_treeish_xform`.

The verbosity of the bounds is the point: the user supplies *closure
mappers* (functions that take an `Arc<dyn Fn …>` and return a
possibly-differently-typed `Arc<dyn Fn …>`), not raw closures. This
is what lets `wrap_init` curry the user's wrapper with the *prior*
init closure (see below).

### `treeish_lift` — treeish-side rewrite

```rust
// hylic/src/domain/shared/shape_lifts/primitives.rs:100
pub fn treeish_lift<N, H, R, MT>(
    mt: MT,
) -> ShapeLift<Shared, N, H, R, N, H, R>
where
    N: Clone + 'static, H: Clone + 'static, R: Clone + 'static,
    MT: Fn(Edgy<N, N>) -> Edgy<N, N> + Send + Sync + 'static,
```

Stores the user's `Edgy → Edgy` rewrite as the treeish slot, pairs it
with `identity_fold_xform`. `filter_edges_lift`, `wrap_visit_lift`,
and `memoize_by_lift` all reduce to this with appropriate `mt`.

### `n_lift` — coordinated N-change

```rust
// hylic/src/domain/shared/shape_lifts/primitives.rs:131
pub fn n_lift<N, H, R, N2, BT, FC>(
    build_treeish: BT,
    fold_contra:   FC,
) -> ShapeLift<Shared, N, H, R, N2, H, R>
where
    N:  Clone + 'static, H: Clone + 'static, R: Clone + 'static,
    N2: Clone + 'static,
    BT: Fn(&Edgy<N, N>) -> Edgy<N2, N2> + Send + Sync + 'static,
    FC: Fn(&N2) -> N + Send + Sync + 'static,
```

Builds a new treeish in N2-space and contramaps the fold's `init`
slot to accept `&N2`. The two operations have to happen in lockstep
— hence "coordinated". A Stage-2 `n_lift` does *not* propagate
through the seed dispatch (the grow axis is gone by then; see the
inline comment at `primitives.rs:129`).

## The fold-side sugars

Every fold-side library lift is a one-line composition over
`phases_lift` with one of the three slots set non-trivially.

### `wrap_init_lift` — curry user wrapper with prior init

```rust
// hylic/src/domain/shared/shape_lifts/fold_sugars.rs:15
pub fn wrap_init_lift<N, H, R, W>(wrapper: W) -> ShapeLift<Shared, N, H, R, N, H, R>
where
    N: Clone + 'static, H: Clone + 'static, R: Clone + 'static,
    W: Fn(&N, &dyn Fn(&N) -> H) -> H + Send + Sync + 'static,
{
    let w = Arc::new(wrapper);
    let mi = move |old: Arc<dyn Fn(&N) -> H + Send + Sync>|
               -> Arc<dyn Fn(&N) -> H + Send + Sync> {
        let w = w.clone();
        Arc::new(move |n: &N| w(n, &*old))
    };
    Shared::phases_lift::<N, H, R, H, R, _, _, _>(
        mi,
        Shared::identity_acc_mapper::<H, R>(),
        Shared::identity_fin_mapper::<H, R>(),
    )
}
```

The wrapper signature `Fn(&N, &dyn Fn(&N) -> H) -> H` lets the user
*observe and modify* the prior init's behaviour: the second argument
is the wrapped-over closure, callable as `prior(n)` from inside the
new closure. Same shape for `wrap_accumulate_lift` and
`wrap_finalize_lift`.

### `zipmap_lift` — pair the result with an extra

```rust
// hylic/src/domain/shared/shape_lifts/fold_sugars.rs:75
pub fn zipmap_lift<N, H, R, Extra, M>(mapper: M)
    -> ShapeLift<Shared, N, H, R, N, H, (R, Extra)>
where
    N: Clone + 'static, H: Clone + 'static, R: Clone + 'static,
    Extra: Clone + 'static,
    M: Fn(&R) -> Extra + Send + Sync + 'static,
```

Output `R` becomes `(R, Extra)`. The accumulate-mapper rewrites the
prior accumulate to drop `Extra` (looks at `r.0` only); the
finalize-mapper produces both halves. R-axis only — the `H` stays.

## The sugar-method layer

User code rarely calls `Shared::wrap_init_lift(…)` and then
`then_lift(…)`. Instead it calls inherent sugar methods on a pipeline:

```rust
// pipeline-side (paraphrased; see hylic-pipeline/src/sugars/)
chain.wrap_init(|n, prior| { /* … */ })
```

The sugar method internally constructs the appropriate `ShapeLift`
via `Shared::wrap_init_lift` (or `Local::wrap_init_lift`) and chains
it via `ComposedLift::compose`. The sugar layer never adds new types
— it just hides the `_lift` constructor name and the `compose`
boilerplate.

## Why `ShapeCapable` is the right gate

A `ShapeLift` exists *only* over a `ShapeCapable<N>` domain, not a
plain `Domain<N>`. The clone-able xform GATs are what make
`ComposedLift<L1, ShapeLift<D, …>>::clone()` work — composed lifts
clone by cloning their parts, and parts include `Arc<dyn Fn …>`
xform closures. `Owned` cannot ship those (no `Clone`), so `Owned`
admits the direct fold sugars (e.g. `Fold::wrap_init` consuming
`self`) but not the lift-composition algebra. This is by design;
single-owner pipelines exist only as flat one-shot use sites in
`hylic-pipeline/src/owned/`.

## See also

- [03-lift-and-cps.md](./03-lift-and-cps.md) — the `Lift` trait and
  `ComposedLift` machinery `ShapeLift` plugs into.
- [02-domain-system.md](./02-domain-system.md) — `ShapeCapable<N>`'s
  GAT slots and the per-domain xform storage.
- [10-wrap-dispatch.md](./10-wrap-dispatch.md) — the sugar-method
  layer that builds `ShapeLift`s from user closures.
- [13-gat-helpers.md](./13-gat-helpers.md) — `shared_grow` /
  `shared_graph` / `shared_fold` and why they exist.
- [14-explainer.md](./14-explainer.md) — `explainer_lift` is a
  `ShapeLift` consumer; the result type traces every node.
- `hylic-docs/book/src/concepts/transforms.md` — the user view.
- `hylic-docs/book/src/pipeline/sugars.md` — the user-facing sugar
  catalog.
