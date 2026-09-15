# 05 — Funnel: CPS work-stealing parallel executor

Parallelise hylomorphism in a single fused pass with no tree
materialisation, using a scoped thread pool, work-stealing queues,
defunctionalised continuations, and a per-node accumulator with no
per-slot lock on the uncontended path.

## Minified problem

```rust
// hylic/src/exec/variant/funnel/mod.rs:30
pub struct Spec<P: FunnelPolicy = policy::Default> {
    pub default_pool_size: usize,
    pub queue:      <P::Queue      as WorkStealing>::Spec,
    pub accumulate: <P::Accumulate as AccumulateStrategy>::Spec,
    pub wake:       <P::Wake       as WakeStrategy>::Spec,
}

// hylic/src/exec/variant/funnel/mod.rs:169
impl<N, R, D: Domain<N>, G, P: FunnelPolicy> Executor<N, R, D, G> for Spec<P>
where N: Clone + Send + 'static, R: Send + 'static,
      G: crate::ops::TreeOps<N> + Send + Sync + 'static,
{
    fn run<H: 'static>(&self, fold: &D::Fold<H, R>, graph: &G, root: &N) -> R {
        self.with_session(|session| Executor::<N, R, D, G>::run(session, fold, graph, root))
    }
}
```

## Architectural separation

Three layers, three lifetimes, three responsibilities:

1. **Pool** (`hylic/src/exec/variant/funnel/pool.rs:66`) — scoped
   `std::thread::scope` worker pool. Type-erases the per-fold payload
   to a `Job { call: unsafe fn(*const (), usize), data: *const () }`
   (`pool.rs:21`). Knows nothing about folds, accumulation, or graphs.
2. **Dispatch** (`hylic/src/exec/variant/funnel/dispatch/mod.rs:22`) —
   the typed boundary. `run_fold<N, H, R, F, G, P>` allocates the
   per-fold arenas (`Arena<ChainNode<H, R>>`,
   `ContArena<Cont<H, R>>`), the `RootCell<R>`, the
   `FoldView<'a>` (per-fold atomics), and the `WalkCtx<'a, ...>`.
   Erases the resulting `FoldState` to a `Job` and pushes through
   `dispatch(pool_state, &job, || { ... caller-side walk ... })`.
3. **CPS walk** (`hylic/src/exec/variant/funnel/cps/walk.rs:103`) —
   the algorithm. `walk_cps`, `fire_cont`, `execute_task`. Generic
   over `P: FunnelPolicy`; every policy choice resolves at
   monomorphisation. The pool sees `*const ()`; the algorithm sees
   `&WalkCtx<'a, F, G, H, R, P>`.

The fold state lives on the executor's stack frame; the pool's worker
threads borrow it. The scoped pool guarantees all workers join before
`run_fold` returns — that is what makes the raw pointers in
`Cont::Root(*const RootCell<R>)` and the erased `Job::data` sound.

## Defunctionalised continuations

`Cont` is a sum type, not a closure:

```rust
// hylic/src/exec/variant/funnel/cps/cont.rs:18
pub enum Cont<H, R> {
    /// Raw pointer to stack-local RootCell in run_fold.
    /// SAFETY: The scoped pool guarantees all workers complete before
    /// run_fold returns — the RootCell outlives every Cont::Root.
    Root(*const RootCell<R>),
    Direct { heap: H, parent_idx: ContIdx },
    Slot { node: ArenaIdx, slot: SlotRef },
}
```

Three arms, one for each branching multiplicity:

- `Root` — produces the final `R` into the stack-local cell, releases
  `view.fold_done`, fires the eventcount.
- `Direct` — single-child parent. The parent's heap is carried
  *inside* the `Cont` (no `ChainNode` needed, no allocation in the
  arena). The continuation pointer `parent_idx` is into a small
  bump-allocated `ContArena`.
- `Slot` — multi-child parent. `node: ArenaIdx` indexes a
  `ChainNode<H, R>` in the chain arena; `slot: SlotRef` is the
  position in the chain's slot buffer this child should fill.

`fire_cont` is a trampoline (no recursion):

```rust
// hylic/src/exec/variant/funnel/cps/walk.rs:48
pub(crate) fn fire_cont<N, H, R, F, G, P: FunnelPolicy>(
    ctx: &WalkCtx<'_, F, G, H, R, P>,
    mut cont: Cont<H, R>,
    mut result: R,
)
```

The `loop { match cont { ... } }` body chains replies up the DFS spine.
A deep single-child chain (`Direct → Direct → Direct → ... → Root`)
runs in O(1) stack regardless of depth.

## walk_cps: DFS with first-child inlining

`walk_cps` (`hylic/src/exec/variant/funnel/cps/walk.rs:103`) does one
pass over `graph.visit(&node, ...)`, counting children and recording
the first one. Then:

- `child_count == 0` → leaf. Finalise the heap, `fire_cont` upward.
- `child_count == 1` → straight line. Build a `Cont::Direct` with the
  parent's heap inline, recurse into the child *on the same thread*
  by `continue`-ing the outer loop (`node = child; cont = ...`).
- `child_count >= 2` → fan-out. Allocate a `ChainNode`, append a
  `SlotRef` per non-first child, push them as `FunnelTask::Walk`s
  with `Cont::Slot { node: idx, slot }` continuations
  (walk.rs:150-153). The first child runs inline on this thread,
  again via the outer loop.

First-child inlining is the cache-warmth lever. The thread that
computed `heap = fold.init(&node)` and allocated the `ChainNode<H, R>`
is the same thread that walks DOWN to its first descendant and back
UP through `fire_cont`'s `Cont::Slot` arm — every memory location it
touches is in its L1.

## Per-axis dispatch is monomorphised

The `Cont::Slot` arm dispatches accumulation *through the trait*:

```rust
// hylic/src/exec/variant/funnel/cps/walk.rs:88
let delivered = P::Accumulate::deliver(&node.chain, slot, result, fold);
```

`P::Accumulate` is one of `OnArrival` or `OnFinalize` — concrete unit
structs implementing `AccumulateStrategy` (see
`policy/accumulate/on_arrival.rs:22`,
`policy/accumulate/on_finalize.rs`). `deliver` is a static method.
Monomorphisation produces a direct call with no vtable, no `match`,
no `Box<dyn Trait>`.

The same pattern holds for `P::Wake::should_notify` (called in
`push_task`, `dispatch/worker.rs:37`) and `P::Queue::handle` (called
in dispatch and the worker loop, `worker.rs:100`).

## WorkStealing GAT

Queue topology is hidden behind:

```rust
// hylic/src/exec/variant/funnel/policy/queue/mod.rs:28
pub trait WorkStealing: 'static {
    type Spec: Copy + Default + Send + Sync;
    type Store<N: Send + 'static, H: 'static, R: Send + 'static>: Send + Sync;
    type Handle<'a, N: Send + 'static, H: 'static, R: Send + 'static>: TaskOps<N, H, R>
    where Self: 'a;

    fn create_store<N: Send + 'static, H: 'static, R: Send + 'static>(
        spec: &Self::Spec, n_workers: usize,
    ) -> Self::Store<N, H, R>;

    fn handle<'a, N: Send + 'static, H: 'static, R: Send + 'static>(
        store: &'a Self::Store<N, H, R>, worker_idx: usize,
    ) -> Self::Handle<'a, N, H, R>;
}
```

`Store` is per-fold (the chase-Lev deque array, or the single shared
queue); `Handle<'a>` is per-worker (a `&'a` borrow of the store with
the worker index baked in). `TaskOps<N, H, R>` is what the algorithm
uses: `push`, `try_acquire`. The `Send + Sync` bound on `Store` is
load-bearing — workers are spawned on multiple threads and all touch
the same store concurrently.

## Spec → Session → run

Three entry points, decreasing scope:

```rust
// hylic/src/exec/variant/funnel/mod.rs:154
impl<P: FunnelPolicy> ExecutorSpec for Spec<P> {
    type Resource<'r> = &'r Pool<'r>;
    type Session<'s>  = Session<'s, P>;
    fn attach(self, pool: &'_ Pool<'_>) -> Session<'_, P> { ... }
    fn with_session<R>(&self, f: impl for<'s> FnOnce(&Session<'s, P>) -> R) -> R {
        Pool::with(self.default_pool_size, |pool| f(&(*self).attach(pool)))
    }
}
```

- `Spec::run` (mod.rs:174) — convenience: spins up a pool, attaches a
  session, runs once, joins. The single-fold path.
- `Session::run` (mod.rs:195) — runs a fold against an existing
  attached pool. Lets you reuse the pool across many folds without
  re-spawning threads.
- Direct `dispatch::run_fold` — internal, called by `Session::run`.

## See also

- [06-funnel-policies.md](./06-funnel-policies.md) — the three axes
  (queue / accumulate / wake) and how presets compose them.
- [07-cps-walk-foldchain.md](./07-cps-walk-foldchain.md) — the
  `FoldChain` rake algorithm and the streaming-sweep gate.
- [16-pool-executor.md](./16-pool-executor.md) — pool dispatch, the
  `Job` boundary, and `in_job` latching.
- `hylic-docs/book/src/funnel/overview.md` — user-facing tour.
- `hylic-docs/book/src/funnel/cps_walk.md` — CPS walk algorithm.
- `hylic-docs/book/src/funnel/pool_dispatch.md` — pool/dispatch
  boundary as documented for users.
