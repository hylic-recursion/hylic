# 06 — Three monomorphised axes: queue, accumulation, wake

Funnel exposes three orthogonal behavioural axes (queue topology,
accumulation strategy, wake policy). Replacing per-axis enums with
trait-level dispatch — `P::Queue::push`, `P::Accumulate::deliver`,
`P::Wake::should_notify` — means every push, sweep, accumulate is a
direct, inlinable call. No runtime branch on policy choice.

## Minified problem

```rust
// hylic/src/exec/variant/funnel/policy/mod.rs:20
pub trait FunnelPolicy: 'static {
    type Queue:      WorkStealing;
    type Accumulate: AccumulateStrategy;
    type Wake:       WakeStrategy;
}

// hylic/src/exec/variant/funnel/policy/mod.rs:29
pub struct Policy<
    Q: WorkStealing      = queue::PerWorker,
    A: AccumulateStrategy = accumulate::OnFinalize,
    W: WakeStrategy       = wake::EveryPush,
>(PhantomData<(Q, A, W)>);

impl<Q: WorkStealing, A: AccumulateStrategy, W: WakeStrategy> FunnelPolicy for Policy<Q, A, W> {
    type Queue = Q; type Accumulate = A; type Wake = W;
}
```

One type parameter on `Spec<P>`, three independent type-level choices
inside.

## Named presets

The presets are type aliases, not new structs:

```rust
// hylic/src/exec/variant/funnel/policy/mod.rs:50
pub type Robust         = Policy;
pub type Default        = Robust;
pub type GraphHeavy     = Robust;
pub type WideLight      = Policy<queue::Shared, accumulate::OnArrival>;
pub type LowOverhead    = Policy<queue::PerWorker, accumulate::OnFinalize, wake::OncePerBatch>;
pub type PerWorkerArrival = Policy<queue::PerWorker, accumulate::OnArrival>;
pub type SharedDefault  = Policy<queue::Shared>;
pub type HighThroughput = Policy<queue::PerWorker, accumulate::OnFinalize, wake::EveryK<4>>;
pub type StreamingWide  = Policy<queue::Shared, accumulate::OnArrival, wake::OncePerBatch>;
pub type DeepNarrow     = Policy<queue::PerWorker, accumulate::OnFinalize, wake::EveryK<2>>;
```

The default constructor produces `Spec<policy::Default>`:

```rust
// hylic/src/exec/variant/funnel/mod.rs:70
impl Spec<policy::Default> {
    pub fn default(n_workers: usize) -> Self {
        Spec { default_pool_size: n_workers,
            queue:      queue::per_worker::PerWorkerSpec { deque_capacity: 4096 },
            accumulate: accumulate::on_finalize::OnFinalizeSpec,
            wake:       wake::every_push::EveryPushSpec,
        }
    }
}
```

Every named preset constructor (`Spec::for_wide_light`,
`Spec::for_low_overhead`, etc., `mod.rs:102-139`) is defined as a
sequence of `with_*` axis-replacements starting from `Spec::default(n)`.
"Default" is the *one* source of defaults in the codebase.

## Axis 1 — queue topology

```rust
// hylic/src/exec/variant/funnel/policy/queue/mod.rs:19
pub trait TaskOps<N, H, R> {
    fn push(&self, task: FunnelTask<N, H, R>) -> Option<FunnelTask<N, H, R>>;
    fn try_acquire(&self) -> Option<FunnelTask<N, H, R>>;
}
```

Two impls:

- `PerWorker` (`policy/queue/per_worker.rs`) — one Chase-Lev deque per
  worker plus a steal bitmask. Workers pop from their own deque
  (LIFO, cache-hot); idle workers steal from victims selected via the
  bitmask. The Chase-Lev deque lives in
  `infra/deque.rs`.
- `Shared` (`policy/queue/shared.rs`) — single `StealQueue` shared by
  all workers (`infra/steal_queue/`). No deque-per-worker overhead;
  contention shows up as the workload narrows.

`push` returns `Option<FunnelTask>` — `Some(task)` means the queue
was full; the caller (always `WorkerCtx::push_task` at
`dispatch/worker.rs:31`) executes the overflow inline:

```rust
// hylic/src/exec/variant/funnel/dispatch/worker.rs:31
pub(crate) fn push_task(&self, task: FunnelTask<N, H, R>) {
    if let Some(overflow) = self.handle.push(task) {
        execute_task(self, overflow);
        return;
    }
    let mut state = self.wake_state.get();
    if P::Wake::should_notify(&mut state) {
        self.view().notify_idle();
    }
    self.wake_state.set(state);
}
```

This is the back-pressure mechanism — bounded queues cannot OOM the
walk; the producer becomes the consumer.

## Axis 2 — accumulation

```rust
// hylic/src/exec/variant/funnel/policy/accumulate/mod.rs:20
pub trait AccumulateStrategy: 'static {
    type Spec: Copy + Default + Send + Sync;

    fn deliver<N, H, R>(
        chain: &FoldChain<H, R>, slot: SlotRef, result: R,
        fold: &impl FoldOps<N, H, R>,
    ) -> Option<R>;

    fn set_total<N, H, R>(
        chain: &FoldChain<H, R>,
        fold: &impl FoldOps<N, H, R>,
    ) -> Option<R>;
}
```

Two impls:

- `OnArrival` (`policy/accumulate/on_arrival.rs:22`) — calls
  `chain.deliver_and_sweep` / `chain.set_total_and_sweep`. Streaming
  sweep with a CAS gate; results accumulate into the heap as they
  arrive.
- `OnFinalize` — calls `chain.deliver_and_finalize` /
  `chain.set_total_and_finalize`. Bulk sweep by the *last* event.
  No CAS contention during delivery (only the ticket atomic);
  bigger latency to first accumulate but lower per-delivery cost.

