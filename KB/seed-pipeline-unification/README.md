# Seed Pipeline Unification

## Goal

Refactor `hylic` and `hylic-pipeline` so the pipeline crate has a single
Stage-2 type, a single sugar surface per Send-class, and the seed-rooted
chain's Entry distinction lives at the type level (sum variant), not as
a sentinel value or runtime check.

## Decision summary

`SeedLift` is a regular `Lift<D, N, H, R>` with `N2 = SeedNode<N>` and
composes **innermost** at `.run` time. The chain's input N is
`SeedNode<base_N>` for seed-rooted pipelines. Sugars dispatch user
closures `&N → &SeedNode<N>` via the `SeedNode::as_node()` accessor.
Chain-tip MapR types may mention `SeedNode<N>` honestly when leaky lifts
(currently: explainer-family) embed N in their output structure; the
user uses the type's accessors. There is no `n_φ` sentinel, no
`PartialEq` bound, no runtime equality dispatch, no auto-projection at
`.run`, no special path for any lift.

The two Stage-2 types (`LiftedPipeline`, `LiftedSeedPipeline`) collapse
into a single struct `Stage2Pipeline<Base, L>` distinguished only by
which Base it wraps and which `.run` is callable. Sugar bodies are
written once and dispatch via a `Wrap` trait whose `Identity` /
`SeedWrap` impls capture whether the chain's input N is wrapped.

## Why this design (anchored)

The structural cut between "synthetic root" and "real graph node" must
live somewhere. The trade is type-level vs runtime:

- **Sum-type at chain N (this design)**: `SeedNode<N>` variants
  `EntryRoot | Node(N)`. Zero runtime cost, zero user discipline,
  type-system-enforced. Cost: chain-tip types for leaky lifts mention
  `SeedNode<N>` and the user uses accessors.
- Sentinel value (vetoed): one runtime equality check per visit, user
  responsible for picking a non-colliding sentinel. Embarrasing for a
  functional library; reputation cost.

The chosen design preserves full transformability, has no
typestate-restricted compositions, and aligns with categorical
discipline.

## Scope

### Closed by this work (phd_visit critiques)

- #1 Two Stage-2 types collapse via `Stage2Pipeline` + `Wrap` trait.
- #2 `EntryHeapFn<D, H>` enum replaced by `ShapeCapable::EntryHeap<H>`
  GAT.
- #3 LiftedNode "leak" — reframed: renamed `SeedNode<N>`, accepted as
  visible in chain-tip types for leaky lifts, properly documented.
- #4 Local Seed `Send + Sync` crack — closed by per-domain
  `entry_seeds` Edgy.
- #5 Inherent sugar catalogue not extendable — closed by
  trait-based unified sugars.
- #6 `ConstructFold` (unsafe) overlaps `ShareableLift` — collapsed
  into ShareableLift bounds; `ConstructFold` deleted.

### Out of scope

- Forest executors (vetoed).
- Pipeline-level forest aggregation (vetoed).
- Lift trait recast around `EntryWrap<N>` views (over-engineered).
- Iso machinery / unproject / fabricator (over-engineered).

## Files

- [DESIGN.md](./DESIGN.md) — type-level architecture, signatures, surface
- [PLAN.md](./PLAN.md) — phased execution
- [STATUS.md](./STATUS.md) — progress tracking
- [DELETIONS.md](./DELETIONS.md) — what gets removed and why
- [HONEST-CONCERNS.md](./HONEST-CONCERNS.md) — known tensions, accepted

## Estimate

5–8 days of focused work. Net code volume reduction of ~700–800 LOC.
