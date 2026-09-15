# 09 — Stage 1 (reshape) and Stage 2 (lift-chain): the typestate boundary

**Problem.** A pipeline carries two distinct vocabularies — Stage 1 *reshapes
base slots in place* (e.g. `SeedPipeline::filter_seeds` returns another
`SeedPipeline`); Stage 2 *stacks lift transforms* on top of an immutable base
(e.g. `Stage2Pipeline::wrap_init` returns
`Stage2Pipeline<Base, ComposedLift<L, ShapeLift<…>>>`). The crossing point is
`.lift()`. Sugars at the two stages share no method names; the type system
makes the stage at every call site unambiguous.

## Minified Rust problem statement

The three structs, verbatim:

```rust
// hylic-pipeline/src/seed/mod.rs:13 — ANCHOR seed_pipeline_struct
#[must_use]
pub struct SeedPipeline<D, N, Seed, H, R>
where D: Domain<N>,
      N: 'static, Seed: 'static, H: 'static, R: 'static,
{
    pub(crate) grow:            <D as Domain<N>>::Grow<Seed, N>,
    pub(crate) seeds_from_node: <D as Domain<N>>::Graph<Seed>,
    pub(crate) fold:            <D as Domain<N>>::Fold<H, R>,
}

// hylic-pipeline/src/treeish/mod.rs:12 — ANCHOR treeish_pipeline_struct
#[must_use]
pub struct TreeishPipeline<D, N, H, R>
where D: Domain<N>,
      N: 'static, H: 'static, R: 'static,
{
    pub(crate) treeish: <D as Domain<N>>::Graph<N>,
    pub(crate) fold:    <D as Domain<N>>::Fold<H, R>,
}

// hylic-pipeline/src/stage2/pipeline.rs:17 — ANCHOR stage2_pipeline_struct
#[must_use]
pub struct Stage2Pipeline<Base, L = IdentityLift> {
    pub(crate) base:     Base,
    pub(crate) pre_lift: L,
}
```

Two Stage-1 base shapes, one Stage-2 typestate that wraps either of them.

## Stage 1 — reshape in place

Both Stage-1 bases expose **a single primitive** named `reshape`. Stage-1
sugars are inherent methods that consume `self` and return another Stage-1
pipeline of (possibly different) type parameters; every sugar is a thin
wrapper over `reshape`.

For `SeedPipeline` the primitive is at `hylic-pipeline/src/seed/reshape.rs:15`:

```rust
pub fn reshape<N2, Seed2, H2, R2, FGrow, FSeeds, FFold>(
    self,
    reshape_grow:  FGrow,
    reshape_seeds: FSeeds,
    reshape_fold:  FFold,
) -> SeedPipeline<D, N2, Seed2, H2, R2>
where
    D: Domain<N2>,
    FGrow:  FnOnce(<D as Domain<N>>::Grow<Seed, N>)
                   -> <D as Domain<N2>>::Grow<Seed2, N2>,
    FSeeds: FnOnce(<D as Domain<N>>::Graph<Seed>)
                   -> <D as Domain<N2>>::Graph<Seed2>,
    FFold:  FnOnce(<D as Domain<N>>::Fold<H, R>)
                   -> <D as Domain<N2>>::Fold<H2, R2>,
```

`TreeishPipeline::reshape` (`hylic-pipeline/src/treeish/reshape.rs:13`) is
the same idea over its two slots.

The Stage-1 sugar surface is per-domain (trait-twin pattern — see doc 12):
`SeedSugarsShared` / `SeedSugarsLocal` in
`hylic-pipeline/src/sugars/seed_shared.rs:14` and
`hylic-pipeline/src/sugars/seed_local.rs:12`. Methods:

- `filter_seeds`, `wrap_grow`, `map_node_bi`, `map_seed_bi` — all return a
  `SeedPipeline<D, …, …, H, R>`.
- The trait declarations for both domains are line-for-line identical except
  for `Send + Sync` decoration on user closures (Shared) versus `Rc` storage
  and no `Send + Sync` (Local).

## Stage 2 — append a lift

`Stage2Pipeline<Base, L>` carries the Stage-1 base value plus an accumulated
lift chain `L`. The default `L` is `IdentityLift` (no transformation). Sugars
compose on top of `L` via the sole primitive `then_lift`, which wraps `L`
into `ComposedLift<L, L2>`. See
`hylic-pipeline/src/sugars/stage2_shared.rs:208`:

```rust
type With<L2> = Stage2Pipeline<Self, ComposedLift<IdentityLift, L2>>;
```

and `hylic-pipeline/src/sugars/stage2_shared.rs:249` for the
`Stage2Pipeline<Base, L>` blanket:

```rust
type With<L2> = Stage2Pipeline<Base, ComposedLift<L, L2>>;
```

Stage-2 sugar names: `wrap_init`, `wrap_accumulate`, `wrap_finalize`,
`zipmap`, `map_r_bi`, `filter_edges`, `memoize_by`, `wrap_visit`, `map_n_bi`,
`explain`, `explain_describe`. All return a new `Stage2Pipeline<Base,
ComposedLift<L, ShapeLift<…>>>`.

## The transition: `.lift()`

Both Stage-1 bases expose a single transition method:

```rust
// hylic-pipeline/src/seed/source.rs:52
impl<D, N, Seed, H, R> SeedPipeline<D, N, Seed, H, R>
where D: Domain<N> + Domain<SeedNode<N>>,
{
    pub fn lift(self) -> Stage2Pipeline<Self, IdentityLift> {
        Stage2Pipeline::new(self, IdentityLift)
    }
}

// hylic-pipeline/src/treeish/source.rs:40
impl<D, N, H, R> TreeishPipeline<D, N, H, R>
where D: Domain<N>,
{
    pub fn lift(self) -> Stage2Pipeline<Self, IdentityLift> {
        Stage2Pipeline::new(self, IdentityLift)
    }
}
```

After `.lift()` the chain is typed at `<Base::Wrap as Wrap>::Of<N>` —
`= N` for `TreeishPipeline` (Identity wrap) and `= SeedNode<N>` for
`SeedPipeline` (SeedWrap; the synthetic `EntryRoot` is prepended at
`.run` time, not at `.lift()`). See doc 10 for the `Wrap` mechanism.

## Why two stages, not one

Two reasons.

### Same-name disambiguation

The user-facing closure to a Stage-1 reshape and a Stage-2 lift have
different *types* even when they look similar. Compare:

- Stage 1: `SeedPipeline::map_node_bi(co: Fn(&N) -> N2, contra: Fn(&N2) -> N)`
  rewrites the `grow`, `seeds_from_node` and `fold` slots so the new
  pipeline's N is `N2`. There is no chain.
- Stage 2: `Stage2Pipeline::map_n_bi(co, contra)` appends a `ShapeLift` that
  changes the chain's input N from `<Wrap>::Of<UN>` to `<Wrap>::Of<UN2>`
  *without touching the base*.

The library deliberately uses **distinct names** (`map_node_bi` vs
`map_n_bi`) so that on hovering a method at a call site the stage is
unambiguous.

### Auto-lift asymmetry

`TreeishPipeline` auto-lifts on Stage-2 sugar invocation. The blanket impl
at `hylic-pipeline/src/sugars/stage2_shared.rs:199`:

```rust
impl<N, H, R> Stage2SugarsShared<N, H, R> for TreeishPipeline<Shared, N, H, R>
where /* ... */
{
    type Base = Self;
    type With<L2> = Stage2Pipeline<Self, ComposedLift<IdentityLift, L2>>;

    fn then_lift<L2>(self, l: L2) -> Self::With<L2> {
        self.lift().then_lift(l)
    }
}
```

So `tp.wrap_init(w)` works directly. **`SeedPipeline` does NOT auto-lift.**
Calling `sp.wrap_init(w)` on a `SeedPipeline` is a compile-time error — the
user must write `sp.lift().wrap_init(w)`.

This is intentional row-type traceability: for SeedWrap-rooted chains the
chain's input N becomes `SeedNode<UN>` after `.lift()`, and forcing the
explicit step makes the row's appearance traceable to a single line in user
source. In long chains, the ergonomic loss is compensated by clarity of
where `EntryRoot` enters scope.

`SeedPipeline::run` itself *does* elide the `.lift()` ceremony at the common
call site (see `hylic-pipeline/src/seed/run.rs:31` and `:68` — both delegate
to `self.clone().lift().run::<E, N>(...)`); the elision is not extended to
sugar dispatch.

## Stage2Base — the type-level bridge

The `Stage2Base` trait makes a Stage-1 base addressable from inside a
generic-over-`Base` Stage-2 body. Verbatim from
`hylic-pipeline/src/stage2/base.rs:22` (ANCHOR `stage2_base_trait`):

```rust
pub trait Stage2Base: TreeishSource + Sized {
    type Wrap: Wrap;
    type UserN: Clone + 'static;
    type RunInputs<'i, CurN: Clone + 'static>;
    type PreLift;

    fn provide_run_essentials<CurN: Clone + 'static, T>(
        &self,
        inputs: Self::RunInputs<'_, CurN>,
        cont: impl FnOnce(Self::PreLift,
                          &<Self::Wrap as Wrap>::Of<CurN>) -> T,
    ) -> T;
}
```

Three impls in the workspace: `TreeishPipeline` (single generic-over-D — see
`hylic-pipeline/src/treeish/stage2_base.rs:13`), `SeedPipeline<Shared, …>`
(`hylic-pipeline/src/seed/stage2_base_shared.rs:23`) and `SeedPipeline<Local,
…>` (`hylic-pipeline/src/seed/stage2_base_local.rs:16`). The two `SeedPipeline`
impls cannot be collapsed into one generic-over-D form — see doc 12 on the
trait-twin pattern and doc 11 on why the GAT crossing for `Domain::Grow<Seed,
N>` forces it.

`PreLift` is *intentionally unbounded* at the trait level. Bounding it in the
trait header (e.g. `type PreLift: Lift<…>`) would propagate the
`Domain<<Wrap>::Of<N>>` obligation through every site that names
`Stage2Base`. The bound is moved to the `run_with_inputs` use site instead;
see doc 11.

## See also

- [08-seed-node.md](./08-seed-lift-seed-node.md) — the SeedNode + EntryRoot row
- [10-wrap-dispatch.md](./10-wrap-dispatch.md) — Wrap as type-level dispatcher
- [11-stage2-base-run.md](./11-stage2-base-run.md) — the unified run body
- [12-trait-twin.md](./12-trait-twin.md) — Shared/Local trait-twin pattern
- `hylic-docs/book/src/pipeline/overview.md`
- `hylic-docs/book/src/pipeline/seed.md`
- `hylic-docs/book/src/pipeline/treeish.md`
- `hylic-docs/book/src/pipeline/lifted.md`
- `hylic-docs/book/src/design/pipeline_transformability.md`
