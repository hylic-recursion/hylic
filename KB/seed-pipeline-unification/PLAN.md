# Phased execution

Each phase is a discrete commit. Tests run green at the end of each phase.

## Phase 0 — Preparation

- Branch from `master`.
- Snapshot test baselines: 122 (hylic) / 73 (hylic-pipeline) / 47 (hylic-docs) /
  18+4 (hylic-parallel-lifts) / 8+2+19 (hylic-benchmark) / 50 (mb_resolver).

## Phase 1 — Rename `LiftedNode<N>` → `SeedNode<N>`

**Bounded mechanical churn.** No behavioral change. Verify build green.

Actions:

- File rename: `hylic/src/ops/lift/lifted_node.rs` → `seed_node.rs`.
- Symbol renames:
  - `LiftedNode` → `SeedNode`
  - `LiftedNodeInner` → `SeedNodeInner`
  - `LiftedNodeInner::Entry` → `SeedNodeInner::EntryRoot`
  - `LiftedNode::entry()` → `SeedNode::entry_root()`
  - `LiftedNode::is_entry()` → `SeedNode::is_entry_root()`
  - `lifted_node` module → `seed_node`
  - `lifted_node_internal` → `seed_node_internal`
  - `ln_int` short alias → `sn_int`
  - `LiftedNodeInner::Node` → `SeedNodeInner::Node` (variant name unchanged)
- Add deprecation shim in `hylic/src/ops/lift/mod.rs`:
  ```rust
  #[deprecated(note = "renamed to SeedNode")]
  pub type LiftedNode<N> = SeedNode<N>;
  ```
- Update re-exports in `hylic/src/ops/mod.rs`, `hylic/src/lib.rs`,
  `hylic-pipeline/src/lib.rs`.

Files affected (~30 source + ~15 doc):
- All under `hylic/src/`, `hylic-pipeline/src/`, `hylic-docs/book/src/`,
  `hylic-parallel-lifts/src/`, `mb_resolver/src/`.

Verification: `cargo build --workspace`, `cargo test --workspace`.

## Phase 2 — `Wrap` trait + `Stage2Base`

Add new abstractions; do not yet wire them into existing pipelines.

Actions:

- Create `hylic/src/ops/wrap.rs`. Define `Wrap` trait + `Identity` +
  `SeedWrap`.
- Re-export in `hylic/src/ops/mod.rs` and `hylic/src/lib.rs`.
- Create `hylic-pipeline/src/stage2/base.rs`. Define `Stage2Base` trait.
  Implement for `TreeishPipeline` and `SeedPipeline`.
- Add `hylic-pipeline/src/stage2/mod.rs` with re-exports.
- Wire `pub mod stage2` into `hylic-pipeline/src/lib.rs`.

No existing code changes. New traits compile but unused yet.

## Phase 3 — Collapse Stage-2 to `Stage2Pipeline`

Introduce the unified type and migrate run/source impls.

Actions:

- Create `hylic-pipeline/src/stage2/pipeline.rs`:
  ```rust
  pub struct Stage2Pipeline<Base, L = IdentityLift> {
      pub(crate) base:     Base,
      pub(crate) pre_lift: L,
  }
  ```
- Add deprecated type aliases:
  ```rust
  #[deprecated(note = "use Stage2Pipeline")]
  pub type LiftedPipeline<Base, L = IdentityLift>     = Stage2Pipeline<Base, L>;
  #[deprecated(note = "use Stage2Pipeline")]
  pub type LiftedSeedPipeline<Base, L = IdentityLift> = Stage2Pipeline<Base, L>;
  ```
- Move:
  - `hylic-pipeline/src/lifted/primitives.rs` → `stage2/primitives.rs` (`then_lift`, `before_lift`).
  - `hylic-pipeline/src/lifted/source_impl.rs` → `stage2/source_impl.rs` (TreeishSource impl).
  - `hylic-pipeline/src/lifted_seed/primitives.rs` → folds into `stage2/primitives.rs`.
  - `hylic-pipeline/src/lifted_seed/run.rs` → `stage2/run_seed_shared.rs`.
  - `hylic-pipeline/src/lifted_seed/run_local.rs` → `stage2/run_seed_local.rs`.
  - Add `stage2/run_treeish.rs` for `run_from_node`.
- Update `seed/source_impl.rs::lift()` to return `Stage2Pipeline<Self, IdentityLift>`.
- Update `treeish/source_impl.rs::lift()` to return `Stage2Pipeline<Self, IdentityLift>`.
- Delete:
  - `hylic-pipeline/src/lifted/` directory (entire).
  - `hylic-pipeline/src/lifted_seed/mod.rs` (replaced by stage2 module structure).

