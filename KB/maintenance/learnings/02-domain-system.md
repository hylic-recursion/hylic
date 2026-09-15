# 02 — Shared / Local / Owned: closure storage as a domain

Closure storage controls the `Send`/`Sync`/`Clone` capabilities of the
fold, and a parallel executor needs `Send + Sync` while a sequential
one does not. The library factors that choice into a *domain* trait
with three impls (`Shared`, `Local`, `Owned`) and exposes the closure
types through GAT projections so user signatures never have to spell
out `Arc<dyn Fn …>`.

## The trait, verbatim

```rust
// hylic/src/domain/mod.rs:40
pub trait Domain<N: 'static>: 'static {
    type Fold<H: 'static, R: 'static>: FoldOps<N, H, R>;
    type Graph<E: 'static> where E: 'static;
    type Grow<Seed: 'static, NOut: 'static>;

    fn make_fold<H: 'static, R: 'static>(
        init: impl Fn(&N) -> H       + Send + Sync + 'static,
        acc:  impl Fn(&mut H, &R)    + Send + Sync + 'static,
        fin:  impl Fn(&H) -> R       + Send + Sync + 'static,
    ) -> Self::Fold<H, R>;

    fn make_grow<Seed: 'static, NOut: 'static>(
        f: impl Fn(&Seed) -> NOut + Send + Sync + 'static,
    ) -> Self::Grow<Seed, NOut>;
    /* + invoke_grow, make_graph */
}
```

(`hylic/src/domain/mod.rs:41-69`.) Three GATs, three constructors
(`make_fold` / `make_grow` / `make_graph`), one shared `Send + Sync`
input bound at construction time.

## Why GATs

The closure storage type genuinely differs per domain:

| Domain | `Fold<H, R>` | `Grow<Seed, NOut>` |
|---|---|---|
| `Shared` | `shared::fold::Fold<N, H, R>` (Arc-backed) | `Arc<dyn Fn(&Seed) -> NOut + Send + Sync>` |
| `Local`  | `local::Fold<N, H, R>` (Rc-backed)  | `Rc<dyn Fn(&Seed) -> NOut>` |
| `Owned`  | `owned::Fold<N, H, R>` (Box-backed) | `Box<dyn Fn(&Seed) -> NOut>` |

Mapping by the domain marker `D`, GATs hand back the right concrete
type at every use site. From `domain/mod.rs:92`:

```rust
type Grow<Seed: 'static, NOut: 'static> = Arc<dyn Fn(&Seed) -> NOut + Send + Sync>;
```

```rust
// hylic/src/domain/mod.rs:132 (Local)
type Grow<Seed: 'static, NOut: 'static> = Rc<dyn Fn(&Seed) -> NOut>;
```

```rust
// hylic/src/domain/mod.rs:167 (Owned)
type Grow<Seed: 'static, NOut: 'static> = Box<dyn Fn(&Seed) -> NOut>;
```

Same signature, three storages.

## The (a-uniform) input bound

The `make_fold`/`make_grow` input closures all carry `Send + Sync +
'static` — *uniformly across domains*. Local stores into `Rc` and
Owned into `Box`, so neither *needs* `Send + Sync` at storage time;
they shed the bound there.

The doc comment on the trait (`hylic/src/domain/mod.rs:30-38`) calls
this convention `(a-uniform)`. Justification: domain-generic Lift
bodies can write `D::make_fold(..)` once without per-domain
`where`-clauses on the closure, at the cost of slightly tighter input
bounds for Local/Owned consumers. The per-domain `FoldTransformsByRef`
/ `FoldTransformsByValue` traits (doc 04 / `ops/fold.rs`) carry their
real per-domain bounds for direct, non-generic uses.

## Three storage shapes, one fold contract

```rust
// hylic/src/domain/shared/fold.rs:19
pub struct Fold<N, H, R> {
    pub(crate) impl_init:       Arc<dyn Fn(&N) -> H + Send + Sync>,
    pub(crate) impl_accumulate: Arc<dyn Fn(&mut H, &R) + Send + Sync>,
    pub(crate) impl_finalize:   Arc<dyn Fn(&H) -> R + Send + Sync>,
}
```

