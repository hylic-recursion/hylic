# 07 — FoldChain rake: CAS-gated streaming sweep

A per-node accumulator must let many threads `deliver` results from
completing children concurrently, while exactly one thread runs the
`accumulate` body and `finalize`. The shipped design uses a fused
`AtomicU32` (cursor + sweep gate) plus an `AtomicU64`-packed ticket
counter — no per-slot lock, no separate sweeping flag, no separate
cursor store.

## Minified problem

```rust
// hylic/src/exec/variant/funnel/cps/chain.rs:80
pub struct FoldChain<H, R> {
    heap:     UnsafeCell<H>,
    first:    SlotBuf<R>,
    appended: AtomicU32,
    state:    AtomicU64,    // low32: events_done, high32: total (0=unknown)
    sweep:    AtomicU32,    // bit31: sweeping gate, bits 0-30: cursor position
    done:     AtomicBool,   // finalized
}

// chain.rs:72  packing helpers
fn pack_total(total: u32) -> u64 { (total as u64) << 32 }
fn unpack(state: u64) -> (u32, u32) { (state as u32, (state >> 32) as u32) }

// chain.rs:77  gate flag
const SWEEPING: u32 = 1 << 31;
```

Two atomics carry all the synchronisation:

- `state: AtomicU64` packs `events_done` (low 32) and `total` (high
  32). Each event `fetch_add`s its contribution and reads both
  fields atomically.
- `sweep: AtomicU32` packs the cursor (bits 0–30) and the SWEEPING
  gate (bit 31). One CAS sets the gate and reads the cursor atomically;
  one store advances the cursor and releases the gate atomically.

## The ticket protocol

Three event types contribute to the ticket:

- A child's `deliver_and_*` call: `fetch_add(1, Relaxed)` — increments
  `events_done` by 1.