`gat_helpers.rs` migrates with `run_seed_*.rs` if still needed; will be
re-evaluated in Phase 10.

## Phase 4 — Unify sugars via `Wrap` dispatch

Replace `LiftedSugarsShared`/`Local` and the inherent SeedPipeline sugar
catalogue with a single trait per Send-class.

Actions:

- Create `hylic-pipeline/src/sugars/stage2_shared.rs`:
  - Define `Stage2SugarsShared<UN, H, R>` trait.
  - One blanket impl on `Stage2Pipeline<Base, L>` where `Base: Stage2Base<...>`.
  - Sugar bodies use `Base::Wrap::project`/`wrap`/`map` for dispatch.
- Create `hylic-pipeline/src/sugars/stage2_local.rs` (Local mirror).
- Delete:
  - `hylic-pipeline/src/sugars/lifted_shared.rs`.
  - `hylic-pipeline/src/sugars/lifted_local.rs`.
  - `hylic-pipeline/src/lifted_seed/sugars_shared.rs`.
  - `hylic-pipeline/src/lifted_seed/sugars_local.rs`.
- Update `hylic-pipeline/src/sugars/mod.rs` re-exports.

Test composition matrix added in this phase.

## Phase 5 — `SeedLift` refactor + `EntryHeapFn` removal

Replace the hand-rolled domain discriminator with a per-domain GAT.

Actions:

- Add `type EntryHeap<H>: Clone + 'static`, `make_entry_heap`,
  `invoke_entry_heap` to `ShapeCapable<N>` in
  `hylic/src/ops/lift/capability.rs`.
- Implement on `Shared` in `hylic/src/domain/shared/shape_capable.rs`:
  ```rust
  type EntryHeap<H> = Arc<dyn Fn() -> H + Send + Sync>;
  ```
- Implement on `Local` in `hylic/src/domain/local/shape_capable.rs`:
  ```rust
  type EntryHeap<H> = Rc<dyn Fn() -> H>;
  ```
- Refactor `hylic/src/ops/lift/seed_lift.rs`:
  - Field `entry_heap_fn: EntryHeapFn<D, H>` → `<D as ShapeCapable<N>>::EntryHeap<H>`.
  - Field `entry_seeds: Edgy<(), Seed>` → `<D as Domain<()>>::Graph<Seed>`.
  - Single `Lift` impl over `D: ShapeCapable<N>`. The two parallel impls
    (Shared + Local) collapse into one — the GAT handles per-domain
    storage.
  - Delete `EntryHeapFn` enum, all `unreachable!` arms, `_Phantom`.
  - Delete `from_arc_grow` / `from_rc_grow` constructors; one
    domain-generic `new` suffices (closures' Send+Sync at construction
    time follows the `(a-uniform)` rule).
- Update `Stage2Pipeline<SeedPipeline<...>, L>::run` (Shared and Local)
  to construct `SeedLift` via the unified API.

Critique #2 (EntryHeapFn) and #4 (Send+Sync crack on Local) close here.

## Phase 6 — `ConstructFold` removal + ParLazy migration

Move ParLazy's H/R: Send+Sync requirements to `ShareableLift` and migrate
to safe `Domain::make_fold`.

Actions:

- In `hylic-parallel-lifts/src/`:
  - Find ParLazy's `Lift` impl. Add `H: Send + Sync + 'static, R: Send + Sync + 'static`
    bounds via the `ShareableLift` trait (or direct where-clause).
  - Replace `unsafe { Shared::make_fold_unchecked(...) }` with
    `Shared::make_fold(...)`.
- In `hylic/src/domain/mod.rs`:
  - Delete `ConstructFold` trait.
  - Delete `unsafe fn make_fold_unchecked` for Shared, Local impls.

Critique #6 closes.

## Phase 7 — `SeedExplainerResult` → `From` conversion

Standardise the projection as a Rust idiomatic `From` impl.

Actions:

- In `hylic/src/prelude/explainer.rs`:
  - Replace `impl SeedExplainerResult { pub fn from_lifted(...) -> Self }`
    with `impl From<ExplainerResult<SeedNode<N>, H, R>> for SeedExplainerResult<N, H, R>`.
  - Body of `from_lifted` becomes the body of `From::from`.
  - Delete the standalone `from_lifted` fn.
- Update tests:
  - `tests/local_seed_pipeline.rs::local_explain_projects_via_seed_explainer_result`:
    `SeedExplainerResult::from_lifted(raw)` → `raw.into()` or `SeedExplainerResult::from(raw)`.
  - Other tests using `from_lifted`: same.

## Phase 8 — Tests + composition matrix

