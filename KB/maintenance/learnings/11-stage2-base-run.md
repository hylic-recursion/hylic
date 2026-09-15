# 11 — Stage 2 base run unification (latest)

**Problem.** After Phase 4 unified the Stage-2 sugar surface via `Wrap`, the
run path was still split across two near-identical files in `stage2/run/`
(pre-unification: `seed_shared.rs`, `seed_local.rs`) differing only in
`Arc`/`Rc` and `Send + Sync`. Doing the same `Wrap`-style unification on
`.run()` collapses the two files into one generic body. The latest
`stage2-base-run-unification` cycle did exactly that.

## Minified Rust problem statement

The extended `Stage2Base` trait, verbatim from
`hylic-pipeline/src/stage2/base.rs:36` (ANCHOR `stage2_base_trait`):

```rust
pub trait Stage2Base: TreeishSource + Sized {
    type Wrap: Wrap;
    type UserN: Clone + 'static;
    type RunInputs<'i, CurN: Clone + 'static>;
    type PreLift;

    fn provide_run_essentials<CurN: Clone + 'static, T>(
        &self,
        inputs: Self::RunInputs<'_, CurN>,
        cont: impl FnOnce(Self::PreLift,
                          &<Self::Wrap as Wrap>::Of<CurN>) -> T,
    ) -> T;
}
```

The unified run body, from `hylic-pipeline/src/stage2/run/mod.rs:98`:

```rust
self.base.with_treeish(|t0, f0| {
    self.base.provide_run_essentials::<CurN, _>(inputs, |pre, root| {
        pre.apply(t0, f0, |t1, f1| {
            self.pre_lift.apply(t1, f1, |t2, f2| {
                exec.run(&f2, &t2, root)
            })
        })
    })
})
```

One body, every `(Domain, Base)` cell.

## CPS shape

Three `apply` calls nested. Each `Lift::apply` consumes a `(treeish, fold)`
pair at one type and yields the transformed pair to its continuation:

- `with_treeish` — yields the base's `(t0, f0)` at `(N, H, R)`. For
  `TreeishPipeline` this is `(self.treeish.clone(), self.fold.clone())`. For
  `SeedPipeline` it is `D::fuse_grow_with_seeds(self.grow, self.seeds)`
  fused with `self.fold` (`hylic-pipeline/src/seed/source.rs:34`).
- `provide_run_essentials` — yields the base-supplied `PreLift` and a `&root`
  reference at the post-chain type `<Wrap>::Of<CurN>`.
- `pre.apply(t0, f0, …)` — runs the pre-lift on the base pair. For
  `TreeishPipeline` (`PreLift = IdentityLift`) this is a passthrough; the
  pair's N stays at `N`. For `SeedPipeline` (`PreLift = SeedLift<…>`) this
  rewrites the pair: `t1` is at `SeedNode<N>`, `f1` is at `(SeedNode<N>, H,
  R)`.
- `self.pre_lift.apply(t1, f1, …)` — runs the user-stacked chain `L`. Yields
  `(t2, f2)` at `(<Wrap>::Of<CurN>, L::MapH, L::MapR)`.
- `exec.run(&f2, &t2, root)` — the executor consumes the post-chain pair and
  the post-chain root reference.

## `RunInputs<'i, CurN>` — the GAT for `.run()` arguments

Different bases accept different run-input shapes. `TreeishPipeline`
(`hylic-pipeline/src/treeish/stage2_base.rs:21`) sets

```rust
type RunInputs<'i, CurN: Clone + 'static> = &'i CurN;
```

— a borrowed post-chain root. `SeedPipeline` sets

```rust
// hylic-pipeline/src/seed/stage2_base_shared.rs:35
type RunInputs<'i, CurN: Clone + 'static> =
    (<Shared as Domain<()>>::Graph<Seed>, H);
```

— an owned `(seeds, entry_heap)` pair. The `'i` lifetime is required by the
trait for parametric symmetry; for `SeedWrap` bases it goes unused at the
value level (the inputs are owned). The `CurN` parameter is also unused at
the value level on `SeedWrap` — `EntryRoot` is constructible at any inner
type, so the seed-rooted base doesn't need a runtime CurN. It's threaded
through so the GAT projections in the trait header line up.

## `provide_run_essentials` — base-supplied prefix

The base packs two things: the `PreLift` value and the `&root` reference at
the post-chain type. From
`hylic-pipeline/src/seed/stage2_base_shared.rs:39` (Shared SeedPipeline):

```rust
fn provide_run_essentials<CurN: Clone + 'static, T>(
    &self,
    inputs: Self::RunInputs<'_, CurN>,
    cont: impl FnOnce(Self::PreLift, &<Self::Wrap as Wrap>::Of<CurN>) -> T,
) -> T {
    let (root_seeds, entry_heap) = inputs;
    let grow_arc: Arc<dyn Fn(&Seed) -> N + Send + Sync> =
        shared_grow_as_arc::<Seed, N>(self.grow.clone());
    let pre = SeedLift::from_arc_grow(
        grow_arc,
        root_seeds,
        move || entry_heap.clone(),
    );
    let entry_root = sn_int::entry_root::<CurN>();
    cont(pre, &entry_root)
}
```

The `entry_root` is constructed locally in the frame, kept alive on the
stack, and the borrow is valid for the whole `cont` callback.
`TreeishPipeline`'s impl is the trivial case
(`hylic-pipeline/src/treeish/stage2_base.rs:24`): `cont(IdentityLift, inputs)`
— `inputs` is already the `&CurN` the executor needs.

