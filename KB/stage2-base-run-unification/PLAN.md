# Stage-2 base run unification

## Why

After `seed-pipeline-unification` collapsed the *sugar* surface across
treeish-rooted and seed-rooted Stage-2 chains via `Wrap` dispatch, the
*run* path remained split across two near-identical files
(`stage2/run/seed_shared.rs`, `stage2/run/seed_local.rs`). The bodies
differ only in `Arc` vs `Rc`, `Send + Sync` decoration, and the
`gat_helpers` set.

The treeish-rooted run path has zero per-domain duplication: it goes
through the blanket `PipelineExec::run_from_node` over `TreeishSource`.
The seed-rooted side never joined that party because `Wrap` was a
type-only marker — it didn't carry the run-time machinery (the
SeedLift composition + EntryRoot dispatch).

This plan extends `Stage2Base` to carry the run-time machinery (just
as it already carries the type-level `Wrap`), then writes a single
generic-over-Base `Stage2Pipeline::run` body. The two seed-rooted run
files disappear.

In addition: a SeedPipeline shorthand (`pipeline.run(...)` /
`pipeline.run_from_slice(...)`) is added — forwarding to
`self.clone().lift().run(...)`. This eliminates the empty-`.lift()`
ceremony at every seed-rooted call site without changing the typestate
boundary (`.lift()` remains the explicit Stage-1 → Stage-2
transition).

## Design

### Extended `Stage2Base`

