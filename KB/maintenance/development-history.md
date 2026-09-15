# Development history

A timeline of the major shipping events. Reads from oldest at top.
Each entry: date, plan that drove it, summary of what changed.
Closed plans live under `KB/.plans/<name>/` (recent) or
`KB/archive/pre-housekeeping-2026-04-28/` (snapshot).

## Pre-history (Feb 2026)

`mb_resolver` started as a Rust replacement for the bash-based
ManageBash module resolver. The bash interop layer (`src/bash/`),
ManageBash domain types (`src/mb/`), and resolution scaffolding
(`src/resolve/`) predate the hylic crate. PTY+FIFO session, EXIT-trap
harvest, `InstrumentationSpec`-driven codegen, and the `bashcap` tool
all from this era.

## hylic genesis (29 Mar 2026)

The hylic crate started as an independent module *inside* the
mb_resolver tree (later split into a workspace member). Initial commit:

> `Initial hylic crate: composable tree computation framework`

Three independent axes were the design pivot from day one: Fold (what
to compute), Treeish (what tree), Executor (how to traverse). Closed
plans `KB/.plans/exec-refactor/`, `lift-domain-generic/`,
`lift-domain-refactor-apr02/` — they prove the orthogonality and
shipped the `Domain<N>` GAT.

## CPS work-stealing executor (Apr 2026)

Plans `hylo-executor-zipper/`, `hylo-funnel/`, `pool-executor/`,
`hylo-perf-improvements/`, `continued-perf-apr02/`. Shipped:

- `Funnel` executor — a CPS work-stealing parallel runner over
  scoped thread pools. Three monomorphised policy axes: queue
  topology (`PerWorker`, `Shared`), accumulation strategy
  (`OnArrival`, `OnFinalize`), wake policy (`EveryPush`,
  `OncePerBatch`, `EveryK<K>`).
- `FoldChain<H, R>` — packed accumulator with `AtomicU64`
  ticket system, CAS-gated streaming sweep, no per-slot locking on
  the uncontended path.
- Defunctionalised `Cont` enum (Root | Direct | Slot) + trampolined
  `fire_cont` cascade.
- Pool / Spec / Session split: `WorkPool` is pipes; `Spec` is
  data describing strategy; `Session` is Spec + bound resource.
- Lock-free `StealQueue` (segmented monotonic buffer) +
  `crossbeam_deque` Injector.

`hylic-docs/funnel/` documents the runtime; `hylic-docs/executor-design/`
documents the type-level pattern.

## Lift algebra (Apr 2026, mid)

Plans `seed-lift/`, `seed-pipeline-transforms/`,
`lift-pipeline-typestate/`. Shipped:

- `Lift<D, N, H, R>` — bifunctor over `(N, H, R)` with GATs `MapH`,
  `MapR` and CPS `apply<T>(treeish, fold, cont) -> T`.
- `IdentityLift`, `ComposedLift`, `ShapeLift<D, N, H, R, N2, H2, R2>`
  — three lift atoms covering identity, composition, store-three-xforms.
- `SeedLift<D, N, Seed, H>` — closes the seed axis at run-time;
  introduces the `SeedNode<N>` row with `EntryRoot` synthetic root.
- `LiftBare` — bare-lift application against `(treeish, fold)`
  without any pipeline. Synthesises a panic-grow for `apply` calls
  that don't read it.
- Stage-1 / Stage-2 typestate: `SeedPipeline` / `TreeishPipeline`
  (Stage 1, reshape sugars); `Stage2Pipeline<Base, L>` (Stage 2,
  lift-chain composition).
- Per-domain sugar traits (`SeedSugarsShared`, `SeedSugarsLocal`,
  `TreeishSugarsShared`, `TreeishSugarsLocal`) — `_shared` /
  `_local` mirror pattern for the Arc/Rc + Send+Sync split.

