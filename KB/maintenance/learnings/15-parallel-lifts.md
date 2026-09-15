# 15 — ParLazy and ParEager: lifts that fork-join

**Problem.** Funnel is a single-traversal CPS hylomorphism: it fuses
unfold and fold so no intermediate tree exists in memory. That works for
catamorphism-shaped workloads where the per-node accumulation can run
streaming. Some workloads can't: a fold whose accumulation requires *all*
children present at once, or a traversal that needs a separate evaluation
pass after the shape is known. Parallelism for these lives in the
`hylic-parallel-lifts` crate, as two `Lift<D, N, H, R>` impls — `ParLazy`
and `ParEager` — built on top of a shared scoped fork-join `WorkPool`.

## Minified Rust problem statement

`hylic-parallel-lifts/src/lift/lazy.rs:23`:

```rust,ignore
struct LazyNode<H, R> {
    heap: H,
    children: Vec<Arc<LazyNode<H, R>>>,
    result: OnceLock<R>,
}

#[derive(Clone)]
pub struct LazyHeap<H, R> {
    heap: H,
    children: Vec<Arc<LazyNode<H, R>>>,
}

#[derive(Clone)]
pub struct LazyResult<N, H, R> {
    node: Arc<LazyNode<H, R>>,
    fold: Fold<N, H, R>,
}
```

`hylic-parallel-lifts/src/lift/lazy.rs:71`:

```rust,ignore
#[derive(Clone)]
pub struct ParLazy {
    pool: Arc<WorkPool>,
}

impl<N, H, R> Lift<Shared, N, H, R> for ParLazy
where N: Clone + 'static, H: Clone + 'static, R: Clone + 'static,
{
    type N2   = N;
    type MapH = LazyHeap<H, R>;
    type MapR = LazyResult<N, H, R>;
    /* ... */
}
```

The eager mirror, `hylic-parallel-lifts/src/lift/eager.rs:97`:

```rust,ignore
pub struct EagerHeap<H, R> {
    heap: H,
    children: Vec<Completion<R>>,
    max_child_height: usize,
}

pub struct EagerResult<R> {
    completion: Completion<R>,
    height: usize,
}
```

## ParLazy: two-pass parallel evaluation

Phase 1 (pipeline-time): the `Lift::apply` body
(`hylic-parallel-lifts/src/lift/lazy.rs:99`) constructs a wrapped fold
whose `init` allocates `LazyHeap`, whose `acc` records child handles
(`heap.children.push(child.node.clone())` — *no fold work*), and whose
`finalize` snapshots the heap into a fresh `Arc<LazyNode>` with an
`OnceLock<R>` slot. Driving the lifted fold over a treeish builds a
data-only skeleton tree.

Phase 2 (post-drive): `ParLazy::eval(result)`
(`hylic-parallel-lifts/src/lift/lazy.rs:83`) walks the skeleton bottom-up,
parallelised via `fork_join_map`. The recursion is in
`eval_node` (`hylic-parallel-lifts/src/lift/lazy.rs:49`):

```rust,ignore
fn eval_node<N, H: Clone, R: Clone + Send, F: FoldOps<N, H, R>>(
    node: &Arc<LazyNode<H, R>>,
    fold: &SyncRef<'_, F>,
    view: &PoolExecView,
) -> R {
    if let Some(r) = node.result.get() {
        return r.clone();
    }
    let child_results = fork_join_map(view, &node.children, &|child| {
        eval_node::<N, H, R, F>(child, fold, view)
    }, 0, 8);
    let mut heap = node.heap.clone();
    for r in &child_results {
        fold.accumulate(&mut heap, r);
    }
    let result = fold.finalize(&heap);
    let _ = node.result.set(result.clone());
    result
}
```

The fold operations are *not* stored in the skeleton. They come in via the
`SyncRef<F>` parameter at evaluation time. That decoupling — data tree vs
fold ops — is what made domain-generic parallelism possible. The plan
`KB/archive/pre-housekeeping-2026-04-28/hylic-plans/lift-domain-refactor-apr02/`
details the previous-generation bug: the old ParLazy stored
`Box<dyn FnOnce + Send + Sync>` capturing the fold's acc/fin in each node.
For Local domain (`Rc<dyn Fn>` storage), capturing fold ops inside a `Send +
Sync` closure was a type error. New design: nodes hold only `(H, children,
OnceLock<R>)`; fold operations are borrowed externally via `SyncRef`.

## SyncRef<F>: the unsafe wrapper for fork-join scope

`hylic-parallel-lifts/src/fork_join.rs:14`:

```rust,ignore
pub struct SyncRef<'a, T: ?Sized>(pub &'a T);
unsafe impl<T: ?Sized> Sync for SyncRef<'_, T> {}
unsafe impl<T: ?Sized> Send for SyncRef<'_, T> {}
impl<T: ?Sized> std::ops::Deref for SyncRef<'_, T> {
    type Target = T;
    fn deref(&self) -> &T { self.0 }
}
```

Unconditionally `Send + Sync` over `&T`. The safety contract: the workers
only read through the reference; the reference's pointee outlives all
workers because `WorkPool::with` joins all threads at scope exit. For
`F: FoldOps<N, H, R>` over `Local`'s `Rc<dyn Fn>` storage, the pointee
itself is `!Send + !Sync`, but the parallel readers never clone, never
mutate refcounts — they only call `accumulate` / `finalize` through the
shared reference. The `unsafe impl` asserts that this read-only sharing
is sound for the workload at hand.