```rust
// hylic/src/domain/local/mod.rs:29
pub struct Fold<N, H, R> {
    pub(crate) impl_init:       Rc<dyn Fn(&N) -> H>,
    pub(crate) impl_accumulate: Rc<dyn Fn(&mut H, &R)>,
    pub(crate) impl_finalize:   Rc<dyn Fn(&H) -> R>,
}
```

Owned uses `Box<dyn Fn …>`. All three implement `FoldOps<N, H, R>` by
delegating to the stored closures (so `Executor::run` accepts any of
them). They differ in `Clone` (yes / yes / no) and `Send + Sync` (yes
/ no / no).

`Clone` impls are written manually rather than `#[derive(Clone)]`:
deriving would synthesise a `where N: Clone, H: Clone, R: Clone`
bound on the impl block (the derive macro's standard structural
expansion) which over-bounds. The manual impl just clones the
`Arc`/`Rc`, which works for any `N, H, R`. See
`hylic/src/domain/shared/fold.rs:26-34`.

Owned does not implement `Clone` at all (single owner of a `Box`).

## ShapeCapable — the lift extension

A second trait extends `Domain<N>` with the storage types Lifts need
(treeish-side and fold-side rewrite slots, plus an entry-heap thunk):

```rust
// hylic/src/ops/lift/capability.rs:25
pub trait ShapeCapable<N: 'static>: Domain<N> {
    type GrowXform<N2: 'static>: Clone + 'static;
    type TreeishXform<N2: 'static>: Clone + 'static;
    type FoldXform<H, R, N2, H2, R2>: Clone + 'static
    where H: 'static, R: 'static, N2: 'static, H2: 'static, R2: 'static;

    fn apply_grow_xform<Seed: 'static, N2: 'static>(
        t: &Self::GrowXform<N2>,
        g: <Self as Domain<N>>::Grow<Seed, N>,
    ) -> <Self as Domain<N2>>::Grow<Seed, N2>
    where Self: Domain<N2>;
    /* + apply_treeish_xform, apply_fold_xform, identity_*_xform,
         fuse_grow_with_seeds, type EntryHeap<H> */
}
```

`Shared` and `Local` both implement `ShapeCapable<N>`; `Owned` does
*not*, because its single-owner storage cannot back the `Clone +
'static` bound on the `*Xform` types. Owned therefore admits the
direct fold/treeish sugars but not the Lift composition algebra.

The `EntryHeap<H>` GAT is `Arc<dyn Fn() -> H + Send + Sync>` on
Shared (`hylic/src/domain/shared/shape_capable.rs:108`) and an
`Rc<…>` on Local. It carries the heap-thunk for `SeedLift`'s synthetic
root node — domain-generic, no hand-rolled discriminator enum.

## The "GAT-on-trait isn't injective" problem

Domain markers are deliberately *not* on the `Lift` trait itself.
A naive design might write `trait Lift { type D: Domain<…>; … }`,
but Rust's GAT machinery does not invert the `<L::D as Domain<L::N2>>`
projection during inference, so callers cannot recover `D` from a
`Lift` value. Instead, `D` is a trait-level type parameter
(`pub trait Lift<D, N, H, R>` — `hylic/src/ops/lift/core.rs:31`),
and the executor wrapper `Exec<D, S>` carries `D` as `PhantomData`
on the strategy. This is one of the costs catalogued in doc 19; the
helper-pinning trick that mitigates it lives in doc 13.

## See also

- [04-shape-lift.md](./04-shape-lift.md) — `ShapeLift` builds on
  `ShapeCapable`'s xform GATs.
- [13-gat-helpers.md](./13-gat-helpers.md) — the per-domain helper
  functions that pin `Self = Shared` so `<Self as Domain<N2>>::Foo`
  reduces inside generic-impl bodies.
- [19-accepted-debts.md](./19-accepted-debts.md) — the
  Shared/Local duplication that GAT non-injectivity forces.
- [15-parallel-lifts.md](./15-parallel-lifts.md) — the consumers
  that genuinely require `Send + Sync` and therefore Shared.
- `hylic-docs/book/src/concepts/domains.md` — user-facing summary.
- `hylic-docs/book/src/design/domains.md` — legacy design notes.