`hylic-docs/concepts/lifts.md`, `pipeline/`, `cookbook/explainer.md`
are the user-facing reference.

## Crate split (Apr 2026, late)

Plan `hylic-crate-split/`. Hylic split into three workspace members:

- `hylic` — core: `Fold`, `Treeish`, `Domain`, `Executor`, `Fused`,
  `Funnel`, lift atoms, prelude.
- `hylic-pipeline` — typestate pipelines and sugar traits.
- `hylic-benchmark` — Rayon, Sequential, HyloSheque executors;
  benchmarks; cross-tag comparison.
- `hylic-parallel-lifts` — `WorkPool`, `ParEager`, `ParLazy`,
  `Completion`/`Collector` — fork-join + parallel lifts.

`ExecutorSpec` / `Executor` trait pair lands in this cycle. The
distinction: Spec is `Copy` data describing strategy; Session owns
Spec + resource. `Exec<D, S>` is the user-facing wrapper, `repr(transparent)`
over S.

## Pipeline surface finish (mid-late Apr 2026)

Plan `pipeline-surface-finish/`. Federated `shape_lifts/` module
structure (one file per algebraic axis: `wrap`, `r_transform`,
`n_change`, `graph_filter`, `memoize`, `rebuild`, `explainer`). Local
mirrors of every Stage-1 sugar. `LiftBare` with `apply_bare` /
`run_on`. `LiftedSugarsShared` blanket trait (initial form, later
unified — see seed-pipeline-unification below).

## Funnel-GAT axes consolidation (Apr 2026)

Plan `funnel-gat-axes/`. Replaced six named `FunnelPolicy` variants
with the generic `Policy<Q, A, W>` (queue, accumulation, wake), with
named presets as type aliases. `Exec<D, S>` `repr(transparent)`
wrapper resolves the GAT-on-trait inference problem (D becomes a
struct parameter, not a trait parameter). `ExecutorSpec` builder API
for typestate-style policy configuration.

## Finishing-up (23 Apr 2026)

Plan `finishing-up/`. Naming sweep (`_bi` suffix for bijections;
`map_node_bi`, `map_seed_bi`, `map_n_bi`, `map_r_bi` etc.). Blanket
`LiftedSugarsShared` retried with explicit type parameters
(replacing `Self::*` projections that GAT-normalised wrong).
File-naming consistency (`_shared.rs` / `_local.rs` everywhere).
ACCEPTED-DEBT.md captures three Shared/Local duplication families as
intentional, not fixable without macros / Rust HKT.

## Project entry refactor — Option B (24 Apr 2026)

Plan `project-entry-refactor/`. The big architectural pivot. Original
design: `SeedLift` composed *outside* the user's chain; downstream
patches (`project_entry_*` on Lift, sentinel-N in ExplainerHeap,
`BaseH`/`project_base_heap` on SeedSource) accumulated to handle the
seed-context coordination problem.

Pivot: `SeedLift` composed *first* (innermost) in the chain at
`.run` time. `LiftedSeedPipeline<Base, L>` with single bound
`L: Lift<D, LiftedNode<N>, H, R>`. The chain operates on
`LiftedNode<N>` from `.lift()` onward. `LiftedNode` becomes a sealed
public type with accessors (`is_entry_root`, `as_node`, `map_node`)
and a `lifted_node_internal` doc-hidden module for library use.

`SeedExplainerResult<N, H, R>` projection type with `From` impl —
N-typed view of closed results; the row is hidden once the chain has
fired.

## phd_visit architectural audit (25 Apr 2026)

Plan `phd_visit/`. A 13-file walkthrough by a PhD-level reviewer
(category-theory expert, Rust newcomer) auditing the abstraction DAG.
13 severity-ranked critiques:

- **#1**: two parallel Stage-2 types (`LiftedPipeline`,
  `LiftedSeedPipeline`) — design choice, unifiable.
