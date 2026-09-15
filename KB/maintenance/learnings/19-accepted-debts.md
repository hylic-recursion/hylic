# 19 — Accepted debts: what stays and why

**Problem.** A list of duplications and limitations that the library
*deliberately ships* rather than fix. Each fix would require either
upstream rustc work, macros (declined), or a structural redesign
exceeding the gain. This file captures the reasoning so future work
doesn't re-open the question without new information.

## Minified Rust problem statement

Summary list at
`hylic-docs/book/src/design/pipeline_transformability.md:520`:

```text
1. CPS apply signature        — Rust lacks type-level first-class tuple
                                 inference; Haskell/Scala can avoid it.
2. GAT normalisation helpers  — one set per domain; zero-cost at runtime,
                                 real cognitive cost.
3. Shared/Local duplication   — every sugar trait has two mirror files;
                                 macros could collapse; refused.
4. SeedNode<N> sealed but not  — elimination requires native forest
   eliminated from chain-tip     execution, a deferred Executor-trait
   types                         refactor.
5. No SeedPipeline over Owned  — closures consume on first use; Clone-
                                 able chain not expressible.
```

Source for the closure-bound-per-domain reasoning:
`KB/archive/pre-housekeeping-2026-04-28/hylic-plans/finishing-up/
post-split-review/ACCEPTED-DEBT.md:10-105`. The bullets below trace
each debt to source code and to the cost of an alternative.

## Debt 1 — GAT non-normalisation in generic-impl bodies

Rust's solver does not reduce `<D as Domain<N>>::Grow<Seed, N>` to
its concrete storage type (`Arc<dyn Fn…>` for Shared,
`Rc<dyn Fn…>` for Local) inside a body generic over `D`. The
equivalence holds at the equality level once `D` is pinned, but the
solver does not use it for goal resolution. A naïve attempt fails:

```rust
impl<D, N, Seed, H, R> SeedPipeline<D, N, Seed, H, R>
where D: ShapeCapable<N>, /* ... */
{
    pub fn run<E>(&self, /* ... */) -> R {
        let grow_arc: Arc<dyn Fn(&Seed) -> N + Send + Sync> = self.grow.clone();
        // ^ ERROR: cannot coerce <D as Domain<N>>::Grow<Seed, N>
    }
}
```

**Workaround.** Per-domain free functions in
`hylic-pipeline/src/stage2/run/gat_helpers.rs` that pin `Self =
Shared` (or `Self = Local`) and let the GAT reduce. Bodies are no-op
identity; the work is purely at the type-checker level. Covered in
detail by doc 13.

**Cost to fix.** Upstream rustc work to normalise GATs in
generic-impl bodies. Out of library scope.

## Debt 2 — Shared/Local trait-twin duplication

Every sugar file has a `_shared.rs` and `_local.rs` mirror
(`hylic-pipeline/src/sugars/seed_shared.rs`,
`seed_local.rs`, `treeish_shared.rs`, `treeish_local.rs`,
`stage2_shared.rs`, `stage2_local.rs`). Bodies are line-for-line
identical except for `Arc`/`Rc` and `Send + Sync` decoration. Sample
diff (Shared `seed_shared.rs:24` vs Local `seed_local.rs:22`):

```rust
// Shared
fn map_node_bi<N2, Co, Contra>(self, co: Co, contra: Contra)
    -> SeedPipeline<Shared, N2, Seed, H, R>
where N2: Clone + 'static,
      Co:     Fn(&N) -> N2 + Send + Sync + 'static,
      Contra: Fn(&N2) -> N + Send + Sync + 'static;

// Local
fn map_node_bi<N2, Co, Contra>(self, co: Co, contra: Contra)
    -> SeedPipeline<Local, N2, Seed, H, R>
where N2: Clone + 'static,
      Co:     Fn(&N) -> N2 + 'static,
      Contra: Fn(&N2) -> N + 'static;
```

**Cost to fix.** A declarative macro that emits both files from one
source. Net savings ~670 LoC at the cost of macro-expanded code,
degraded IDE jump-to-definition, autocomplete, and rustdoc, and
messier error messages. The codebase has zero `macro_rules!` —
introducing macros for this would be the first.

The library prefers the duplication. Quoting
`ACCEPTED-DEBT.md:99-105`:

> Items 7, 8, 9 are surface-pattern: the closure-storage variance
> between Shared / Local / Owned **is** the point of the three
> domains; codifying it three times is how Rust's type system
> forces the constraints to surface. Collapsing them via macros or
> trait layers would hide those constraints behind indirection.

A trait-level unification fails because user-closure bounds differ
per domain (`Send + Sync + 'static` vs just `'static`), and Rust
can't express "conditional bound depending on trait param" cleanly.

## Debt 3 — `SeedNode<N>` in chain-tip result types

When a Lift's output type mentions its input N (the Explainer is
the canonical case — `ExplainerResult<N, H, R>` carries `N` as a
type parameter), and the chain is seed-rooted, the chain-tip type
contains `SeedNode<N>`. Sealed at the value level — variants
behind `pub(crate)` accessors at
`hylic/src/ops/lift/seed_node.rs:34`:

```rust
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct SeedNode<N> {
    #[doc(hidden)]
    pub inner: SeedNodeInner<N>,
}

#[doc(hidden)]
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum SeedNodeInner<N> {
    EntryRoot,
    Node(N),
}
```

User code inspects via `is_entry_root`, `as_node`, `into_node`,
`map_node` — never via direct pattern-match.

**The leak that remains.** The user names the chain-tip type. After
`.explain()` on a seed-rooted chain, the tip is
`ExplainerResult<SeedNode<N>, H, R>` — `SeedNode<N>` appears in the
return type, the user cannot avoid mentioning it.

**Workaround.** A `From` impl into a projection type
`SeedExplainerResult<N, H, R>` (`hylic/src/prelude/explainer.rs:91,
106`) that splits the entry row out as fields and recursively
projects each subtree to `ExplainerResult<N, H, R>`:

```rust
impl<N, H, R> From<ExplainerResult<SeedNode<N>, H, R>> for SeedExplainerResult<N, H, R>
where N: Clone, H: Clone, R: Clone,
{ /* ... */ }
```

User writes `let res: SeedExplainerResult<N, H, R> = raw.into();`
and `SeedNode<N>` no longer appears in the value-level shape.

**Cost to fix structurally.** A redesign of `Executor::run` to
`Executor::run_forest(fold, treeish, &[N], H) -> R` — native forest
execution that bypasses the synthetic-root row. Touches every
`Executor` impl, the accumulation protocol, and the Stage-2 base
machinery. Deferred indefinitely; covered at
`hylic-docs/book/src/design/pipeline_transformability.md:529`:
"elimination requires native forest execution, a deferred
Executor-trait refactor".

## Debt 4 — CPS `apply` signature

`Lift::apply` is in continuation-passing form (doc 03):

```rust
fn apply<T>(
    &self,
    treeish: <D as Domain<N>>::Graph<N>,
    fold:    <D as Domain<N>>::Fold<H, R>,
    cont: impl FnOnce(
        <D as Domain<Self::N2>>::Graph<Self::N2>,
        <D as Domain<Self::N2>>::Fold<Self::MapH, Self::MapR>,
    ) -> T,
) -> T;
```

A non-CPS form returning the transformed pair directly would be
ergonomically nicer. Doesn't compile, because composition needs to
thread an unnamed associated-type pair through `ComposedLift<L1, L2>`
— Rust's inference accepts the destructure on a concrete `L1`, but
not on `L1: Lift<…>` inside a generic impl. Haskell handles it via
type-level tuple inference; Rust does not.

**Cost to fix.** Rust language feature (HKT-ish trait parameters or
type-level tuple inference). Tolerable cost in the current state.

## Debt 5 — No SeedPipeline over Owned

`SeedPipeline<D, N, Seed, H, R>` only ships for `D = Shared` and
`D = Local`. The `Owned` domain has only `OwnedPipeline<N, H, R>`
(`hylic-pipeline/src/owned/mod.rs:18`), a one-shot, seedless,
by-value pipeline that consumes self via
`PipelineExecOnce::run_from_node_once`.

The reason: closures stored as `Box<dyn Fn(&Seed) -> NOut>` consume
on first use — a Clone-able seed pipeline is not constructible
without `Clone` on the storage. `Arc`/`Rc` are Clone; `Box` is not.

**Cost to fix.** An `OwnedSeedPipeline` story with consume-on-run
semantics, a `OwnedSeedLift`, and an `Executor::run_once` variant.
Not requested; deferred until requested.

## Meta-principle

Quoting `ACCEPTED-DEBT.md:86-99`: duplication is a symptom; the
cause determines whether it's worth fixing. Three flavours:

1. **Logic duplication** — same algorithm twice. Always worth
   fixing.
2. **Surface-pattern duplication** — parallel code that looks
   repetitive but encodes genuinely different constraints per
   instance. Fixing removes apparent repetition at the cost of
   abstraction overhead.
3. **Accidental duplication** — two identical copies by oversight,
   easily merged. Catch in review.

The Shared/Local twins (Debt 2) and the Fold/Edgy/ShapeCapable
per-domain triplets are surface-pattern. Closure-bound-per-domain
*is* the load-bearing detail; collapsing it hides what the type
system is forcing the consumer to confront.

## See also

- [02-domain-system.md](./02-domain-system.md) — the Shared/Local/
  Owned axis that drives Debts 2 and 5
- [03-lift-and-cps.md](./03-lift-and-cps.md) — Debt 4
- [10-wrap-dispatch.md](./10-wrap-dispatch.md) — Wrap dispatch, the
  current (non-debt) shape that retired the prior seed-rooted
  Stage-2 inherent-method catalogue
- [11-stage2-base-run.md](./11-stage2-base-run.md) — the unified run
  body that exploits Debt 1's workaround
- [12-trait-twin.md](./12-trait-twin.md) — Debt 2 in detail
- [13-gat-helpers.md](./13-gat-helpers.md) — Debt 1's workaround
- [14-explainer.md](./14-explainer.md) — Debt 3 manifestation
  (`SeedExplainerResult`)
- `hylic-docs/book/src/design/pipeline_transformability.md:520` —
  Summary of accepted debts on the typing front
- `KB/archive/pre-housekeeping-2026-04-28/hylic-plans/finishing-up/
  post-split-review/ACCEPTED-DEBT.md`