- The parent's `set_total_and_*` call: `fetch_add(pack_total(total),
  Relaxed)` — writes `total` into the high half.
- Both: each looks at its own `prev` to decide whether it was the
  *last* event.

```rust
// chain.rs:116  deliver_and_sweep
pub fn deliver_and_sweep<N>(&self, slot: SlotRef, result: R, fold: &impl FoldOps<N, H, R>) -> Option<R> {
    let cell = self.slot_at(slot.0);
    unsafe { (*cell.result.get()).write(result); }
    cell.filled.store(true, Ordering::Release);

    let prev = self.state.fetch_add(1, Ordering::Relaxed);
    let (done_before, total) = unpack(prev);
    let am_finalizer = total > 0 && done_before + 1 >= total;

    if let Some(r) = self.try_sweep(fold) { return Some(r); }
    // ... finalizer wait loop on done ...
}
```

Exactly one event sees the state where its own contribution
completes the chain (`am_finalizer` true). That event is responsible
for ensuring `finalize` runs — either directly (it acquires the gate
and runs `try_sweep`), or by spinning on `done.load(Acquire)` until a
peer raker observes completion.

## OnArrival mode: streaming sweep with CAS gate

`try_sweep` (chain.rs:238) is the rake:

```rust
fn try_sweep<N>(&self, fold: &impl FoldOps<N, H, R>) -> Option<R> {
    let s = self.sweep.load(Ordering::Relaxed);
    if s & SWEEPING != 0 { return None; }
    if self.sweep.compare_exchange(s, s | SWEEPING, Ordering::Acquire, Ordering::Relaxed).is_err() {
        return None;
    }
    if self.done.load(Ordering::Relaxed) {
        self.sweep.store(s, Ordering::Release);
        return None;
    }

    let heap = unsafe { &mut *self.heap.get() };
    let mut pos = s; // s is the cursor (SWEEPING bit was 0)
    let appended = self.appended.load(Ordering::Relaxed);

    while pos < appended {
        if !self.slot_at(pos).filled.load(Ordering::Acquire) { break; }
        let result = unsafe { (*self.slot_at(pos).result.get()).assume_init_read() };
        fold.accumulate(heap, &result);
        pos += 1;
    }

    let (_, total) = unpack(self.state.load(Ordering::Relaxed));
    if total > 0 && pos >= total {
        self.done.store(true, Ordering::Release);
        let result = fold.finalize(unsafe { &*self.heap.get() });
        self.sweep.store(pos, Ordering::Release);
        return Some(result);
    }

    self.sweep.store(pos, Ordering::Release);
    None
}
```

Algorithm:

1. Probe `sweep` Relaxed; if SWEEPING is set, bail (some peer holds
   the gate).
2. CAS `(s, s | SWEEPING)` Acquire — both acquires the gate AND reads
   the cursor in one operation. Failure: another raker beat us; bail.
3. Inside the gate, read `done` Relaxed. If the previous gate-holder
   already finalised, release the gate and return.
4. Stream-sweep filled slots from cursor to highest contiguous filled
   (per-slot `Acquire` synchronises with the writer's `Release` at
   `cell.filled.store(true, Release)`).
5. Each accumulated slot calls `fold.accumulate(heap, &result)`.
6. If `total_known && cursor >= total`: `done.store(true, Release)`,
   `fold.finalize(&heap)`, store the new cursor (releasing the
   gate), return `Some(R)`.
7. Else: store cursor (releasing the gate), return `None`.

Step 6's `done.store(Release)` is important. The next raker that
acquires the gate via CAS Acquire (step 2) and then loads `done`
Relaxed (step 3) is guaranteed to observe `done == true`, because
the Acquire/Release pairing on `sweep` synchronises everything that
happened before the Release store with everything that happens after
the Acquire load. No double-finalize is possible.

## OnFinalize mode: bulk sweep by last event

`OnFinalize` skips per-delivery sweeping entirely. Each delivery only
flips its slot's `filled` flag and increments the ticket. The thread
that sees `am_finalizer == true` does the bulk sweep:

```rust
// chain.rs:177  deliver_and_finalize
pub fn deliver_and_finalize<N>(&self, slot: SlotRef, result: R, fold: &impl FoldOps<N, H, R>) -> Option<R> {
    let cell = self.slot_at(slot.0);
    unsafe { (*cell.result.get()).write(result); }
    cell.filled.store(true, Ordering::Release);
    let prev = self.state.fetch_add(1, Ordering::Relaxed);
    let (done_before, total) = unpack(prev);
    if total > 0 && done_before + 1 >= total {
        return Some(self.bulk_finalize(fold));
    }
    None
}
```

`bulk_finalize` (chain.rs:203) acquires unique heap access via the
single-finalizer ticket guarantee, walks all slots in order (spinning
on `filled.load(Acquire)` for any not yet visible), accumulates them
all, and runs `finalize`. No CAS gate needed — only one thread ever
runs this body.

The trade-off: OnArrival starts the cascade earlier (the parent's
`finalize` can fire as soon as the slots fill in DFS order); OnFinalize
trades that for cheaper deliveries.

## SlotBuf: inline-first slots with linked overflow

```rust
// chain.rs:37
struct SlotBuf<R> {
    slots: [SlotCell<R>; INITIAL_CAP],   // INITIAL_CAP = 8
    next:  AtomicPtr<OverflowBuf<R>>,
}

