# Technical learnings — index

Synthesis of the closed plans into an onboarding-grade reference.
Each chapter answers one question with concrete Rust from the real
source. Verbose at core points (GAT projections, `Send + Sync`
decorations on `dyn Fn` rows, CPS continuation signatures) — that's
the point. The sometimes-painful Rust syntax IS the load-bearing
detail; English glosses around it would lose it.

For user-facing API reference, look at `hylic-docs/` (mdbook). The
chapters here cross-link to it where appropriate, but speak in design
terms — the *why* behind each typing choice.

## Reading order

If you're new to the codebase, read in numbered order:

1. [Decomposition: Fold, Treeish, Executor](./01-decomposition.md) —
   the three orthogonal axes; the recursion shape.
2. [The Domain system](./02-domain-system.md) —
   Shared / Local / Owned and the closure-storage trade-off.
3. [The Lift trait + CPS apply](./03-lift-and-cps.md) —
   why `apply<T>(treeish, fold, cont) -> T` instead of
   `apply(treeish, fold) -> (treeish', fold')`.
4. [ShapeLift and domain-side construction](./04-shape-lift.md) —
   the universal store-three-xforms lift; per-domain `wrap_init_lift`,
   `n_lift`, `phases_lift`.
5. [Funnel executor architecture](./05-funnel-executor.md) —
   CPS work-stealing, FoldChain, defunctionalised Cont.
6. [Funnel policies and monomorphisation](./06-funnel-policies.md) —
   `Policy<Q, A, W>` axes, named presets, `EveryK<K>` const generic.
7. [CPS walk and FoldChain rake](./07-cps-walk-foldchain.md) —
   ticket system, sweeping CAS gate, trampolined cascade.
8. [SeedLift and SeedNode](./08-seed-lift-seed-node.md) —
   the synthetic root; why SeedLift is composed first (innermost).
9. [Stage 1 / Stage 2 typestate](./09-stage1-stage2-typestate.md) —
   reshape vs lift-chain composition; `.lift()` as the boundary.
10. [Wrap dispatch](./10-wrap-dispatch.md) —
    `Wrap::Of<UN>`, `WrapShared::build_*` per-domain bodies, the
    GAT-projection-bridging trick that made unification possible.
11. [Stage2 base run unification](./11-stage2-base-run.md) —
    the latest cycle: `RunInputs<'i, CurN>`, `PreLift`,
    `provide_run_essentials` CPS.
12. [The trait-twin Shared/Local pattern](./12-trait-twin.md) —
    why every sugar file has a `_shared.rs` and `_local.rs` mirror;
    when you can collapse and when you can't.
13. [GAT normalisation pinning](./13-gat-helpers.md) —
    `<D as Domain<N>>::Grow<Seed, N>` doesn't reduce in generic-impl
    bodies; the per-domain helpers and where they live.
14. [Explainer as a Lift](./14-explainer.md) —
    `ExplainerResult`, the histomorphism connection, and the
    `SeedExplainerResult::from` projection for closed seed runs.
15. [Parallel lifts: ParLazy and ParEager](./15-parallel-lifts.md) —
    data-tree decoupling, SyncRef, AssertSend, height-based fork
    cutoff.
16. [Pool executor](./16-pool-executor.md) —
    fork-join `WorkPool`, scoped `join`, `Completion`/`Collector` for
    ParEager.
17. [Bare lift application + zero-cost](./17-bare-lift.md) —
    `LiftBare::run_on(&exec, treeish, fold, &root)`; the panic-grow
    synthesis; FoldOps/TreeOps without the closure-fold layer.
18. [Crate split and ExecutorSpec](./18-crate-split.md) —
    `ExecutorSpec` / `Executor` separation; Spec / Session / Exec
    triple; `repr(transparent)` Exec.
19. [Accepted debts](./19-accepted-debts.md) —
    GAT non-normalisation in generic-impl bodies, Shared/Local
    duplication, `SeedNode<N>` leak in chain-tip types — what stays
    and why.
20. [Naming conventions](./20-naming.md) —
    `_bi` suffix for bijections, `_node` vs `_n`, why `LiftedNode`
    became `SeedNode`.

## By topic

### The recursion shape
- 01 Decomposition · 02 Domain system

### Lifts and the type algebra
- 03 Lift + CPS · 04 ShapeLift · 08 SeedLift · 14 Explainer ·
  17 Bare lift

### The Funnel executor
- 05 Funnel · 06 Policies · 07 CPS walk + FoldChain · 16 Pool

### Pipelines (typestate + sugars)
- 09 Stage1/Stage2 typestate · 10 Wrap dispatch · 11 Run unification ·
  12 Trait-twin · 15 Parallel lifts (sugar consumers)

### Long-tail / cross-cut
- 13 GAT helpers · 18 Crate split · 19 Accepted debts · 20 Naming

## Code-quoting convention

When a chapter quotes Rust source, the quote is **verbatim** from the
checked-in code, complete with verbose `<<Self::Base as Stage2Base>::Wrap as Wrap>::Of<UN>`
projections, full `Send + Sync + 'static` decorations, every GAT
crossing visible. We do NOT simplify "for clarity" — the verbose
projection IS the load-bearing detail. Where the quote is paraphrased
or trimmed (rare), it is marked `// (paraphrased)`.

Each chapter starts with a *problem statement minified in Rust*: the
type signature or trait declaration that captures the question being
answered, with no English. The English follows.
