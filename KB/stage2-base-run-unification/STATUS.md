# Status — Stage-2 base run unification

## Phase progress

- [x] Phase 1: Extend `Stage2Base` trait
- [x] Phase 2: Implement on `TreeishPipeline` (one impl, generic over D)
- [x] Phase 3: Implement on `SeedPipeline` (per domain, two impls)
- [x] Phase 4: Write unified `Stage2Pipeline::run` + `Stage2BaseSlice`
- [x] Phase 5: Add `SeedPipeline::run` direct shorthand
- [x] Phase 6: Delete `stage2/run/seed_shared.rs`, `seed_local.rs`
- [x] Phase 7: Update tests/examples/mb_resolver to direct `.run`
- [x] Phase 8: Update docs (overview, transformability, glossary)
- [x] Phase 9: Final cruft scan (in progress)

## What landed

### `Stage2Base` extended

`stage2/base.rs` now declares:

- `type Wrap` — unchanged (selects Identity vs SeedWrap).
- `type UserN` — unchanged.
- `type RunInputs<'i, CurN: Clone + 'static>` — what `.run` accepts.
- `type PreLift` — the head-of-chain lift assembled at run time
  (IdentityLift for treeish, SeedLift for seed).
- `fn provide_run_essentials<CurN, T>(self, inputs, cont)` — builds
  the pre-lift from inputs and yields the post-chain root reference
  to the continuation.

`PreLift` is **unbounded at the trait level** — bounds are added at
the `Stage2Pipeline::run_with_inputs` use-site. This avoids
propagating the `Domain<<Wrap>::Of<N>>` obligation through every
site naming `Stage2Base`.

`Stage2BaseSlice` is the optional companion exposing `Seed` and a
`slice_run_inputs` constructor — implemented only for
`SeedPipeline<D, …>` (one impl per domain).

### Single run body

`stage2/run/mod.rs` carries one `run_with_inputs` body, generic over
`Base: Stage2Base`. Public surface:

- For seed-rooted (`Base: Stage2BaseSlice`):
  `run(&self, exec, root_seeds, entry_heap)` and
  `run_from_slice(&self, exec, &[seed], entry_heap)` — both forward
  to `run_with_inputs`. Same call shape as the pre-unification
  per-domain inherent methods.
- For treeish-rooted: continues to come from the existing
  `PipelineExec::run_from_node(&exec, &root)` blanket on
  `TreeishSource`. The unified internal body is unused for that path
  (which doesn't need a pre-chain lift), but the same trait surface
  applies cleanly.

### `SeedPipeline` shorthand

Added `seed/run.rs` (per-domain): `SeedPipeline::run(&self, exec, seeds, heap)`
and `SeedPipeline::run_from_slice(&self, exec, &[seed], heap)`.
Forwards through `self.clone().lift().run(...)`. Empty `.lift()` is
elided at common call sites; `.lift()` is preserved for sugar-chained
runs.

### Filesystem layout (after)

```
hylic-pipeline/src/
├── stage2/
│   ├── base.rs                     # extended Stage2Base + Stage2BaseSlice
│   ├── run/
│   │   ├── mod.rs                  # ONE run_with_inputs body + public seed surface
│   │   └── gat_helpers.rs          # only *_grow_as_arc / *_rc kept;
│   │                               # graph/fold helpers retired
│   └── ...
├── seed/
│   ├── stage2_base_shared.rs       # Stage2Base + Stage2BaseSlice (Shared)
│   ├── stage2_base_local.rs        # Stage2Base + Stage2BaseSlice (Local)
│   ├── run.rs                      # SeedPipeline::run / run_from_slice
│   │                               # shorthand (per-domain)
│   └── ...
├── treeish/
│   ├── stage2_base.rs              # single generic-over-D Stage2Base impl
│   └── ...
```

`stage2/run/seed_shared.rs` and `stage2/run/seed_local.rs` deleted.
The graph/fold-axis gat_helpers (`shared_graph_as_edgy`,
`shared_fold_as_concrete`, etc.) retired because the unified run goes
through `TreeishSource::with_treeish` rather than re-fusing.

## Test results

```
hylic           : 122 / 122 passing
hylic-pipeline  :  79 /  79 passing
hylic-docs      :  48 /  48 passing
mb_resolver     :  50 /  50 passing
```

All test suites green. The dedicated `seed_lift_test.rs` (mb_resolver)
which demonstrates the two-approach `.lift().run` / `.lift().run_from_slice`
paths continues to compile against the unified Stage-2 surface
unchanged.

## Migration of empty `.lift()` sites

Updated to use the SeedPipeline shorthand:

- `mb_resolver/src/resolve/pipeline/mod.rs:148` (`run_top`)
- `mb_resolver/src/resolve/pipeline/mod.rs:194` (`format_top`)
- `mb_resolver/src/tests/outcome.rs:26` (`outcome().run(...)`)
- `mb_resolver/src/tests/resolution/mod.rs` (3 sites)
- `hylic-pipeline/src/tests/stage1_reshape.rs` (4 sites)
- `hylic-pipeline/src/tests/intuitive_reuse.rs` (3 sites in
  `reuse_pipeline_across_runs`)
- `hylic-pipeline/src/tests/complex_types.rs:83`
- `hylic-docs/src/cookbook/module_resolution.rs:98`
- `hylic-docs/src/docs_examples.rs:566, 605, 725`

Preserved as-is (dedicated demonstrations of `.lift()` /
`.lift().sugar.run`):

- `hylic-pipeline/src/tests/stage_transition.rs` — module docstring
  declares it as the .lift() transition test set.
- `hylic-pipeline/src/tests/intuitive_reuse.rs` — the
  `chain_user_lifts` / `lift_that_changes_both_n_and_r` cases use
  non-empty .lift() (then_lift / map_r_bi between lift and run).
- `mb_resolver/src/tests/resolution/seed_lift_test.rs` — TDD test
  set deliberately demonstrating the two seed-entry approaches.