- **#2**: `EntryHeapFn<D, H>` enum is hand-rolled domain
  discriminator with `Infallible` phantom variants — replace with GAT.
- **#3**: `LiftedNode<N>` leaks into chain-tip result types
  (`ExplainerResult<LiftedNode<N>, H, R>`) — structural, not
  cosmetic; deferred (would require Executor-trait redesign).
- … plus ten minor critiques on naming, FoldOps laws, Edgy
  statefulness, Owned-domain omissions.

The audit drove the next two unification cycles.

## Seed-pipeline unification (26-27 Apr 2026)

Plan `seed-pipeline-unification/`. Closed critiques #1 and #2.
Twelve-phase shipment:

- Phase 1: `LiftedNode<N>` → `SeedNode<N>` rename; `Entry` → `EntryRoot`.
- Phase 2: `Wrap` trait + `Stage2Base` (the type-level bridge
  carrying which `Wrap` each base uses).
- Phase 3: `LiftedPipeline` + `LiftedSeedPipeline` collapse into
  `Stage2Pipeline<Base, L>`.
- Phase 4: Sugar unification via `WrapShared` / `WrapLocal`
  subtraits with `build_*` lift-construction methods. Dispatch
  through `<<Base::Wrap as WrapShared>::build_x>(...)`. One body
  per sugar per domain; both Bases reached.
- Phase 5: `SeedLift` refactor + `EntryHeapFn` removal
  (`<D as ShapeCapable<N>>::EntryHeap<H>` GAT replaces the enum).
- Phases 6-7: `ConstructFold` removal (proves Send+Sync at
  construction; ParLazy migrated). `SeedExplainerResult::from`
  becomes a real `From` impl.
- Phases 8-12: tests, docs, Phase-11 alias retirement
  (`LiftedPipeline`, `LiftedSeedPipeline`, `LiftedSugars*`,
  `LiftedNode`, `lifted_node_internal` all deleted).

## Stage2 base run unification (28 Apr 2026)

Plan `stage2-base-run-unification/`. Same operation on the run path.

Before: two near-identical run files
(`stage2/run/seed_shared.rs`, `seed_local.rs`) differing only in
Arc/Rc + Send+Sync. The unification extends `Stage2Base` with:
`RunInputs<'i, CurN>`, `PreLift`, `provide_run_essentials`. One
`Stage2Pipeline::run_with_inputs` body in `stage2/run/mod.rs`
covers every cell. The per-domain residue (~15 lines per domain)
lives in `seed/stage2_base_{shared,local}.rs` and exists only because
`<D as Domain<N>>::Grow<Seed, N>` doesn't normalise inside generic-impl
context (the GAT-pinning helpers).

`SeedPipeline::run` shorthand added — forwards through
`self.clone().lift().run(...)`. Empty `.lift()` ceremony elided at the
common call sites; `.lift()` retained as the explicit Stage-1 → Stage-2
transition for sugar-chained runs.

## Now (28 Apr 2026, evening)

The library:

- 122 hylic core tests passing
- 79 hylic-pipeline tests passing
- 48 hylic-docs tests passing
- 50 mb_resolver tests passing
- Total: 351 tests across the workspace, all green.

Documentation:

- `hylic-docs/` is the canonical user reference (mdbook).
- `KB/.plans/maintenance/learnings/` (this directory) is the
  internal-knowledge synthesis.
- `KB/mb_resolver/` is the bash-side onboarding map.

Open items (post-ship review still pending under `phd_visit/`):

- Critique #3 — `SeedNode<N>` leak in chain-tip types — deferred.
  Would need an `Executor::run_forest(fold, treeish, &[N], H) -> R`
  redesign and a corresponding cross-cut in every executor impl.
  Until then, `SeedExplainerResult::from` provides the user-facing
  projection.
- Owned-domain pipelines beyond `OwnedPipeline` (one-shot only) — no
  `SeedPipeline` over `Owned`. Unclear if there's user demand.
