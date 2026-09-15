# 10 — Wrap dispatch: how one sugar trait reaches both Bases

**Problem.** A Stage-2 chain over a `TreeishPipeline` operates on `N`. Over a
`SeedPipeline` it operates on `SeedNode<N>`. Sugars take user closures over
`&UN` (the user-facing N). To have one sugar trait body handle both, you need
a type-level dispatch that, inside the trait body, names
`<<Self::Base as Stage2Base>::Wrap as Wrap>::Of<UN>` — collapsing to `UN` for
treeish-rooted chains and `SeedNode<UN>` for seed-rooted ones. Plus the body
must *construct* the right `ShapeLift` value, which differs per
`(Wrap, Domain)`.

## Minified Rust problem statement

```rust
// hylic-pipeline/src/stage2/wrap/mod.rs:27 — ANCHOR wrap_trait
pub trait Wrap {
    type Of<UN: Clone + 'static>: Clone + 'static;
}

// hylic-pipeline/src/stage2/wrap/mod.rs:41
pub struct Identity;
impl Wrap for Identity { type Of<UN: Clone + 'static> = UN; }

// hylic-pipeline/src/stage2/wrap/mod.rs:52
pub struct SeedWrap;
impl Wrap for SeedWrap { type Of<UN: Clone + 'static> = SeedNode<UN>; }
```

Plus the per-domain build subtraits — signature for `wrap_init`:

```rust
// hylic-pipeline/src/stage2/wrap/shared.rs:33 — ANCHOR wrap_shared_build_init_signature
pub trait WrapShared: Wrap {
    fn build_wrap_init<UN, H, R, W>(w: W)
        -> ShapeLift<Shared, Self::Of<UN>, H, R, Self::Of<UN>, H, R>
    where
        UN: Clone + Send + Sync + 'static,
        H:  Clone + Send + Sync + 'static,
        R:  Clone + Send + Sync + 'static,
        Self::Of<UN>: Clone + Send + Sync + 'static,
        W: Fn(&UN, &dyn Fn(&UN) -> H) -> H + Send + Sync + 'static;
    /* ten more build_* methods, one per Stage-2 sugar */
}
```

## Why a type-only marker isn't enough

If `Wrap` were just a type-level dispatcher (`type Of<UN>` and nothing else),
the sugar trait could *reference* `<<Base::Wrap as Wrap>::Of<UN>` in its
return type. But the body needs to **construct** a `ShapeLift` value, and
the construction differs per `(Wrap, Domain)`:

- `Identity` + `Shared`: pass the user's closure straight to
  `Shared::wrap_init_lift::<UN, …>`.
- `SeedWrap` + `Shared`: wrap the user closure in an adapter that peels
  `&SeedNode<UN>` to `&UN` before invoking the user, and passes
  `EntryRoot` straight to the chain's `orig` continuation; then pass the
  adapter to `Shared::wrap_init_lift::<SeedNode<UN>, …>`.
- `Identity` + `Local`: same as the Shared Identity but with `Rc` storage and
  no `Send + Sync`.
- `SeedWrap` + `Local`: same as Shared SeedWrap but `Rc`, no `Send + Sync`.

A single body cannot encode all four.

## The two-level scheme

### Level 1 — type family (`Wrap`)

`Wrap::Of<UN>` is a GAT. Two impls — `Identity::Of<UN> = UN` and
`SeedWrap::Of<UN> = SeedNode<UN>`. This is the type-level dispatcher.

### Level 2 — per-domain build closures (`WrapShared` / `WrapLocal`)

`WrapShared: Wrap` adds eleven `build_*` methods, one per Stage-2 sugar.
Implemented for both `Identity` and `SeedWrap`. The body of each `Identity`
impl is pass-through; each `SeedWrap` impl is a closure adapter that
dispatches `SeedNode::Node(_)` / `SeedNode::EntryRoot`.

`WrapLocal` is the mirror, with `Rc` and no `Send + Sync`. The split is
forced by the `Send + Sync` axis on user closures (`Shared` requires
parallel-safe captures; `Local` must accept non-`Send` captures); see doc 12.

`Identity` impl head from `hylic-pipeline/src/stage2/wrap/shared.rs:153`
(ANCHOR `identity_build_wrap_init`):

```rust
impl WrapShared for Identity {
    fn build_wrap_init<UN, H, R, W>(w: W)
        -> ShapeLift<Shared, UN, H, R, UN, H, R>
    where /* … */ W: Fn(&UN, &dyn Fn(&UN) -> H) -> H + Send + Sync + 'static,
    {
        Shared::wrap_init_lift::<UN, H, R, _>(w)   // pass-through
    }
```

`SeedWrap` impl head from `hylic-pipeline/src/stage2/wrap/shared.rs:294`
(ANCHOR `seedwrap_build_wrap_init`):