Add the full-composition tests we promised; migrate every annotation.

Actions:

- New test file `hylic-pipeline/src/tests/composition_matrix.rs`:
  - `.lift().wrap_init(...).explain()` — types and runs.
  - `.lift().explain().wrap_finalize(...)` — types and runs.
  - `.lift().explain().map_r_bi(fwd, bwd)` — types and runs.
  - `.lift().explain().wrap_init(...)` — types (lambda over `&N`).
  - `.lift().explain().explain()` — nested.
  - `.lift().explain().zipmap(...).map_r_bi(...)` — long compositions.
- Migrate annotations across all test files:
  - `LiftedNode<...>` → `SeedNode<...>` (for chain-tip types of leaky chains).
  - `ExplainerResult<LiftedNode<u64>, u64, u64>` →
    `ExplainerResult<SeedNode<u64>, u64, u64>`.
- Update `mb_resolver/src/resolve/pipeline/mod.rs::run_top` if its API
  signatures change. (Likely no surface change; chain-tip types are now
  over `SeedNode<N>` if explain is in chain.)

Verify: full `cargo test --workspace` green.

## Phase 9 — Documentation update

Substantive content rewrite where the old text described the
two-stage-2-types story.

Actions:

- `hylic-docs/book/src/glossary.md`: add `SeedNode<N>`, `Stage2Pipeline`,
  `Wrap`, `Stage2Base`, `EntryHeap`. Remove `LiftedNode` (or note the
  rename).
- `hylic-docs/book/src/pipeline/seed.md`: update to reflect unified
  Stage-2 surface.
- `hylic-docs/book/src/pipeline/sugars.md`: update — sugars are uniform
  trait-based now.
- `hylic-docs/book/src/pipeline/lifted.md`: rewrite or merge with seed.md.
- `hylic-docs/book/src/pipeline/overview.md`: update architecture.
- `hylic-docs/book/src/cookbook/explainer.md`: update — chain-tip type
  for seed-rooted is `ExplainerResult<SeedNode<N>, H, R>`. User uses
  accessors. `SeedExplainerResult` available via `.into()`.
- `hylic-docs/book/src/design/pipeline_transformability.md`: rewrite.
  The two-stage-2 section becomes "one Stage-2 type with `Wrap`-driven
  dispatch." Document the design choice (sum-type vs sentinel) honestly.
- `hylic-docs/book/src/concepts/lifts.md`: update — the Lift trait
  unchanged. SeedLift is just a Lift like any other.
- `hylic/CHANGELOG.md`: breaking change entry for the rename and
  collapse.
- `hylic/README.md`: trim mentions of LiftedNode.

## Phase 10 — Final cleanup + verification

- Audit `hylic-pipeline/src/lifted_seed/gat_helpers.rs`: if any helper
  is still referenced, keep; otherwise delete. Likely deletable since
  `Wrap`-driven dispatch sidesteps the GAT-pinning issues.
- Audit `lifted_node_internal` / `seed_node_internal` module: if Stage-2
  sugars no longer reach into it (they go through `Wrap::project/wrap`
  now), delete.
- Run `cargo clippy --workspace -- -D warnings` clean.
- Run `cargo test --workspace` — all suites green.
- Update `KB/.plans/seed-pipeline-unification/STATUS.md` to reflect
  completion.
- Add a retrospective note in `hylic/KB/.plans/STATUS.md`.

## Per-phase test counts (expected)

End of each phase, all suites green. Test counts may grow due to the
Phase 8 composition matrix (≈+10 tests) and shrink by 2-3 from
deletions of obsolete tests (e.g. `from_lifted` standalone).

## Rollback points

- After Phase 1: easy rollback (rename only).
- After Phase 2: easy rollback (additive only).
- After Phase 3: requires reverting struct definitions (medium).
- After Phase 4 onward: rollback means reverting the whole branch.

## Known dependencies between phases

- Phase 1 must precede 2-10 (rename underlies all).
- Phase 2 must precede 3-4 (Stage2Base used in Stage2Pipeline and sugars).
- Phase 3 must precede 4 (Stage2Pipeline target of sugar trait).
- Phase 5 is independent of 4 (SeedLift internals).
- Phase 6 is independent of all others.
- Phase 7 is independent (just SeedExplainerResult API).
- Phase 8 depends on 1-7 (tests reflect final API).
- Phases 9-10 depend on 1-8.

## Recommended execution order

1, 2, 3, 5, 6, 7, 4, 8, 9, 10.

(Phase 5 before 4 because `SeedLift`'s simpler interface helps unify
sugars cleanly. Phase 6 anywhere; placed early to clear `unsafe`.
Phase 7 anywhere.)
