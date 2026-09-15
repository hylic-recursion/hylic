# 08 — SeedLift, SeedNode, and the synthetic root

An `Executor::run` takes a single `&root`, but a `SeedPipeline`
admits a *forest* of entry seeds. The library invents a synthetic
single root — `SeedNode::EntryRoot` — and uses `SeedLift` to splice
it into the chain at run time.

## Minified problem

```rust
// hylic/src/ops/lift/seed_node.rs:35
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

// hylic/src/ops/lift/seed_lift.rs:54
pub struct SeedLift<D, N, Seed, H>
where D: ShapeCapable<N> + Domain<()>,
      N: 'static, Seed: 'static, H: 'static,
{
    pub(crate) grow:          <D as Domain<N>>::Grow<Seed, N>,
    pub(crate) entry_seeds:   <D as Domain<()>>::Graph<Seed>,
    pub(crate) entry_heap_fn: <D as ShapeCapable<N>>::EntryHeap<H>,
    _m: PhantomData<fn() -> (D, N, Seed, H)>,
}
```

`SeedLift` carries three Entry-dispatch ingredients:

- `grow: <D as Domain<N>>::Grow<Seed, N>` — the pipeline's
  `Seed → N` resolver, stored per-domain (Arc on Shared, Rc on Local).
- `entry_seeds: <D as Domain<()>>::Graph<Seed>` — the seed
  callback-iterator over `()`, in the pipeline's domain.
- `entry_heap_fn: <D as ShapeCapable<N>>::EntryHeap<H>` — produces
  the root heap at Entry; per-domain GAT.

## SeedNode is sealed

The `SeedNode` field `inner: SeedNodeInner<N>` is `pub` only because
the doc-hidden `seed_node_internal` module needs to re-export it for
`hylic-pipeline`'s dispatch. User code uses the accessors:

```rust
// hylic/src/ops/lift/seed_node.rs:106
pub fn is_entry_root(&self) -> bool { matches!(self.inner, SeedNodeInner::EntryRoot) }

// :113
pub fn as_node(&self) -> Option<&N> {
    match &self.inner {
        SeedNodeInner::Node(n)   => Some(n),
        SeedNodeInner::EntryRoot => None,
    }
}

// :134
pub fn map_node<M, F>(&self, f: F) -> SeedNode<M>
where F: FnOnce(&N) -> M
{
    match &self.inner {
        SeedNodeInner::Node(n)   => SeedNode::node(f(n)),
        SeedNodeInner::EntryRoot => SeedNode::entry_root(),
    }
}
```

The variant constructors `entry_root()` and `node(n)` (seed_node.rs:82,
:90) are `#[doc(hidden)]`. User code never builds a `SeedNode<N>`
directly — the type's role is to *carry* the EntryRoot/Node split so
downstream lifts see one row type and dispatch via accessors.

## SeedLift::apply — the splicing

```rust
// hylic/src/ops/lift/seed_lift.rs:174  (Shared)
fn apply<T>(
    &self,
    treeish: <Shared as Domain<N>>::Graph<N>,
    fold:    <Shared as Domain<N>>::Fold<H, R>,
    cont: impl FnOnce(
        <Shared as Domain<SeedNode<N>>>::Graph<SeedNode<N>>,
        <Shared as Domain<SeedNode<N>>>::Fold<H, R>,
    ) -> T,
) -> T {
    // ── lifted treeish ─────────────────────────────────
    let sl_grow     = self.grow.clone();
    let entry_seeds = self.entry_seeds.clone();
    let base        = treeish;
    let lifted_treeish: Treeish<SeedNode<N>> = graph::treeish_visit(
        move |n: &SeedNode<N>, cb: &mut dyn FnMut(&SeedNode<N>)| match &n.inner {
            SeedNodeInner::Node(node) => {
                base.visit(node, &mut |c: &N| cb(&SeedNode::node(c.clone())));
            }
            SeedNodeInner::EntryRoot => entry_seeds.visit(&(),
                &mut |s: &Seed| cb(&SeedNode::node(sl_grow(s)))),
        },
    );

    // ── lifted fold ────────────────────────────────────
    let heap_fn = self.entry_heap_fn.clone();
    let f1 = fold.clone(); let f2 = fold.clone(); let f3 = fold;
    let lifted_fold: Fold<SeedNode<N>, H, R> = sfold::fold(
        move |n: &SeedNode<N>| match &n.inner {
            SeedNodeInner::Node(node) => f1.init(node),
            SeedNodeInner::EntryRoot  => heap_fn(),
        },
        move |heap: &mut H, result: &R| f2.accumulate(heap, result),
        move |heap: &H| f3.finalize(heap),
    );

    cont(lifted_treeish, lifted_fold)
}
```

The lifted treeish dispatches on the row:
- `Node(n)` — delegates to the base treeish, wrapping each child
  back into `SeedNode::node`.
- `EntryRoot` — fans out to `SeedNode::node(grow(seed))` for each
  entry seed.

The lifted fold's `init` mirrors the same dispatch (`heap_fn()` at
EntryRoot; base `f.init(node)` at Node). `accumulate` and `finalize`
are unchanged — they do not see the row type.

## Why composed FIRST (innermost), not LAST

The decision is recorded at
`KB/.plans/seed-pipeline-unification/README.md:13`:

> `SeedLift` is a regular `Lift<D, N, H, R>` with `N2 = SeedNode<N>`
> and composes **innermost** at `.run` time. The chain's input N is
> `SeedNode<base_N>` for seed-rooted pipelines.

Two options were on the table during the unification:

- **Option A — SeedLift outside the user chain.** User chain runs on
  `N`, then SeedLift is composed at the end to fan out from
  `SeedNode<N>`. This forces every later lift to map the result type
  back from `SeedNode<N2>` to `N2`, requiring an N-back-mapping
  facility. Breaks N-changing lifts (no general way to undo
  `SeedNode<·>` from arbitrary structures).
- **Option B — SeedLift inside (innermost), shipped.** User chain
  starts at `SeedNode<N>` from `.lift()` onward. N-changing lifts
  produce `SeedNode<N2>` naturally; the row is sealed, accessor-only.
  Cost: when a lift's output type *mentions* `N` in its result row
  (e.g. `ExplainerResult<SeedNode<N>, H, R>`), `SeedNode<N>` leaks
  into the chain-tip type. The seal is value-level, not eliminated
  at the type level.

Option B is the categorically clean choice: it is the natural
algebra-transform composition. The leak is documented in
`hylic-docs/book/src/pipeline/seednode.md`.

## Domain-parametric construction

`SeedLift::apply` is written once per domain (Shared at
`seed_lift.rs:166`, Local at `seed_lift.rs:218`). This duplication is
forced by GAT bound asymmetry:

- The `grow` closure on `Shared` requires `Send + Sync`.
- On `Local`, it requires neither.
- `Domain::make_fold`'s closure inputs are not (a-uniform) over this,
  so each domain provides its own fold constructor (`shared::fold::fold`,
  `local::fold`).

The shape of the body is identical; only the storage types
(`Arc<dyn Fn ...>` vs `Rc<dyn Fn ...>`) and the fold-constructor
module differ.

## Constructors

Public constructors (user-explicit composition, e.g.
`then_lift(SeedLift::new(...))`):

```rust
// seed_lift.rs:88  Shared
pub fn new<F, HFn>(
    grow:          F,
    entry_seeds:   <Shared as Domain<()>>::Graph<Seed>,
    entry_heap_fn: HFn,
) -> Self
where F:   Fn(&Seed) -> N + Send + Sync + 'static,
      HFn: Fn()        -> H + Send + Sync + 'static,

// seed_lift.rs:130  Local
pub fn new_local<F, HFn>(
    grow:          F,
    entry_seeds:   <Local as Domain<()>>::Graph<Seed>,
    entry_heap_fn: HFn,
) -> Self
where F:   Fn(&Seed) -> N + 'static,
      HFn: Fn()        -> H + 'static,
```

Internal constructors used by `Stage2Pipeline::run` to avoid
re-wrapping a closure that is already `Arc/Rc`-typed:

```rust
// seed_lift.rs:107
pub fn from_arc_grow<HFn>(
    grow:        Arc<dyn Fn(&Seed) -> N + Send + Sync>,
    entry_seeds: <Shared as Domain<()>>::Graph<Seed>,
    entry_heap_fn: HFn,
) -> Self where HFn: Fn() -> H + Send + Sync + 'static

// seed_lift.rs:148
pub fn from_rc_grow<HFn>(
    grow:        Rc<dyn Fn(&Seed) -> N>,
    entry_seeds: <Local as Domain<()>>::Graph<Seed>,
    entry_heap_fn: HFn,
) -> Self where HFn: Fn() -> H + 'static
```

## Assembled at .run() time, not .lift() time

The hand-off happens via `Stage2Base::provide_run_essentials`. For
`SeedPipeline<Shared, ...>`:

```rust
// hylic-pipeline/src/seed/stage2_base_shared.rs:39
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

The `SeedLift` is assembled in the `provide_run_essentials` frame
because two of its three ingredients (`root_seeds`, `entry_heap`)
come from the call site, not the pipeline. This means
`pipe.lift().wrap_init(w)` is reusable — the same composed chain runs
against different `(seeds, heap)` per call without rebuilding.

The synthetic `&entry_root` reference is created in the same frame so
its borrow outlives the `cont` body (the executor's `run` borrows it
through the chain). `EntryRoot` is payload-free, so it is
constructible at any `CurN` — the type parameter only needs to line
up at the type level.

## See also

- [09-lift-trait.md](./09-stage1-stage2-typestate.md) — the `Lift<D, N, H, R>`
  trait that `SeedLift` implements.
- [10-wrap-dispatch.md](./10-wrap-dispatch.md) — the `Wrap` trait
  that picks `Identity::Of<N> = N` vs `SeedWrap::Of<N> = SeedNode<N>`.
- [11-stage2-pipeline.md](./11-stage2-base-run.md) — the unified
  `Stage2Pipeline<Base, L>` and the per-domain `Stage2Base` impls.
- [14-explainer-leak.md](./14-explainer.md) — the
  `ExplainerResult<SeedNode<N>, H, R>` leak case.
- `hylic-docs/book/src/pipeline/seed.md` — `SeedPipeline`
  user-facing surface.
- `hylic-docs/book/src/pipeline/seednode.md` — the `SeedNode` seal
  story for users.
- `hylic-docs/book/src/design/pipeline_transformability.md` — why
  N-changing lifts are first-class.
