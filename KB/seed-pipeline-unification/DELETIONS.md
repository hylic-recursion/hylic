# Deletions

## Types

- `LiftedNode<N>` (renamed `SeedNode<N>`; deprecated alias for one cycle)
- `LiftedNodeInner<N>` (renamed `SeedNodeInner<N>`)
- `EntryHeapFn<D, H>` enum (replaced by `ShapeCapable::EntryHeap<H>` GAT)
- `LiftedPipeline<Base, L>` as a struct (becomes deprecated alias for `Stage2Pipeline`)
- `LiftedSeedPipeline<Base, L>` as a struct (becomes deprecated alias)

## Traits

- `ConstructFold<N>` (and its `unsafe fn make_fold_unchecked`) — replaced
  by tighter `ShareableLift` bounds for ParLazy.
- `LiftedSugarsShared<N, H, R>` (replaced by `Stage2SugarsShared<UN, H, R>`)
- `LiftedSugarsLocal<N, H, R>` (replaced by `Stage2SugarsLocal<UN, H, R>`)

## Files

- `hylic/src/ops/lift/lifted_node.rs` (renamed `seed_node.rs`)
- `hylic-pipeline/src/lifted/mod.rs` (replaced by `stage2/`)
- `hylic-pipeline/src/lifted/primitives.rs` (merged into `stage2/primitives.rs`)
- `hylic-pipeline/src/lifted/source_impl.rs` (merged into `stage2/source_impl.rs`)
- `hylic-pipeline/src/lifted_seed/mod.rs` (replaced)
- `hylic-pipeline/src/lifted_seed/primitives.rs` (merged into `stage2/primitives.rs`)
- `hylic-pipeline/src/lifted_seed/run.rs` (merged into `stage2/run_seed_shared.rs`)
- `hylic-pipeline/src/lifted_seed/run_local.rs` (merged into `stage2/run_seed_local.rs`)
- `hylic-pipeline/src/lifted_seed/sugars_shared.rs` (~244 LOC; sugars unified)
- `hylic-pipeline/src/lifted_seed/sugars_local.rs` (~200 LOC; sugars unified)
- `hylic-pipeline/src/lifted_seed/gat_helpers.rs` (Wrap-driven dispatch obsoletes it)
- `hylic-pipeline/src/sugars/lifted_shared.rs` (~168 LOC; replaced by `stage2_shared.rs`)
- `hylic-pipeline/src/sugars/lifted_local.rs` (~153 LOC; replaced)

## Functions

- `SeedExplainerResult::from_lifted(...)` standalone fn → replaced by
  `impl From<ExplainerResult<SeedNode<N>, H, R>> for SeedExplainerResult<N, H, R>`.
- `unwrap_lifted_below_root` (private helper inside `from_lifted`'s body)
  → moved into the `From::from` body or kept as private helper.
- `SeedLift::from_arc_grow`, `SeedLift::from_rc_grow` (per-domain
  constructors) → replaced by single domain-generic `SeedLift::new`.
- `SeedLift::new`, `SeedLift::new_local` (per-domain constructors) →
  unified into one `new` taking `<D as ShapeCapable<N>>::EntryHeap<H>`.

## Modules

- `hylic-pipeline/src/lifted/` — entire directory (replaced by `stage2/`).
- `hylic-pipeline/src/lifted_seed/` — entire directory (replaced by `stage2/`).
- `hylic/src/ops/lift/lifted_node_internal` (or renamed
  `seed_node_internal`) — likely deletable; sugars now go through
  `Wrap::project`/`wrap`/`map`. Final call in Phase 10.

## Bound relaxations (effectively a deletion of bound)

- `Seed: Send + Sync` on Local seed pipelines — gone (per-domain
  `entry_seeds` Edgy).

## Dead code that follows from the above

- The `unreachable!` arms in `SeedLift::apply` (cross-domain
  EntryHeapFn variants) — gone with the enum.
- The `_Phantom` variant on `EntryHeapFn` — gone with the enum.
- `Infallible` use in EntryHeapFn — gone.

## Deprecated (not deleted, kept for one cycle)

- `pub type LiftedNode<N> = SeedNode<N>;` — `#[deprecated]`.
- `pub type LiftedPipeline<Base, L> = Stage2Pipeline<Base, L>;` — `#[deprecated]`.
- `pub type LiftedSeedPipeline<Base, L> = Stage2Pipeline<Base, L>;` — `#[deprecated]`.

## Net delta (estimate)

- Files deleted: ~12 source files.
- LOC deleted: ~700-800.
- LOC added: ~250 (Wrap, Stage2Base, Stage2Pipeline, unified sugar bodies).
- Net: ~−500 LOC.
