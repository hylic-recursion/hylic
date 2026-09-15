# 20 — Naming conventions: `_bi` suffix, `_node` vs `_n`, why `LiftedNode` became `SeedNode`

**Problem.** Name choices encode invariants. `_bi` suffix means
bijection (forward + backward closure pair). `_node` (Stage 1) vs
`_n` (Stage 2) tracks where in the pipeline a sugar fires. The
`LiftedNode → SeedNode` rename in seed-pipeline-unification
re-honoured the seed-rooted-ness.

## Minified Rust problem statement

The Stage-1/Stage-2 sugar split:

```text
Stage 1 reshape   | Stage 2 lift    | What it does
------------------+-----------------+---------------------------------
map_node_bi       | map_n_bi        | bijective N change (forward + back)
map_seed_bi       | (none)          | Stage 1 only — Seed type bijection
contramap_node    | (none)          | Stage 1 — covariant N retag
zipmap            | zipmap          | adds R-extra; Stage 1 has it via auto-promotion
```

The renames done in seed-pipeline-unification:

```text
LiftedNode<N>   → SeedNode<N>          (variant: Entry → EntryRoot)
LiftedPipeline  → Stage2Pipeline<TreeishPipeline<...>, L>
LiftedSeedPipe  → Stage2Pipeline<SeedPipeline<...>, L>
LiftedSugars*   → Stage2Sugars*
```

Source for the rename: `hylic/CHANGELOG.md:12`:

```text
- LiftedNode<N> renamed to SeedNode<N>, variant Entry
  renamed to EntryRoot. The Seed-rooted chain's lifted-node sum
  type is the new "first-class entry value" name.
```

## The `_bi` suffix

A `_bi` sugar takes BOTH a forward closure `&N → NewN` and a
backward closure `&NewN → N`. Reason: the variance axis on N in
`Lift` is invariant — N is used both in fold init (`&N → H`,
covariant in N) and in graph visit (`&N → children: Vec<N>`,
contravariant in N). Changing N requires both directions.

Verbatim from `hylic-pipeline/src/sugars/seed_shared.rs:24`:

```rust
fn map_node_bi<N2, Co, Contra>(self, co: Co, contra: Contra)
    -> SeedPipeline<Shared, N2, Seed, H, R>
where N2: Clone + 'static,
      Co:     Fn(&N) -> N2 + Send + Sync + 'static,
      Contra: Fn(&N2) -> N + Send + Sync + 'static;
```

Two closures, both mandatory. The `_bi` suffix says "I take a
bijection".

One-sided ops keep their original (non-`_bi`) names:
- `Edgy::contramap(N' → N)` — contravariant retag of nodes
- `contramap_or_emit` — contravariant with escape hatch
- `Edgy::map(E → E')` — covariant on edges

Naming history at
`KB/archive/pre-housekeeping-2026-04-28/hylic-plans/finishing-up/
PLAN.md:73-94` — pre-rename, two-closure operations were called
`contramap_n_lift`, `map(fwd, bwd)`, `inline_lift`, etc.; the FP-
regularised pass replaced them with explicit `_bi` suffixes.

## Stage-1 vs Stage-2: `_node` vs `_n`

The same conceptual operation — "change the N axis with a
bijection" — exists at both stages. The library distinguishes them
by suffix, on the same struct's method, to make call-site
ambiguity impossible:

- **Stage 1** (`SeedPipeline<D, N, Seed, H, R>`,
  `TreeishPipeline<D, N, H, R>`): `map_node_bi` (in
  `hylic-pipeline/src/sugars/seed_shared.rs:24`,
  `treeish_shared.rs:17`). Operates on the raw treeish/fold/grow
  slots directly via Stage-1 reshape. Returns the same Stage-1
  pipeline shape with a new N.
- **Stage 2** (`Stage2Pipeline<Base, L>`): `map_n_bi`
  (`hylic-pipeline/src/sugars/stage2_shared.rs:148`). Produces a
  `ShapeLift` and threads it through `then_lift`. Operates on the
  chain's input N type via the `Wrap::Of<UN>` projection.

Both methods accept the same `(co, contra)` closure pair. They
diverge at the body — Stage 1 reshapes the base slots; Stage 2
constructs a `ShapeLift<D, UN, H, R, UN2, H, R>` and composes it
into the chain.

Stage-1-only sugars (have no Stage-2 analogue):
- `map_seed_bi` — `Seed` axis is gone after `.lift()` (closed by
  `SeedLift`).
- `contramap_node` — Stage-1 covariant N retag; doesn't change
  traversal, only relabels nodes.
