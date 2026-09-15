# Status — Seed Pipeline Unification

## Phase progress

- [x] Phase 0: Preparation
- [x] Phase 1: Rename `LiftedNode<N>` → `SeedNode<N>`
- [x] Phase 2: `Wrap` trait + `Stage2Base`
- [x] Phase 3: Collapse to `Stage2Pipeline<Base, L>`
- [x] Phase 4: Unify sugars via `Wrap` dispatch — landed via
  `WrapShared`/`WrapLocal` subtrait architecture (POCs in `pocs/`)
- [x] Phase 5: `SeedLift` refactor + `EntryHeapFn` removal
- [x] Phase 6: `ConstructFold` removal + ParLazy migration
- [x] Phase 7: `SeedExplainerResult` → `From` conversion
- [x] Phase 8: Tests + composition matrix
- [x] Phase 9: Documentation update
- [x] Phase 10: Final cleanup + verification
- [x] Phase 11: Workspace alias retirement (`LiftedPipeline`,
  `LiftedSeedPipeline`, `LiftedNode`, `lifted_node_internal`,
  `LiftedSugars*` re-exports — all deleted)
- [x] Phase 12: Final verification

## Current state (closed 2026-04-25)

The unification ships fully. All twelve phases landed.

Phase 4's prior block — Rust's solver wouldn't bridge two
syntactically-distinct GAT projections inside a default trait body
— was diagnosed via standalone POCs (`pocs/poc-3-projection-probes/`
isolated probe E as the failing case; A/G show single-projection
positions reduce). The architectural fix:

1. Promote `Wrap` from a type-only marker to a dispatcher: a
   type-level supertrait (`Of<UN>` GAT + `project`/`wrap`/`map`)
   plus per-domain `WrapShared` / `WrapLocal` subtraits carrying
   `build_*` lift-construction methods.
2. The sugar trait (`Stage2SugarsShared` / `Stage2SugarsLocal`) has
   one canonical body per sugar that forwards through
   `<<Self::Base as Stage2Base>::Wrap as WrapShared/Local>::build_*::<…>(args)`.
   The two-hop projection appears symmetrically in both the sugar
   method's return type and the build method's return type — no
   bridging is required, single chain reduces.
3. Closure adapters (`SeedNode`-peeling) live exclusively on
   `SeedWrap`'s impls of `WrapShared`/`WrapLocal`. The four old
   per-Base sugar files are deleted.

Everything else is done as previously summarised:

- `LiftedNode` → `SeedNode`, `Entry` → `EntryRoot` across the
  workspace; aliases retired.
- `Stage2Pipeline<Base, L>` is the unified Stage-2 type. The
  `LiftedPipeline` / `LiftedSeedPipeline` aliases are gone.
- `SeedLift` is domain-parametric over `ShapeCapable`. The
  `EntryHeapFn<D, H>` enum and its `unreachable!` arms are gone;
  `entry_heap_fn` is `<D as ShapeCapable<N>>::EntryHeap<H>`,
  `entry_seeds` is `<D as Domain<()>>::Graph<Seed>`. The Local
  Send+Sync crack on `Seed` closes.
- `ConstructFold` removed; ParLazy and ParEager use safe
  `Domain::make_fold` (auto-Send+Sync proves through closure
  capture).
- `SeedExplainerResult::from_lifted` is now an `impl From`.

## Test counts (post-refactor, end of cycle)

- hylic: 122 lib
- hylic-pipeline: 79 lib (+6 composition_matrix tests retained)
- hylic-docs: 47 integration
- hylic-parallel-lifts: 18 lib + 4 integration
- hylic-benchmark: 8 + 2 + 19 integration
- mb_resolver: 50 lib

Total `cargo test --workspace --no-fail-fast`: 351 passed, 0 failed.

`cargo build --workspace`: clean (one pre-existing unrelated
mbdev warning).

`cargo clippy --workspace --all-targets`: clean on all Phase 4 / 11
files. The Stage-2 sugar files carry an explicit
`#![allow(clippy::type_complexity)]` — the projection-heavy types
are load-bearing type-level proofs per the project's principles
(see `hylic/KB/.plans/seed-pipeline-transforms/PRINCIPLES.md`).
Pre-existing type_complexity warnings in `hylic` lift-constructor
files remain (out of cycle scope).

## Notes

- Plan's recommended execution order was 1, 2, 3, 5, 6, 7, 4, 8, 9, 10.
  Actual execution: 1, 2, 3, 5, 6, 7, 8, 9, 10, 4, 11, 12. Phase 4
  was deferred initially after two attempts hit GAT-projection bound
  issues, then reopened with the validated `Wrap`-as-dispatcher
  architecture and shipped.
- Each phase landed as its own commit with green tests at every
  boundary.
- See [DESIGN.md](./DESIGN.md) for type-level architecture,
  [PLAN.md](./PLAN.md) for the phased execution, and
  [pocs/FINDINGS.md](./pocs/FINDINGS.md) for the Phase 4 typing
  exploration.
