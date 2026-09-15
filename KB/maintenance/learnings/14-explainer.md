# 14 — Explainer as a Lift; SeedExplainerResult projection

**Problem.** Explainer is computation tracing: at every node, capture
`(initial_heap, working_heap, child_results, finalize_arrow)`. It is implemented
as a `Lift<D, N, H, R>` whose `MapH = ExplainerHeap<N, H, ChildR>` and
`MapR = ExplainerResult<N, H, R>`. Composed onto a chain via the standard
`ShapeLift` machinery, it works for `TreeishPipeline` cleanly. On the
`SeedPipeline` path the chain-tip `R` ends up containing `SeedNode<N>` —
the structural leak called out in critique #3 of `KB/.plans/phd_visit/`.
A `SeedExplainerResult<N, H, R>` projection (a `From` impl) closes the
leak for the common case.

## Minified Rust problem statement

The data types, verbatim from `hylic/src/prelude/explainer.rs:19`:

```rust,ignore
#[derive(Clone)]
pub struct ExplainerStep<H, ChildR>
where H: Clone, ChildR: Clone,
{
    pub incoming_result: ChildR,
    pub resulting_heap:  H,
}

#[derive(Clone)]
pub struct ExplainerHeap<N, H, ChildR>
where N: Clone, H: Clone, ChildR: Clone,
{
    pub initial_heap: H,
    pub node:         N,
    pub transitions:  Vec<ExplainerStep<H, ChildR>>,
    pub working_heap: H,
}

#[derive(Clone)]
pub struct ExplainerResult<N, H, R>
where N: Clone, H: Clone, R: Clone,
{
    pub orig_result: R,
    pub heap:        ExplainerHeap<N, H, ExplainerResult<N, H, R>>,
}
```

The MapR is `ExplainerResult<N, H, R>` — its `heap.transitions[i].incoming_result`
is itself an `ExplainerResult<N, H, R>`, so the trace nests recursively.
Equivalent in spirit to the histomorphism algebra (each step "remembers"
the full child result, not just the folded one).

## The lift constructor

`hylic/src/domain/shared/shape_lifts/explainer.rs:78` (ANCHOR
`explainer_lift_ctor`):

```rust,ignore
pub fn explainer_lift<N, H, R>()
    -> ShapeLift<Shared, N, H, R,
                 N,
                 ExplainerHeap<N, H, ExplainerResult<N, H, R>>,
                 ExplainerResult<N, H, R>>
where N: Clone + Send + Sync + 'static,
      H: Clone + Send + Sync + 'static,
      R: Clone + Send + Sync + 'static,
```

The `ShapeLift<D, N, H, R, N2, MapH, MapR>` parameters reveal the shape:
`N2 = N` (treeish unchanged), `MapH` wraps H carrying transitions, `MapR`
carries the trace. The fold-xform body (lines 88–110 of the same file) is
the heart of it. Three clones of the original fold are taken; in the
returned `<Shared as ShapeCapable<N>>::FoldXform`:

```rust,ignore
sfold::fold(
    move |n: &N| ExplainerHeap::new(n.clone(), f1.init(n)),
    move |heap: &mut ExplainerHeap<N, H, ExplainerResult<N, H, R>>,
          child: &ExplainerResult<N, H, R>| {
        f2.accumulate(&mut heap.working_heap, &child.orig_result);
        heap.transitions.push(ExplainerStep {
            incoming_result: child.clone(),
            resulting_heap:  heap.working_heap.clone(),
        });
    },
    move |heap: &ExplainerHeap<N, H, ExplainerResult<N, H, R>>| ExplainerResult {
        orig_result: f3.finalize(&heap.working_heap),
        heap:        heap.clone(),
    },
)
```

`init` snapshots the empty trace heap. `accumulate` performs the original
fold's accumulation and snapshots the post-acc heap into a transition
record. `finalize` returns both the original fold's R and the accumulated
trace. The Local mirror is in
`hylic/src/domain/local/shape_lifts/explainer.rs:18` — same body, no `Send +
Sync`, `Rc` storage.

## The seed-rooted leak

When the explainer composes onto a `SeedPipeline<D, N, Seed, H, R>`, the
post-pre-lift node type is `<SeedWrap as Wrap>::Of<N>` = `SeedNode<N>`.
The chain-tip `MapR` therefore reads as `ExplainerResult<SeedNode<N>, H, R>`
— `SeedNode` appears in the user-visible chain-tip type. Critique #3 in
`KB/.plans/phd_visit/10-critiques.md:96` flags this as a moderate-severity
abstraction leak.

The cookbook test at `hylic-pipeline/src/tests/cookbook/explain.rs:24`
shows the leak in the wild:

```rust,ignore
let r: ExplainerResult<SeedNode<u64>, u64, u64> = basic()
    .lift()
    .explain()
    .run_from_slice(
        &dom::exec(funnel::Spec::default(4)),
        &[0u64],
        0u64,
    );
```

The annotation on `r` is the leak: the user has to type `SeedNode<u64>`
to bind the run output.

## The N-typed projection

`hylic/src/prelude/explainer.rs:91`:

```rust,ignore
#[derive(Clone)]
pub struct SeedExplainerResult<N, H, R>
where N: Clone, H: Clone, R: Clone,
{
    pub entry_initial_heap: H,
    pub entry_working_heap: H,
    pub orig_result:        R,
    pub roots:              Vec<ExplainerResult<N, H, R>>,
}
```

The conversion (`hylic/src/prelude/explainer.rs:106`):

```rust,ignore
impl<N, H, R> From<ExplainerResult<SeedNode<N>, H, R>> for SeedExplainerResult<N, H, R>
where N: Clone, H: Clone, R: Clone,
{
    fn from(raw: ExplainerResult<SeedNode<N>, H, R>) -> Self {
        let roots: Vec<ExplainerResult<N, H, R>> = raw.heap.transitions
            .into_iter()
            .map(|step| unwrap_lifted_below_root(step.incoming_result))
            .collect();
        SeedExplainerResult {
            entry_initial_heap: raw.heap.initial_heap,
            entry_working_heap: raw.heap.working_heap,
            orig_result:        raw.orig_result,
            roots,
        }
    }
}
```

The transformation has two effects: the synthetic Entry row at the trace
root is promoted out of the tree as three flat fields, and every
`SeedNode<N>` below the root (which is, by invariant, always
`SeedNode::Node(n)`) is unwrapped into plain `N`. The recursive helper
`unwrap_lifted_below_root` (`hylic/src/prelude/explainer.rs:139`) walks
the trace and calls `node_lifted.into_node().expect(...)` at each level.
The expectation message — *"SeedExplainerResult invariant: SeedNode::Entry
only at trace root"* — documents the invariant; if a future custom Lift
fabricates an Entry row below the synthetic one, the projection will panic
loudly.

After conversion the user-visible shape carries `N`, `H`, `R` — `SeedNode`
no longer appears in any field. Critique #3 calls this a "user-applied
fix that closes the leak for the common case but is user-applied". The
ergonomic cost is exactly one `.into()` call.

## The `.explain()` sugar

`hylic-pipeline/src/sugars/stage2_shared.rs:164` wraps the per-domain
constructor through Wrap dispatch:

```rust,ignore
fn explain(self) -> Self::With<ShapeLift<Shared,
    <<Self::Base as Stage2Base>::Wrap as Wrap>::Of<UN>, H, R,
    <<Self::Base as Stage2Base>::Wrap as Wrap>::Of<UN>,
    ExplainerHeap<<<Self::Base as Stage2Base>::Wrap as Wrap>::Of<UN>, H,
                  ExplainerResult<<<Self::Base as Stage2Base>::Wrap as Wrap>::Of<UN>, H, R>>,
    ExplainerResult<<<Self::Base as Stage2Base>::Wrap as Wrap>::Of<UN>, H, R>>>
where
    <Self::Base as Stage2Base>::Wrap: WrapShared,
    <<Self::Base as Stage2Base>::Wrap as Wrap>::Of<UN>: Clone + Send + Sync + 'static,
{
    self.then_lift(<<Self::Base as Stage2Base>::Wrap as WrapShared>::build_explain::<UN, H, R>())
}
```

`<Wrap as Wrap>::Of<UN>` is `UN` for `TreeishWrap` and `SeedNode<UN>` for
`SeedWrap`; `build_explain` for the seed wrap (`stage2/wrap/shared.rs:481`)
calls `Shared::explainer_lift::<SeedNode<UN>, H, R>()`. That is where the
chain-tip type acquires `SeedNode<UN>`.

## Format helpers

`hylic/src/prelude/explainer_format.rs` provides four ready-made
`Fold<ExplainerHeap<N, H, R>, String, String>` constructors:
`trace_fold_compact` (`:20`), `trace_fold_full` (`:36`),
`trace_fold_brief` (`:59`), `trace_fold_indented` (`:71`). They are
pass-as-`fmt_ctor` to the `.explain_describe(fmt_ctor, emit)` sugar
(`hylic-pipeline/src/sugars/stage2_shared.rs:177`), which consumes the
trace per-node and emits via the `emit: Fn(&str)` callback. Useful for
streaming a flat textual transcript without ever materialising the full
`ExplainerResult` tree.

## See also

- [03 — The Lift trait + CPS apply](./03-lift-and-cps.md): the trait this
  builds on; `apply<T>(treeish, fold, cont) -> T`.
- [04 — ShapeLift](./04-shape-lift.md): the universal "store three xforms"
  lift used by `explainer_lift`.
- [08 — SeedLift and SeedNode](./08-seed-lift-seed-node.md): why the chain
  tip becomes `SeedNode<N>` after a seeded run.
- [10 — Wrap dispatch](./10-wrap-dispatch.md): how `.explain()` resolves
  per-domain to the right `build_explain` body.
- [19 — Accepted debts](./19-accepted-debts.md): the SeedNode chain-tip
  leak as a debt.
- `hylic-docs/book/src/cookbook/explainer.md`: user-facing recipe.
- `hylic-docs/book/src/pipeline/seednode.md`: the projection from the
  user's perspective.
- `hylic-docs/book/src/concepts/lifts.md`: the lift algebra including
  Explainer in the catalog.