- `filter_seeds`, `wrap_grow` — operate on the grow / seeds slots
  that Stage-2 has wrapped behind `SeedLift`.

## The `LiftedNode → SeedNode` rename

Pre-unification, the synthetic-root row was called `LiftedNode<N>`
with three variants: `Entry`, `Node(N)`, `Seed(Seed)`. The third
variant was a vestige of an older seed-lift design.

Post-pivot (Option B, the seed-pipeline-unification cycle), only
two variants remain
(`hylic/src/ops/lift/seed_node.rs:50`):

```rust
#[doc(hidden)]
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum SeedNodeInner<N> {
    EntryRoot,
    Node(N),
}
```

The type is essentially "the SeedPipeline chain's input row type
after `SeedLift` closes the grow axis". Rename rationale: the
"Lifted" prefix was misleading because both lifted (Stage 2) and
not-yet-lifted (Stage 1) pipelines were valid pipeline values.
"SeedNode" precisely names the role.

`Entry → EntryRoot` rename: "Entry" alone was ambiguous with
`Edgy`'s edge endpoints. `EntryRoot` says "this is the synthetic
fan-out row that sits above the user's roots".

Aliases were kept for one cycle with `#[deprecated]` per
`hylic/CHANGELOG.md:14-16` ("Backward-compatible aliases
(`LiftedNode`, `Entry`) are kept for one cycle"); they have since
been retired.

## The `Stage2Pipeline` collapse

Pre-unification:
- `LiftedPipeline<...>` — Stage-2 over treeish-rooted base
- `LiftedSeedPipeline<...>` — Stage-2 over seed-rooted base

Post-unification — single struct at
`hylic-pipeline/src/stage2/pipeline.rs:22`:

```rust
pub struct Stage2Pipeline<Base, L = IdentityLift> {
    pub(crate) base:     Base,
    pub(crate) pre_lift: L,
}
```

`Base` carries the Stage-1 shape (`TreeishPipeline<D, ...>` or
`SeedPipeline<D, ...>`); `L` is the chain. Sugars dispatch on
`<Base as Stage2Base>::Wrap` — `Identity` for treeish-rooted,
`SeedWrap` for seed-rooted (covered in doc 10).

Sugar trait names follow:
- `LiftedSugarsShared` → `Stage2SugarsShared`
  (`hylic-pipeline/src/sugars/stage2_shared.rs:33`)
- `LiftedSugarsLocal` → `Stage2SugarsLocal`

## `_lift` suffix on lift constructors

`Shared::wrap_init_lift::<N, H, R, _>(w)`,
`Shared::n_lift::<N, H, R, N2, _, _>(...)`,
`Shared::phases_lift::<N, H, R, NewH, NewR, _, _, _>(...)`. The
`_lift` suffix marks "returns a `Lift` value, doesn't apply it" —
distinct from the sugar method names like
`Stage2SugarsShared::wrap_init` which apply the lift via
`then_lift`. Definitions live in
`hylic/src/domain/shared/shape_lifts/fold_sugars.rs:15`,
`primitives.rs:53,131`.

## The naming sweep

Naming choices were rediscovered late and applied via mechanical
rename. The `finishing-up/` plan documents the sweep
(`KB/archive/pre-housekeeping-2026-04-28/hylic-plans/finishing-up/
PLAN.md:154-189`) — the rename table covers ~15 user-facing
renames across two days, then the seed-pipeline-unification cycle
collapsed `LiftedPipeline` / `LiftedSeedPipeline` /
`LiftedSugars*` into the `Stage2*` family.

The principle (`PLAN.md:138`): **name by variance, suffix by
arity**. Bijections get an explicit `_bi` suffix. Directionality
gets the prefix (`map_` / `contramap_`). The axis goes in the name
(`_r`, `_n`, `_seed`, `_node`) when ambiguous.

## See also

- [09-stage1-stage2-typestate.md](./09-stage1-stage2-typestate.md)
  — the Stage-1/Stage-2 boundary that drives `_node` vs `_n`
- [10-wrap-dispatch.md](./10-wrap-dispatch.md) — `Wrap::Of<UN>` is
  what makes Stage-2 sugars unified across Bases
- [11-stage2-base-run.md](./11-stage2-base-run.md) — the unified
  run body over `Stage2Pipeline<Base, L>`
- [14-explainer.md](./14-explainer.md) — `SeedExplainerResult` is
  where the `SeedNode<N>` user-facing leak surfaces
- `hylic-docs/book/src/glossary.md`
- `hylic/CHANGELOG.md:12,38` — the rename entry
- `KB/archive/pre-housekeeping-2026-04-28/hylic-plans/finishing-up/
  PLAN.md:154-189` — the rename table