The choice picks at the `Cont::Slot` arm of `fire_cont`
(`hylic/src/exec/variant/funnel/cps/walk.rs:88`):

```rust
let delivered = P::Accumulate::deliver(&node.chain, slot, result, fold);
```

Direct static dispatch. `P::Accumulate::deliver` becomes one of the
two `chain.deliver_and_*` calls at compile time.

## Axis 3 — wake

```rust
// hylic/src/exec/variant/funnel/policy/wake/mod.rs:23
pub trait WakeStrategy: 'static {
    type Spec: Copy + Default + Send + Sync;
    type State: Copy;

    fn init_state(spec: &Self::Spec) -> Self::State;
    fn should_notify(state: &mut Self::State) -> bool;
    fn reset(state: &mut Self::State);
}
```

Three impls:

- `EveryPush` (`policy/wake/every_push.rs`) — `should_notify` returns
  `true` always. Robust default; minimal latency to wake idle workers.
- `OncePerBatch` (`policy/wake/once_per_batch.rs`) — first push per
  `graph.visit` only. `walk_cps` calls `wctx.reset_wake()` before
  each visit (`cps/walk.rs:128`); the first push fires `notify_one`
  on the eventcount, subsequent pushes in the same batch do not.
- `EveryK<const K: u32>` (`policy/wake/every_k.rs:8`) — every K-th
  push:

```rust
// hylic/src/exec/variant/funnel/policy/wake/every_k.rs:16
impl<const K: u32> WakeStrategy for EveryK<K> {
    type Spec = EveryKSpec;
    type State = u32;
    fn init_state(_spec: &EveryKSpec) -> u32 { 0 }
    fn should_notify(count: &mut u32) -> bool {
        *count += 1;
        *count == 1 || *count % K == 0
    }
    fn reset(count: &mut u32) { *count = 0; }
}
```

`K` is const-generic: `*count % K` compiles to `count & (K-1)` when
`K` is a power of two. `State = u32` lives in a `Cell<State>` on the
worker context (`dispatch/worker.rs:18`); per-worker, !Sync, never
shared.

The wake pipeline:

```
push_task ──► WorkStealing::push ──► Cell<WakeState> ──► WakeStrategy::should_notify
                                                          │
                                                          ▼
                                              FoldView::notify_idle
                                                          │
                                                          ▼
                                              EventCount::notify_one
                                              (only if idle_count > 0)
```

`notify_idle` reads `idle_count` Relaxed first
(`dispatch/view.rs:19`); the eventcount syscall only happens when at
least one worker is parked. This is the cheap path; the `WakeStrategy`
choice tunes how aggressively pushed tasks try to wake idle workers.

## Typestate axis builders

`Spec::with_queue`, `with_accumulate`, `with_wake` are inherent
methods on `Spec<Policy<Q, A, W>>` (note: only on the
`Policy<...>` instantiation; custom `FunnelPolicy` impls cannot use
them):

```rust
// hylic/src/exec/variant/funnel/policy/mod.rs:83
impl<Q: WorkStealing, A: AccumulateStrategy, W: WakeStrategy>
    super::Spec<Policy<Q, A, W>>
{
    pub fn with_queue<Q2: WorkStealing>(self, queue_spec: Q2::Spec) -> super::Spec<Policy<Q2, A, W>> { ... }
    pub fn with_accumulate<A2: AccumulateStrategy>(self, acc_spec: A2::Spec) -> super::Spec<Policy<Q, A2, W>> { ... }
    pub fn with_wake<W2: WakeStrategy>(self, wake_spec: W2::Spec) -> super::Spec<Policy<Q, A, W2>> { ... }
}
```

Each method is a typestate transition: `with_queue::<Shared>(..)`
turns `Spec<Policy<PerWorker, OnFinalize, EveryPush>>` into
`Spec<Policy<Shared, OnFinalize, EveryPush>>`. The `queue` /
`accumulate` / `wake` field types track the policy's associated
spec types. There is no runtime overhead and no enum widening.

## Decision guide

| Workload | Preset | Why |
| --- | --- | --- |
| Mixed / unknown | `Default` | PerWorker + OnFinalize + EveryPush. Robust. |
| Wide trees (bf=20+) | `WideLight` | Shared queue avoids deque-per-worker overhead. OnArrival starts cascade earlier. |
| Cheap fold (noop-like) | `LowOverhead` | OncePerBatch suppresses redundant wakeups when each push is microseconds. |
| Heavy accumulate | `HighThroughput` | EveryK<4> trades a little wake latency for syscall amortisation. |
| Deep narrow (bf=2) | `DeepNarrow` | EveryK<2>; smaller deque (2048) — narrow trees rarely exceed it. |
| Streaming (need partial results visible) | `StreamingWide` | Shared + OnArrival + OncePerBatch. |

Decision details: `hylic-docs/book/src/funnel/policies.md`.

## See also

- [05-funnel-executor.md](./05-funnel-executor.md) — the executor
  architecture this policy bundle parameterises.
- [07-cps-walk-foldchain.md](./07-cps-walk-foldchain.md) —
  `OnArrival` / `OnFinalize` implementation in `FoldChain`.
- [18-crate-split-exec-design.md](./18-crate-split.md) —
  how the policy axes survive the (anticipated) `hylic-funnel` crate
  split.
- `hylic-docs/book/src/funnel/policies.md` — preset catalogue with
  benchmarks.
- `hylic-docs/book/src/funnel/queue_strategies.md` — PerWorker vs
  Shared deep-dive.
- `hylic-docs/book/src/funnel/accumulation.md` — OnArrival vs
  OnFinalize.
- `hylic-docs/book/src/funnel/pool_dispatch.md` — pool/dispatch wake
  flow.
