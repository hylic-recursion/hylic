# 03 — The `Lift` trait, CPS apply, and why composition needs continuations

A `Lift` is a domain-generic transformer over the `(treeish, fold)`
pair. It can change the carrier types `(N, H, R)`. To compose lifts
sequentially the *output* type chain has to flow through Rust's
inference; the only signature that lets that work is CPS.

## The trait, verbatim

```rust
// hylic/src/ops/lift/core.rs:31
pub trait Lift<D, N, H, R>
where D: Domain<N> + Domain<Self::N2>,
      N: Clone + 'static, H: Clone + 'static, R: Clone + 'static,
{
    type N2:   Clone + 'static;
    type MapH: Clone + 'static;
    type MapR: Clone + 'static;

    fn apply<T>(
        &self,
        treeish: <D as Domain<N>>::Graph<N>,
        fold:    <D as Domain<N>>::Fold<H, R>,
        cont: impl FnOnce(
            <D as Domain<Self::N2>>::Graph<Self::N2>,
            <D as Domain<Self::N2>>::Fold<Self::MapH, Self::MapR>,
        ) -> T,
    ) -> T;
}
```

Four trait parameters (`D`, `N`, `H`, `R`), three associated outputs
(`N2`, `MapH`, `MapR`), one CPS method `apply<T>` that hands the
transformed pair to `cont` and returns `cont`'s result `T`.

Note the trait-level `where D: Domain<N> + Domain<Self::N2>` clause:
the trait body assumes `D` is a domain over both the input N and the
output N2, so impls don't need to restate it.

## Why direct return doesn't compose

Imagine a non-CPS variant:

```rust
// (sketch — does NOT exist in the code)
fn apply(
    self,
    t: <D as Domain<N>>::Graph<N>,
    f: <D as Domain<N>>::Fold<H, R>,
) -> (<D as Domain<Self::N2>>::Graph<Self::N2>,
      <D as Domain<Self::N2>>::Fold<Self::MapH, Self::MapR>);
```

For two-step composition `L1 → L2`, the outer's `apply` would need
to call `L1::apply(t, f)`, destructure, then call `L2::apply` on the
intermediate pair. The intermediate types `(L1::N2, L1::MapH,
L1::MapR)` are *associated types of an unnamed expression*. Rust's
inference will accept the destructure when it has a concrete `L1`,
but `ComposedLift<L1, L2>: Lift<D, N, H, R>` must be an *impl*, and
inside that impl Rust insists every type be expressible as a
projection — `<L1 as Lift<D,N,H,R>>::N2` etc. The `L2::apply` call
then forces a `<L2 as Lift<D, <L1 as Lift<D,N,H,R>>::N2,
<L1 as …>::MapH, <L1 as …>::MapR>>` projection, and the further
nested compose `ComposedLift<ComposedLift<L1, L2>, L3>` quickly
saturates the prover with deep projection chains.

CPS sidesteps the chain. The caller's continuation type `T` flows
through every nested apply, and the inner-most `apply` decides what
`T` is by calling the outermost user-supplied `cont`:

```rust
// hylic/src/ops/lift/composed.rs:43
fn apply<T>(
    &self,
    treeish: <D as Domain<N>>::Graph<N>,
    fold:    <D as Domain<N>>::Fold<H, R>,
    cont: impl FnOnce(
        <D as Domain<L2::N2>>::Graph<L2::N2>,
        <D as Domain<L2::N2>>::Fold<L2::MapH, L2::MapR>,
    ) -> T,
) -> T {
    self.inner.apply(treeish, fold, |t1, f1| {
        self.outer.apply(t1, f1, cont)
    })
}
```

`t1` and `f1` are *bound by the closure*, never named at the type
level by the caller. Rust's inference picks them up from the
preceding `apply`'s output position — a job it does well — and the
chain's final type `T` is fixed once at the outermost call. Each
intermediate associated-type set is consumed by the next `apply`'s
input position, never returned.

## The three concrete `Lift` impls

### `IdentityLift` — polymorphic unit

```rust
// hylic/src/ops/lift/identity.rs:17
impl<D, N, H, R> Lift<D, N, H, R> for IdentityLift
where D: Domain<N>,
      N: Clone + 'static, H: Clone + 'static, R: Clone + 'static,
{
    type N2   = N;
    type MapH = H;
    type MapR = R;

    fn apply<T>(
        &self,
        treeish: <D as Domain<N>>::Graph<N>,
        fold:    <D as Domain<N>>::Fold<H, R>,
        cont: impl FnOnce(
            <D as Domain<N>>::Graph<N>,
            <D as Domain<N>>::Fold<H, R>,
        ) -> T,
    ) -> T {
        cont(treeish, fold)
    }
}
```

Domain-polymorphic (works on Shared / Local / Owned alike — note no
`ShapeCapable` bound), preserves all three types, just calls `cont`.
This is the unit of `ComposedLift` composition.

### `ComposedLift<L1, L2>` — atom of composition