struct OverflowBuf<R> {
    slots:    Box<[SlotCell<R>]>,
    next:     AtomicPtr<OverflowBuf<R>>,
    capacity: usize,
}
```

The first 8 slots live inline in the `FoldChain` (no allocation for
the common `bf <= 8` case). On overflow, `ensure_overflow`
(chain.rs:305) does a CAS-installed linked list of doubling-size
overflow buffers — no resize-and-copy, no relocation of existing
slots. `append_slot` is `appended.fetch_add(1, Relaxed) → SlotRef`
(chain.rs:105); `slot_at` walks the linked list once for indices
beyond the first 8.

## fire_cont cascade: trampolined replies

`fire_cont` (`hylic/src/exec/variant/funnel/cps/walk.rs:48`) is a
loop, not a recursion. Each accumulating delivery either:

- returns `None` from `P::Accumulate::deliver` (this child is not
  the final event for its chain) — `fire_cont` returns; the worker
  goes back to `try_acquire`.
- returns `Some(finalized)` (this child *was* the final event) — the
  loop takes the `ChainNode`'s parent continuation
  (`node.take_parent_cont()`) and continues with the new
  `(cont, result)`. The reply walks UP the spine without touching
  the call stack.

A deep single-child chain (`Direct → Direct → Direct → ... → Root`)
unwinds in O(1) stack regardless of depth. Combined with first-child
inlining in `walk_cps` (the same thread allocates the `ChainNode` and
later reads it from its L1 in `fire_cont`'s `Cont::Slot` arm), the
cascade is cache-warm.

## Memory ordering — the proof

Why no double-finalise:

1. Raker A: CAS `sweep` from `(cursor=c, gate=0)` to
   `(cursor=c, gate=1)` Acquire — succeeds. Sweeps. Decides
   `cursor >= total`. Stores `done=true` Release (chain.rs:271).
   Stores `sweep = (cursor=pos, gate=0)` Release (chain.rs:274).
2. Raker B: CAS `sweep` from `(cursor=pos, gate=0)` to
   `(cursor=pos, gate=1)` Acquire (chain.rs:241) — succeeds.
3. The Acquire on `sweep` in B's CAS happens-after A's Release on
   `sweep`. By transitivity, B's subsequent `done.load(Relaxed)`
   (chain.rs:244) observes A's `done.store(true, Release)`.
4. B sees `done == true`, releases the gate (`sweep.store(s,
   Release)`, chain.rs:245), returns `None`.

Two rakers cannot both finalise; the gate-release ordering carries
the `done` flag.

## Why the finalizer can spin

A non-finalizer raker can race past with the gate, sweep nothing
(slots not yet filled), and release. Meanwhile the finalizer (the
delivery that incremented the ticket to `total`) might not have got
the gate. To prevent it from returning `None` (which would leave the
parent chain unfinalised), the finalizer enters a spin loop:

```rust
// chain.rs:131
if am_finalizer {
    let mut spins = 0u32;
    loop {
        if self.done.load(Ordering::Acquire) { return None; }
        if let Some(r) = self.try_sweep(fold) { return Some(r); }
        spins += 1;
        if spins > 50_000_000 {
            panic!("deliver_and_sweep finalizer stuck: gate holder not releasing");
        }
        std::hint::spin_loop();
    }
}
```

Either it gets the gate and finalises (`Some(r)`), or it observes
`done = true` set by a peer raker (`None`). The 50M-spin panic is a
correctness sentinel — under correct concurrency the loop terminates
in O(thread count) iterations.

## See also

- [05-funnel-executor.md](./05-funnel-executor.md) — where
  `FoldChain` is allocated (`Arena<ChainNode<H, R>>` in `run_fold`).
- [06-funnel-policies.md](./06-funnel-policies.md) — `OnArrival` /
  `OnFinalize` strategy choice that picks between `deliver_and_sweep`
  and `deliver_and_finalize`.
- [19-debts.md](./19-accepted-debts.md) — known concerns; the spin sentinel
  panic and overflow-buffer ABA-style audit live there.
- `hylic-docs/book/src/funnel/cascade.md` — the reply cascade as
  user docs.
- `hylic-docs/book/src/funnel/accumulation.md` — accumulation
  strategy comparison.
- `hylic-docs/book/src/funnel/cps_walk.md` — DFS spine and the
  reply protocol.
- `hylic-docs/book/src/funnel/ticket_system.md` — the
  packed-state ticket explained for users.
- `hylic-docs/book/src/funnel/infrastructure.md` — `SlotBuf`, arenas,
  eventcount.
