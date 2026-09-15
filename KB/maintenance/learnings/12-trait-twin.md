# 12 — The Shared/Local trait-twin pattern: where it bites and where it doesn't

**Problem.** Every sugar file in `hylic-pipeline/src/sugars/` has a
`_shared.rs` and `_local.rs` mirror — `seed_shared.rs` / `seed_local.rs`,
`treeish_shared.rs` / `treeish_local.rs`, `stage2_shared.rs` /
`stage2_local.rs`. Per-domain `Stage2Base` impls (`stage2_base_shared.rs`,
`stage2_base_local.rs`) follow the same split. Bodies are line-for-line
identical except for `Arc` ↔ `Rc` and `+ Send + Sync` decoration. Why doesn't
a single generic-over-`Domain` impl work?

## Minified Rust problem statement

The two declarations side by side. Shared
(`hylic-pipeline/src/sugars/seed_shared.rs:14` — ANCHOR
`seed_sugars_shared_trait`):

```rust
pub trait SeedSugarsShared<N, Seed, H, R>: Sized
where N: Clone + 'static, Seed: Clone + 'static,
      H: Clone + 'static, R: Clone + 'static,
{
    fn filter_seeds<P>(self, pred: P) -> SeedPipeline<Shared, N, Seed, H, R>
    where P: Fn(&Seed) -> bool + Send + Sync + 'static;

    fn wrap_grow<W>(self, wrapper: W) -> SeedPipeline<Shared, N, Seed, H, R>
    where W: Fn(&Seed, &dyn Fn(&Seed) -> N) -> N + Send + Sync + 'static;

    fn map_node_bi<N2, Co, Contra>(self, co: Co, contra: Contra)
        -> SeedPipeline<Shared, N2, Seed, H, R>
    where N2: Clone + 'static,
          Co:     Fn(&N) -> N2 + Send + Sync + 'static,
          Contra: Fn(&N2) -> N + Send + Sync + 'static;
    /* ... */
}
```

Local (`hylic-pipeline/src/sugars/seed_local.rs:12`):

```rust
pub trait SeedSugarsLocal<N, Seed, H, R>: Sized
where N: Clone + 'static, Seed: Clone + 'static,
      H: Clone + 'static, R: Clone + 'static,
{
    fn filter_seeds<P>(self, pred: P) -> SeedPipeline<Local, N, Seed, H, R>
    where P: Fn(&Seed) -> bool + 'static;

    fn wrap_grow<W>(self, wrapper: W) -> SeedPipeline<Local, N, Seed, H, R>
    where W: Fn(&Seed, &dyn Fn(&Seed) -> N) -> N + 'static;

    fn map_node_bi<N2, Co, Contra>(self, co: Co, contra: Contra)
        -> SeedPipeline<Local, N2, Seed, H, R>
    where N2: Clone + 'static,
          Co:     Fn(&N) -> N2 + 'static,
          Contra: Fn(&N2) -> N + 'static;
    /* ... */
}
```

Two differences only: `Shared` vs `Local`, and `+ Send + Sync` is present in
the Shared closure bounds and absent in the Local ones.

## Why the GAT solver can't reduce this generically

A naïve attempt would be:

```rust
impl<D, N, Seed, H, R> SeedPipeline<D, N, Seed, H, R>
where D: ShapeCapable<N>, /* ... */
{
    pub fn run<E>(&self, /* ... */) -> R {
        let grow_arc: Arc<dyn Fn(&Seed) -> N + Send + Sync> = self.grow.clone();
        // ^ ERROR: cannot coerce <D as Domain<N>>::Grow<Seed, N> to Arc<...>
        //          The bound holds only for D = Shared.
        /* ... */
    }
}
```

Rust's trait solver does not reduce `<D as Domain<N>>::Grow<Seed, N>` to its
concrete storage type (`Arc<dyn Fn…>` for Shared, `Rc<dyn Fn…>` for Local)
inside a generic-over-`D` body. The equivalence holds at the equality level
(once `D` is pinned), but the solver does not use it for goal resolution
unless `Self = Shared` (or `Self = Local`) is fixed in scope.

The `Send + Sync` axis is the *symptom*; the underlying axis is the GAT
storage shape (`Arc<…>` vs `Rc<…>`). On Shared the trait object inside the
`Arc` carries `+ Send + Sync`; on Local it does not.

## The workaround — `gat_helpers.rs`