## Why `PreLift` is unbounded at the trait level

If `Stage2Base` declared `type PreLift: Lift<…, N2 = <Wrap>::Of<N>, MapH = H,
MapR = R>`, that bound would propagate: every site that names `Stage2Base`
would need to discharge it, and would also need the underlying
`Domain<<Wrap>::Of<N>>` obligation. Most places don't need `PreLift` at all
(e.g. the sugar surface only touches `RunInputs` and the wrap GAT).

The fix: leave `PreLift` unbounded on the trait, and add the bound at the
*use site* — `Stage2Pipeline::run_with_inputs` carries it as a per-method
where-clause (`hylic-pipeline/src/stage2/run/mod.rs:77`):

```rust
<Base as Stage2Base>::PreLift: Lift<
    <Base as TreeishSource>::Domain,
    <Base as TreeishSource>::N,
    <Base as TreeishSource>::H,
    <Base as TreeishSource>::R,
    N2 = <<Base as Stage2Base>::Wrap as Wrap>::Of<<Base as TreeishSource>::N>,
    MapH = <Base as TreeishSource>::H,
    MapR = <Base as TreeishSource>::R>,
```

That keeps the trait-level surface free of obligation propagation.

## Why `CurN` is method-level, not impl-level

Module note in `hylic-pipeline/src/stage2/run/mod.rs:42`:

> `CurN` is method-level rather than impl-level because Rust's E0207 rules
> reject impl-level type params that are constrained only through a deep GAT
> projection like `L::N2 = <<Base::Wrap as Wrap>::Of<CurN>>` — the projection
> isn't recognised as constraining the parameter directly enough.
> Method-level lifts the constraint into a per-call where-clause, which Rust
> accepts.

Pre-unification the constraint was `L::N2 = SeedNode<CurN>` — a direct type
expression, not a GAT projection — and Rust accepted it at impl scope. The
unified body's bound is `L::N2 = <<Base::Wrap as Wrap>::Of<CurN>>`, which
is GAT-shaped and trips E0207 if placed at impl scope. Lifting it to
method-level sidesteps the rule.

## The `gat_helpers.rs` shrink

Pre-unification `gat_helpers.rs` had ~12 helpers (grow + graph + fold,
bidirectional, both domains). Post-unification only 2 remain
(`hylic-pipeline/src/stage2/run/gat_helpers.rs`):

```rust
pub(crate) fn shared_grow_as_arc<Seed, NOut>(
    g: <Shared as Domain<NOut>>::Grow<Seed, NOut>,
) -> Arc<dyn Fn(&Seed) -> NOut + Send + Sync>
{ g }

pub(crate) fn local_grow_as_rc<Seed, NOut>(
    g: <Local as Domain<NOut>>::Grow<Seed, NOut>,
) -> Rc<dyn Fn(&Seed) -> NOut>
{ g }
```

Both are zero-cost identities at runtime; they pin `Self = Shared` (resp.
`Self = Local`) so the GAT normalises in scope. The graph/fold helpers were
retired because the unified run body goes through `TreeishSource::with_treeish`,
which already speaks the GAT shape the executor needs — no per-call re-fusion
of `D::fuse_grow_with_seeds`.

## `Stage2BaseSlice` — the slice-input companion

`Stage2BaseSlice: Stage2Base` adds `slice_run_inputs<CurN>` for bases whose
inputs can be packed from a `&[Seed]` plus an entry heap. Implemented only
for `SeedPipeline` (per domain). Powers
`Stage2Pipeline::run_from_slice`. Trait at
`hylic-pipeline/src/stage2/base.rs:99`:

```rust
pub trait Stage2BaseSlice: Stage2Base {
    type Seed: Clone + 'static;
    fn slice_run_inputs<CurN: Clone + 'static>(
        seeds: &[Self::Seed],
        heap: <Self as TreeishSource>::H,
    ) -> Self::RunInputs<'static, CurN>;
}
```

## `SeedPipeline::run` shorthand

The Stage-1 `SeedPipeline::run` method (`hylic-pipeline/src/seed/run.rs:31`
and `:68`) is *not* a separate code path — it's a one-line forwarder:

```rust
pub fn run<E>(&self, exec: &E, root_seeds: …, entry_heap: H) -> R {
    self.clone().lift().run::<E, N>(exec, root_seeds, entry_heap)
}
```

The empty `.lift()` ceremony is elided at the common call site (no Stage-2
sugars added). When sugars are added, the user must write `.lift()`
explicitly; see doc 9 for the auto-lift asymmetry rationale.

## See also

- [08-seed-node.md](./08-seed-lift-seed-node.md) — SeedNode + EntryRoot
- [09-stage1-stage2-typestate.md](./09-stage1-stage2-typestate.md) — typestate
- [10-wrap-dispatch.md](./10-wrap-dispatch.md) — sugar dispatch
- [12-trait-twin.md](./12-trait-twin.md) — Shared/Local trait-twin
- [13-gat-helpers.md](./13-gat-helpers.md) — gat-pinning helpers
- [19-debts.md](./19-accepted-debts.md) — accepted debt list
- `hylic-docs/book/src/pipeline/lifted.md`
- `hylic-docs/book/src/design/pipeline_transformability.md`