## The capture-method-trick: AssertSend (historical)

`SyncRef`'s wrap-around-reference design echoes a historical pattern in
hylic core. Pre-refactor, an `AssertSend<T>` wrapper with `unsafe impl
Send + Sync` bridged from non-`Send + Sync` closures into Shared's grow
slot. Critical detail: Rust 2021 precise-captures meant
`move |n| (wrapper.0)(n)` captured *only the inner field* `wrapper.0`
(potentially `!Send`), bypassing the `AssertSend` wrap. The fix:
`move |n| wrapper.get()(n)` — calling a method forces capture of the
whole struct so Send/Sync flow through. Documented in
`KB/archive/pre-housekeeping-2026-04-28/hylic-plans/lift-domain-refactor-apr02/technical-learnings.md:35`.
Today `Domain::make_grow` (`hylic/src/domain/mod.rs:55`) demands
`Send + Sync` uniformly on its closure input, so `AssertSend` is gone;
`SyncRef`'s wrap-around-`&T` shape is the surviving descendant of the
same idiom.

## ParEager: pipelined continuation-passing

The eager variant overlaps phase 1 and phase 2. Each leaf submits its
finalize as a task; each interior wires `Collector<H, R>` continuations
to its children. The last child's completion triggers the parent's
acc+finalize *inline* (no further submission). The structure
(`hylic-parallel-lifts/src/lift/eager.rs:67`):

```rust,ignore
struct Collector<N: 'static, H: 'static, R: 'static> {
    remaining: AtomicUsize,
    heap: Mutex<H>,
    child_results: Mutex<Vec<Option<R>>>,
    parent_completion: Completion<R>,
    fold: FoldPtr<N, H, R>,
}
```

`child_done(idx, result)` (line `:76`) atomically decrements `remaining`;
the worker that brings it from 1 to 0 runs the parent's acc loop and
finalize and signals `parent_completion`. Continuation chains all the way
to the root.

`EagerSpec` (`hylic-parallel-lifts/src/lift/eager.rs:54`):

```rust,ignore
pub struct EagerSpec {
    pub min_children_to_fork: usize,
    pub min_height_to_fork: usize,
}
```

`min_height_to_fork` is the height-based fork cutoff. Below that height,
the finalize body recurses inline (line `:229`): one worker walks the
small subtree without enqueuing tasks, eliminating overhead at the bottom
of the tree where work is small. Height is naturally available in a
catamorphism — `EagerHeap` tracks `max_child_height` during accumulation
(line `:209`).

`FoldPtr<N, H, R>` (line `:31`): a lifetime-erased raw pointer to the
fold ops. Continuation closures submitted to the pool queue are
`Box<dyn FnOnce + Send + 'static>` — a `SyncRef<'a>` cannot live in
`'static`. The fold sits in an `Rc<RefCell<Option<...>>>` "stash"
allocated in `lift_fold` and torn down in `unwrap`; `FoldPtr` is taken
once via `unsafe { FoldPtr::from_ref(stash_ref.as_ref().unwrap()) }`
(line `:184`) and copied into every Collector and leaf task. Safety
hangs on the stash outliving every worker, which holds because
`unwrap` blocks on the root completion before draining the stash.

## ConstructFold removal

Pre `seed-pipeline-unification`, ParLazy needed an
`unsafe trait ConstructFold<N>` to construct domain-typed folds in the
generic context — the safety contract (Shared closures actually `Send +
Sync`) was per-domain. Post-unification, `Domain::make_fold`
(`hylic/src/domain/mod.rs:48`) is the single uniform constructor with
the same documented contract; ParLazy's body uses it directly:

```rust,ignore
let wrapped: Fold<N, LazyHeap<H, R>, LazyResult<N, H, R>> =
    <Shared as Domain<N>>::make_fold(/* init, acc, fin */);
```

Same safety, fewer indirections, no `unsafe trait` impl per domain.

## See also

- [02 — The Domain system](./02-domain-system.md): closure-storage variance
  that drives `SyncRef`'s design.
- [03 — The Lift trait + CPS apply](./03-lift-and-cps.md): the trait
  ParLazy and ParEager implement.
- [04 — ShapeLift](./04-shape-lift.md): the simpler relative; ParLazy is
  a hand-rolled fold-xform.
- [05 — Funnel executor](./05-funnel-executor.md): the contrast — Funnel
  fuses, ParLazy materialises a skeleton.
- [16 — Pool executor](./16-pool-executor.md): the underlying scoped
  fork-join machinery.
- [19 — Accepted debts](./19-accepted-debts.md): the unsafe wrappers
  (SyncRef, FoldPtr) and their per-call safety arguments.
- `hylic-docs/book/src/cookbook/parallel_execution.md`: user-facing recipes.
- `hylic-docs/book/src/cookbook/zero_cost_performance.md`: the design
  tradeoffs versus Funnel.
- `KB/archive/pre-housekeeping-2026-04-28/hylic-plans/lift-domain-refactor-apr02/`:
  the data-tree vs closure-tree refactor history.