```rust
pub trait Stage2Base: TreeishSource + Sized {
    type Wrap: Wrap;
    type UserN: Clone + 'static;            // existing — kept

    /// Borrowed-or-owned inputs to .run. For Identity-Wrap bases:
    /// `&'i Self::N`. For SeedWrap bases: `(<D as Domain<()>>::Graph<Seed>, H)`.
    type RunInputs<'i>;

    /// The lift composed at the head of the chain at run-time.
    /// IdentityLift for treeish-rooted; SeedLift for seed-rooted.
    type PreLift: Lift<
        Self::Domain, Self::N, Self::H, Self::R,
        N2 = <Self::Wrap as Wrap>::Of<Self::N>,
        MapH = Self::H,
        MapR = Self::R,
    >;

    /// Build the pre-chain lift from inputs (consuming the parts of
    /// inputs the lift captures), then yield it together with the
    /// executor's root reference to the continuation.
    ///
    /// Identity case: pre-lift is `IdentityLift`; root is the `&Self::N`
    /// extracted from inputs.
    /// SeedWrap case: pre-lift is `SeedLift::from_*_grow(...)` consuming
    /// inputs.0 and inputs.1; root is `&SeedNode::entry_root::<Self::N>()`,
    /// constructed locally.
    fn provide_run_essentials<T>(
        &self,
        inputs: Self::RunInputs<'_>,
        cont: impl FnOnce(Self::PreLift,
                          &<Self::Wrap as Wrap>::Of<Self::N>) -> T,
    ) -> T;
}
```

The `TreeishSource` supertrait already names `Self::Domain`, `Self::N`,
`Self::H`, `Self::R` — `Stage2Base` reuses them. `with_treeish` (also
inherited) is the single source of truth for "yield (treeish<N>,
fold<N,H,R>)".

### Single run body

`stage2/run/mod.rs` becomes the entire user-facing run surface:

```rust
impl<Base, L> Stage2Pipeline<Base, L>
where Base: Stage2Base,
      L: Lift<Base::Domain, <Base::Wrap as Wrap>::Of<Base::N>, Base::H, Base::R>,
      L::MapH: Clone + 'static,
      L::MapR: Clone + 'static,
{
    pub fn run<E>(&self, exec: &E, inputs: Base::RunInputs<'_>) -> L::MapR
    where E: Executor<L::N2, L::MapR, Base::Domain,
                      <Base::Domain as Domain<L::N2>>::Graph<L::N2>>,
          <Base::Domain as Domain<L::N2>>::Graph<L::N2>: TreeOps<L::N2>,
    {
        self.base.with_treeish(|t0, f0| {
            self.base.provide_run_essentials(inputs, |pre, root| {
                pre.apply(t0, f0, |t1, f1| {
                    self.pre_lift.apply(t1, f1, |t2, f2| {
                        exec.run(&f2, &t2, root)
                    })
                })
            })
        })
    }
}
```

This is one body for all four `(Domain, Base)` cells.

### `run_from_slice` discriminator

`run_from_slice` is sugar for the SeedWrap case only. It needs the
`Seed` type, which `Stage2Base` doesn't expose (the seed type is on
the SeedPipeline base, not the wrap). Add a small companion trait:

```rust
pub trait Stage2BaseSlice: Stage2Base {
    type Seed: Clone + 'static;
    fn slice_run_inputs(seeds: &[Self::Seed], heap: Self::H)
        -> Self::RunInputs<'static>;
}

impl<Base, L> Stage2Pipeline<Base, L>
where Base: Stage2BaseSlice,
      L: Lift<Base::Domain, <Base::Wrap as Wrap>::Of<Base::N>, Base::H, Base::R>,
      ...
{
    pub fn run_from_slice<E>(&self, exec: &E, seeds: &[Base::Seed], heap: Base::H) -> L::MapR
    where /* E bound */
    {
        self.run(exec, Base::slice_run_inputs(seeds, heap))
    }
}
```

Only `SeedPipeline<D, …>` implements `Stage2BaseSlice` — once per
domain.

### `SeedPipeline::run` direct shorthand

Per-domain inherent on `SeedPipeline<D, …>`:

```rust
impl<N, Seed, H, R> SeedPipeline<Shared, N, Seed, H, R> where /* ... */ {
    pub fn run<E>(&self, exec: &E,
                  root_seeds: <Shared as Domain<()>>::Graph<Seed>,
                  entry_heap: H) -> R
    where /* E bound, mirrored from the Stage2 method */
    {
        self.clone().lift().run(exec, (root_seeds, entry_heap))
    }
    pub fn run_from_slice<E>(&self, exec: &E, seeds: &[Seed], entry_heap: H) -> R
    where /* same */
    { self.clone().lift().run_from_slice(exec, seeds, entry_heap) }
}
```

Mirror impl for Local. `.lift()` is preserved as the explicit
Stage-1 → Stage-2 transition; the shorthand just elides the empty
`.lift()` step that previously appeared in every call site that didn't
want any Stage-2 sugars.

## Filesystem layout (after)

```
hylic-pipeline/src/
  stage2/
    base.rs                 # Stage2Base trait (extended) + Stage2BaseSlice
    run/
      mod.rs                # SINGLE Stage2Pipeline::run + run_from_slice
      gat_helpers.rs        # unchanged (still pinned per-domain)
      # seed_shared.rs / seed_local.rs DELETED
  seed/
    stage2_base_shared.rs   # Stage2Base + Stage2BaseSlice impls (Shared)
    stage2_base_local.rs    # Stage2Base + Stage2BaseSlice impls (Local)
    run.rs                  # SeedPipeline::run / run_from_slice (per-domain)
  treeish/
    stage2_base.rs          # Stage2Base impl (single, generic over D)
```

The `Stage2Base` impls move out of `stage2/base.rs` (where they were
small) into the seed/ and treeish/ subtrees they belong to. `base.rs`
keeps only the trait declarations.

## Open questions resolved

- **`Self::UserN` vs `Self::N`?** Both Stage-1 bases satisfy
  `Self::UserN == Self::N`. The trait keeps `UserN` for sugar-side
  documentation symmetry; the run path uses `Self::N` (from
  `TreeishSource`).
- **`RunInputs<'i>` GAT lifetime?** Required for the Identity case
  (`&'i Self::N`). For SeedWrap the lifetime is unused.
- **GAT pinning helpers stay?** Yes — `gat_helpers.rs` is unchanged.
  The per-domain duplication that `gat_helpers.rs` exists to bridge is
  the irreducible amount under current rustc; it now lives in the
  `Stage2Base` impl bodies (one per domain) instead of in
  `seed_shared.rs`/`seed_local.rs` run bodies.
- **`.lift()` retained?** Yes. The shorthand on SeedPipeline forwards
  through `.clone().lift()`; the Stage-1→Stage-2 typestate boundary is
  preserved. Whether to retire `.lift()` entirely is a separate
  question — out of scope here.

## Test/example migration

Every `pipeline.lift().run(...)` / `.run_from_slice(...)` site that
adds no Stage-2 sugars between `.lift()` and `.run` becomes
`pipeline.run(...)`. Sites that DO chain Stage-2 sugars
(`.lift().wrap_init(w).explain().run(...)`) keep `.lift()` as the
typestate transition.

Dedicated demonstrations of `.lift()` (e.g. `pipeline/seed.md` showing
the Stage-1 → Stage-2 transition explicitly) are preserved.

## Out of scope

- Retiring `.lift()` entirely (would change the typestate; needs a
  separate decision).
- Macro-based Shared/Local collapse (declined per existing accepted
  debt).
- Restructuring `Executor::run` to accept native forests (would
  eliminate `SeedNode<N>` from chain-tip types; massive cross-cut).

## Status

- [ ] Phase 1: Extend `Stage2Base` trait
- [ ] Phase 2: Implement on `TreeishPipeline` (one impl, generic over D)
- [ ] Phase 3: Implement on `SeedPipeline` (per domain, two impls)
- [ ] Phase 4: Write unified `Stage2Pipeline::run` + `Stage2BaseSlice`
- [ ] Phase 5: Add `SeedPipeline::run` direct shorthand
- [ ] Phase 6: Delete `stage2/run/seed_shared.rs`, `seed_local.rs`
- [ ] Phase 7: Update tests/examples/mb_resolver to direct `.run`
- [ ] Phase 8: Update docs (overview, transformability, glossary)
- [ ] Phase 9: Final cruft scan