Per-domain free functions that pin `Self = Shared` (or `Self = Local`)
cause the GAT to normalise inside their scope. From
`hylic-pipeline/src/stage2/run/gat_helpers.rs:28`:

```rust
pub(crate) fn shared_grow_as_arc<Seed: 'static, NOut: 'static>(
    g: <Shared as Domain<NOut>>::Grow<Seed, NOut>,
) -> Arc<dyn Fn(&Seed) -> NOut + Send + Sync> {
    g
}
```

The function body is just `g`; the call is a no-op at runtime. The work is
purely at the type-checker level — passing `g` through the function pins
`Self = Shared` and lets the GAT reduce. Compare doc 13.

## When the duplication is irreducible

Anywhere the body needs to **construct a value** at type
`<D as Domain<N>>::X` from a value of a concrete storage type. Examples:

- `SeedPipeline::new` (`hylic-pipeline/src/seed/mod.rs:70`) — wraps
  `impl Fn(&Seed) -> N + Send + Sync + 'static` in `Arc::new(grow)` and
  stores in the `Grow<Seed, N>` slot. The Shared impl uses `Arc::new(grow)`;
  the Local impl uses `Rc::new(grow)`. Generic-over-D won't compile because
  the storage constructor differs.
- `SeedPipeline::wrap_grow` (`hylic-pipeline/src/sugars/seed_shared.rs:54`
  vs `:50` in `seed_local.rs`) — wraps the user's closure in
  `Arc::new(move |s| …)` resp. `Rc::new(move |s| …)`.
- `Stage2Base::provide_run_essentials` for `SeedPipeline` — calls
  `SeedLift::from_arc_grow` on Shared and `SeedLift::from_rc_grow` on Local
  (see `hylic-pipeline/src/seed/stage2_base_shared.rs:48` vs
  `hylic-pipeline/src/seed/stage2_base_local.rs:41`).

Each of these crosses the GAT boundary by *writing* a value into a
GAT-shaped slot.

## When duplication CAN be collapsed

When the body only handles values flowing *through* GAT-typed parameters and
stays GAT-typed end-to-end. Then the generic `D` is enough. Examples:

- `SeedPipeline::reshape` (`hylic-pipeline/src/seed/reshape.rs:15`) — single
  generic-over-D impl. Bodies are `reshape_grow(self.grow)` etc., which is
  GAT-typed in and GAT-typed out.
- `TreeishPipeline::reshape` (`hylic-pipeline/src/treeish/reshape.rs:13`) —
  single generic impl.
- `TreeishPipeline::Stage2Base` impl
  (`hylic-pipeline/src/treeish/stage2_base.rs:13`) — single generic-over-D
  impl. The body is `cont(IdentityLift, inputs)` — no value is constructed
  at a GAT-typed position.
- `Stage2Pipeline::run_with_inputs` (`hylic-pipeline/src/stage2/run/mod.rs:68`)
  — single generic impl across all `(Domain, Base)` cells. Achievable
  because the body routes through `TreeishSource::with_treeish` (yields a
  GAT-typed pair to its continuation) and then through
  `Stage2Base::provide_run_essentials` (the per-domain impl handles the
  SeedLift construction in a frame where `D` is pinned).

The seed-pipeline-unification cycle exploited this aggressively. The unified
run body lives in one file, and the per-domain SeedPipeline frame is reduced
to ~15 lines of `Stage2Base` impl.

## Accepted debt

The trait-twin pattern stays. A macro could collapse the
`SeedSugarsShared` / `SeedSugarsLocal` mirror files (and the others) into
single declarations parameterised by `Send + Sync` ON/OFF. The library
declined macros — declared as accepted debt; see doc 19.

The cost is roughly: 6 files in `sugars/` (3 sugar concerns × 2 domains), 2
files in `seed/stage2_base_*.rs`, plus the per-domain `WrapShared` /
`WrapLocal` impls in `stage2/wrap/`. Each file is mechanical to update and
read; the trait-twin shape is consistent across the workspace.

## See also

- [02-domain.md](./02-domain-system.md) — the `Domain` GAT trait
- [10-wrap-dispatch.md](./10-wrap-dispatch.md) — sugar Wrap dispatch
- [11-stage2-base-run.md](./11-stage2-base-run.md) — unified run body
- [13-gat-helpers.md](./13-gat-helpers.md) — `gat_helpers.rs`
- [19-debts.md](./19-accepted-debts.md) — accepted debts
- `hylic-docs/book/src/design/pipeline_transformability.md`