```rust
impl WrapShared for SeedWrap {
    fn build_wrap_init<UN, H, R, W>(w: W)
        -> ShapeLift<Shared, SeedNode<UN>, H, R, SeedNode<UN>, H, R>
    where /* … */
    {
        let user = Arc::new(w);
        let lifted = move |ln: &SeedNode<UN>,
                           orig: &dyn Fn(&SeedNode<UN>) -> H| -> H
        {
            match sn_int::inner(ln) {
                SeedNodeInner::Node(n) => {
                    let user = user.clone();
                    user(n, &|inner: &UN| orig(&sn_int::node(inner.clone())))
                }
                SeedNodeInner::EntryRoot => orig(ln),
            }
        };
        Shared::wrap_init_lift::<SeedNode<UN>, H, R, _>(lifted)
    }
```

### Level 3 — sugar trait forwarders

`Stage2SugarsShared<UN, H, R>` is blanket-implemented on every
`Stage2Pipeline<Base, L>` with `Base: Stage2Base`. The body of every sugar
is a one-line forwarder. From `hylic-pipeline/src/sugars/stage2_shared.rs:50`
(ANCHOR `stage2_sugars_wrap_init`):

```rust
fn wrap_init<W>(self, w: W) -> Self::With<ShapeLift<Shared,
    <<Self::Base as Stage2Base>::Wrap as Wrap>::Of<UN>, H, R,
    <<Self::Base as Stage2Base>::Wrap as Wrap>::Of<UN>, H, R>>
where
    <Self::Base as Stage2Base>::Wrap: WrapShared,
    <<Self::Base as Stage2Base>::Wrap as Wrap>::Of<UN>: Clone + Send + Sync + 'static,
    W: Fn(&UN, &dyn Fn(&UN) -> H) -> H + Send + Sync + 'static,
{
    self.then_lift(<<Self::Base as Stage2Base>::Wrap as WrapShared>::build_wrap_init::<UN, H, R, _>(w))
}
```

## The GAT-projection bridging trick

Two positions in the sugar body name the projection
`<<Self::Base as Stage2Base>::Wrap as Wrap>::Of<UN>`:

1. The **return type** of `wrap_init` (the `ShapeLift<Shared, Of<UN>, H, R,
   Of<UN>, H, R>` inside `Self::With<…>`).
2. The **return type of `build_wrap_init`** that the body forwards through.

Both sides reduce identically. **Crucially, they are syntactically the same
projection** — same path, same type arguments — so Rust's solver simply
unifies them. Probe G of `pocs/poc-3-projection-probes/` (see
`KB/archive/pre-housekeeping-2026-04-28/mb_resolver-plans/seed-pipeline-unification/pocs/FINDINGS.md`)
established that two-hop projections in return-type positions reduce
correctly; probe E showed that bridging *two different* projections (sugar
return type vs a helper trait's associated type) inside a default body fails
with E0308. The Phase-4 architectural unlock was to ensure that the
`build_*` methods name the projection identically — no helper-associated-type
indirection.

## EntryRoot defaults — what each sugar does on the synthetic root

The `SeedWrap` impl decides what `EntryRoot` does for each sugar.
Verbatim from `hylic-pipeline/src/stage2/wrap/shared.rs`:

| Sugar | EntryRoot policy | Body location |
|---|---|---|
| `wrap_init` | bypassed; `orig(ln)` runs (yields `entry_heap_fn()`) | `:294` |
| `wrap_accumulate` | uniform — closure runs at every row | `:320` |
| `wrap_finalize` | uniform — closure runs at every row | `:332` |
| `zipmap` | uniform — closure runs at every row | `:343` |
| `map_r_bi` | uniform — closure runs at every row | `:355` |
| `filter_edges` | always admits children (structural fan-out) | `:368` |
| `memoize_by` | uncached (`key None`) — distinct each run | `:388` |
| `map_n_bi` | maps payload-free `EntryRoot` to `EntryRoot::<UN2>` | `:408` |
| `wrap_visit` | bypassed; `orig` recurses normally | `:441` |
| `explain` / `explain_describe` | uniform — closure runs at every row | `:471`, `:484` |

The N-aware sugars (`wrap_init`, `filter_edges`, `memoize_by`, `map_n_bi`,
`wrap_visit`) need explicit `EntryRoot` handling because the user's `&UN`
closure has no payload to peel; the rest are uniform because their closure
signatures don't reference N.

## Why `Stage2SugarsShared`/`Local` are split (and not fused)

The whole `Wrap`-dispatch machinery does not collapse the Shared/Local
trait-twin: there is still a separate `Stage2SugarsShared<UN, H, R>` and
`Stage2SugarsLocal<UN, H, R>`. The user sees the same method names; the
asymmetry is the `Send + Sync` decoration on user closures. See doc 12.

## See also

- [08-seed-node.md](./08-seed-lift-seed-node.md) — SeedNode + EntryRoot
- [09-stage1-stage2-typestate.md](./09-stage1-stage2-typestate.md) — typestate
- [11-stage2-base-run.md](./11-stage2-base-run.md) — same machinery on `.run`
- [12-trait-twin.md](./12-trait-twin.md) — why Shared/Local stay split
- `hylic-docs/book/src/pipeline/wrap_dispatch.md`
- `hylic-docs/book/src/pipeline/sugars.md`
- `hylic-docs/book/src/pipeline/lifted.md`