```rust
// hylic/src/ops/lift/composed.rs:12
#[must_use]
pub struct ComposedLift<L1, L2> {
    pub(crate) inner: L1,
    pub(crate) outer: L2,
}
```

Constructed via `compose`:

```rust
// hylic/src/ops/lift/composed.rs:27
pub fn compose(inner: L1, outer: L2) -> Self {
    ComposedLift { inner, outer }
}
```

The impl's bounds are where the type chaining is enforced — the
domain has to be a `Domain` over *all three* node types (input, mid,
output), and `L2` has to consume `L1`'s outputs:

```rust
// hylic/src/ops/lift/composed.rs:32
impl<D, N, H, R, L1, L2> Lift<D, N, H, R> for ComposedLift<L1, L2>
where
    D: Domain<N> + Domain<L1::N2> + Domain<L2::N2>,
    N: Clone + 'static, H: Clone + 'static, R: Clone + 'static,
    L1: Lift<D, N, H, R>,
    L2: Lift<D, L1::N2, L1::MapH, L1::MapR>,
{
    type N2   = L2::N2;
    type MapH = L2::MapH;
    type MapR = L2::MapR;
    /* apply via nested CPS — see above */
}
```

Note `D: Domain<L1::N2>`: the *intermediate* domain crossing must
exist. Without it the `apply` body can't form the middle
`<D as Domain<L1::N2>>::Graph<L1::N2>` type, even though that type
is only ephemeral. This is one of the spots where the
"only-domain-as-trait-param" choice (doc 02) costs noise — every
`ComposedLift` site has to recite all the intermediate `Domain<…>`
bounds.

### `ShapeLift<…>` — the universal store-three-xforms lift

Doc 04 covers this. Briefly: every library lift (`wrap_init_lift`,
`zipmap_lift`, `n_lift`, `phases_lift`, `treeish_lift`,
`explainer_lift`, …) is a `ShapeLift` value, constructed by a
domain-side function. The generic Lift composition machinery sees a
homogeneous tree of `ComposedLift`s with `ShapeLift` and `SeedLift`
leaves.

### `SeedLift<D, N, Seed, H>` — the finishing lift

Doc 08 covers this. Briefly: `N2 = SeedNode<N>`, `MapH = H`,
`MapR = R`. Composes the seed-fan-out treeish on top of the user's
treeish and adds an `EntryRoot`-aware init slot to the fold. Closed
form, not user-constructed during a chain — assembled by
`Stage2Pipeline::run` at call time (`hylic/src/ops/lift/seed_lift.rs:1-40`).

## Capability markers

Two blanket markers refine `Lift` for the executor side:

```rust
// hylic/src/ops/lift/capability.rs:82
pub trait PureLift<D, N, H, R>:
    Lift<D, N, H, R> + Clone + 'static
where /* Clone + 'static on outputs */ {}

// hylic/src/ops/lift/capability.rs:107
pub trait ShareableLift<D, N, H, R>:
    PureLift<D, N, H, R> + Send + Sync
where /* Send + Sync + 'static on every type */ {}
```

`PureLift` is what sequential `Fused` consumes; `ShareableLift` adds
the `Send + Sync` bounds parallel `Funnel` requires. Both are
blanket-impl'd, never written by users.

## Bounds you'll see everywhere

The mandatory `Clone + 'static` on `N`, `H`, `R` — and on `N2`,
`MapH`, `MapR` — is unavoidable: the Lift trait body returns
references to *projections* of `D::Fold<…>` and `D::Graph<…>`, and
those types in turn store `Arc<dyn Fn(&Foo) -> Bar + …>` closures
which are `'static`-bound by the boxing. `Clone` is needed so a
`ShapeLift`'s xforms can clone the captured closure data when applied
(see `apply_treeish_xform` and friends in doc 02).

The bounds *don't* go any further: `Lift::apply` deliberately takes
its `treeish` and `fold` *by value* (consuming them), not `&` —
because the typical lift body wants to capture them into the new
closure, and a `&` borrow forces an extra `clone` on every call.
Calls feed values; `Clone + 'static` ensures the values can be
captured.

## See also

- [02-domain-system.md](./02-domain-system.md) — `Domain<N>` is what
  `D` ranges over; the trait bound `D: Domain<N> + Domain<Self::N2>`
  lives here.
- [04-shape-lift.md](./04-shape-lift.md) — the universal Lift that
  most library lifts reduce to.
- [08-seed-lift-seed-node.md](./08-seed-lift-seed-node.md) — the
  finishing Lift that closes the Seed axis.
- [17-bare-lift.md](./17-bare-lift.md) — applying a Lift directly
  via `LiftBare::apply_bare` / `LiftBare::run_on`.
- [11-stage2-base-run.md](./11-stage2-base-run.md) — how
  `Stage2Pipeline` threads CPS through the pipeline's run path.
- `hylic-docs/book/src/concepts/lifts.md` — user-facing intro.
- `hylic-docs/book/src/pipeline/custom_lift.md` — writing one.
