# Design

## The architectural keystone — `Wrap` trait

```rust
// hylic/src/ops/wrap.rs (NEW)

pub trait Wrap {
    type Of<UN: Clone + 'static>: Clone + 'static;

    fn project<UN: Clone + 'static>(w: &Self::Of<UN>) -> Option<&UN>;
    fn wrap   <UN: Clone + 'static>(un: UN) -> Self::Of<UN>;
    fn map    <UN1: Clone + 'static, UN2: Clone + 'static>(
        w: Self::Of<UN1>,
        f: impl FnOnce(UN1) -> UN2,
    ) -> Self::Of<UN2>;
}

pub struct Identity;
impl Wrap for Identity {
    type Of<UN: Clone + 'static> = UN;
    fn project<UN: Clone + 'static>(w: &UN) -> Option<&UN> { Some(w) }
    fn wrap<UN: Clone + 'static>(un: UN) -> UN { un }
    fn map<UN1: Clone + 'static, UN2: Clone + 'static>(w: UN1, f: impl FnOnce(UN1) -> UN2) -> UN2 { f(w) }
}

pub struct SeedWrap;
impl Wrap for SeedWrap {
    type Of<UN: Clone + 'static> = SeedNode<UN>;
    fn project<UN: Clone + 'static>(w: &SeedNode<UN>) -> Option<&UN> { w.as_node() }
    fn wrap<UN: Clone + 'static>(un: UN) -> SeedNode<UN> { SeedNode::node(un) }
    fn map<UN1, UN2>(w: SeedNode<UN1>, f: impl FnOnce(UN1) -> UN2) -> SeedNode<UN2> {
        match w.into_inner() {
            SeedNodeInner::Node(n) => SeedNode::node(f(n)),
            SeedNodeInner::EntryRoot => SeedNode::entry_root(),
        }
    }
}
```

## `SeedNode<N>` (renamed `LiftedNode<N>`)

```rust
// hylic/src/ops/lift/seed_node.rs (renamed from lifted_node.rs)

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct SeedNode<N> { #[doc(hidden)] pub inner: SeedNodeInner<N> }

#[doc(hidden)]
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum SeedNodeInner<N> { EntryRoot, Node(N) }

impl<N> SeedNode<N> {
    #[doc(hidden)] pub fn entry_root() -> Self;
    #[doc(hidden)] pub fn node(n: N) -> Self;
    #[doc(hidden)] pub fn into_inner(self) -> SeedNodeInner<N>;

    pub fn is_entry_root(&self) -> bool;
    pub fn as_node(&self) -> Option<&N>;
    pub fn into_node(self) -> Option<N>;
    pub fn map_node<M, F: FnOnce(&N) -> M>(&self, f: F) -> SeedNode<M>;
}

impl<N: Debug> Debug for SeedNode<N> { /* "<entry-root>" or n's Debug */ }

#[deprecated(note = "renamed to SeedNode")]
pub type LiftedNode<N> = SeedNode<N>;
```

## `Stage2Base` trait

```rust
// hylic-pipeline/src/stage2/base.rs (NEW)

pub trait Stage2Base: TreeishSource + Sized {
    type Wrap: Wrap;
    type UserN: Clone + 'static;
}

impl<D, N, H, R> Stage2Base for TreeishPipeline<D, N, H, R>
where D: Domain<N>, N: Clone + 'static, H: Clone + 'static, R: Clone + 'static,
{ type Wrap = Identity; type UserN = N; }

impl<D, N, Seed, H, R> Stage2Base for SeedPipeline<D, N, Seed, H, R>
where D: ShapeCapable<N>, N: Clone + 'static, Seed: Clone + 'static,
      H: Clone + 'static, R: Clone + 'static,
{ type Wrap = SeedWrap; type UserN = N; }
```

## `Stage2Pipeline<Base, L>`

```rust
// hylic-pipeline/src/stage2/mod.rs (NEW)

pub struct Stage2Pipeline<Base, L = IdentityLift> {
    pub(crate) base:     Base,
    pub(crate) pre_lift: L,
}

#[deprecated(note = "use Stage2Pipeline")]
pub type LiftedPipeline<Base, L = IdentityLift>     = Stage2Pipeline<Base, L>;
#[deprecated(note = "use Stage2Pipeline")]
pub type LiftedSeedPipeline<Base, L = IdentityLift> = Stage2Pipeline<Base, L>;
```

The two aliases keep backward compatibility. The struct is the same; the
chain bound `L: Lift<D, Base::Wrap::Of<UN>, H, R>` is what differs per
Base.

## Stage-1 → Stage-2 transitions

```rust
impl<D, N, H, R> TreeishPipeline<D, N, H, R> {
    pub fn lift(self) -> Stage2Pipeline<Self, IdentityLift>;
}
impl<D, N, Seed, H, R> SeedPipeline<D, N, Seed, H, R>
where D: ShapeCapable<N>,
{
    pub fn lift(self) -> Stage2Pipeline<Self, IdentityLift>;
}
```

Both return `Stage2Pipeline<Self, IdentityLift>`. Behaviorally identical
to today: `IdentityLift` parameterised at the chain's input N (which is
`Base::Wrap::Of<Base::UserN>` = `N` for treeish, `SeedNode<N>` for
seed).

## SeedLift refactor

```rust
// hylic/src/ops/lift/seed_lift.rs (refactored)

pub struct SeedLift<D, N, Seed, H>
where D: ShapeCapable<N>, N: 'static, Seed: 'static, H: 'static,
{
    pub(crate) grow         : <D as Domain<N>>::Grow<Seed, N>,
    pub(crate) entry_seeds  : <D as Domain<()>>::Graph<Seed>,    // per-domain (was Shared-only)
    pub(crate) entry_heap_fn: <D as ShapeCapable<N>>::EntryHeap<H>,
    _m: PhantomData<fn() -> (D, N, Seed, H)>,
}

impl<D, N, Seed, H, R> Lift<D, N, H, R> for SeedLift<D, N, Seed, H>
where D: ShapeCapable<N>,
      N: Clone + 'static, Seed: Clone + 'static,
      H: Clone + 'static, R: Clone + 'static,
{
    type N2   = SeedNode<N>;
    type MapH = H;
    type MapR = R;
    fn apply<T>(&self, treeish, fold, cont) -> T;
}

impl<D, N, Seed, H> SeedLift<D, N, Seed, H>
where D: ShapeCapable<N>, N: 'static, Seed: 'static, H: 'static,
{
    pub fn new(
        grow         : <D as Domain<N>>::Grow<Seed, N>,
        entry_seeds  : <D as Domain<()>>::Graph<Seed>,
        entry_heap_fn: <D as ShapeCapable<N>>::EntryHeap<H>,
    ) -> Self;
}
```

The Lift impl is **the same Lift trait**, no specials. `apply`
substitutes treeish at `EntryRoot` with seed-fan-out and substitutes
`init` at `EntryRoot` with `entry_heap_fn`. `EntryHeapFn` enum and the
hand-rolled domain discriminator are gone.

## `ShapeCapable::EntryHeap<H>` GAT

```rust
// hylic/src/ops/lift/capability.rs (extend)

pub trait ShapeCapable<N: 'static>: Domain<N> {
    /* existing items */

    type EntryHeap<H: 'static>: Clone + 'static;

    fn make_entry_heap<H: 'static>(
        f: impl Fn() -> H + Send + Sync + 'static,
    ) -> Self::EntryHeap<H>;

    fn invoke_entry_heap<H: 'static>(eh: &Self::EntryHeap<H>) -> H;
}
```

Per-domain:
- `Shared::EntryHeap<H> = Arc<dyn Fn() -> H + Send + Sync>`.
- `Local::EntryHeap<H>  = Rc<dyn Fn() -> H>`.
- (Owned has no `ShapeCapable` impl; not relevant.)

## Sugar surface — unified

```rust
// hylic-pipeline/src/sugars/stage2_shared.rs (NEW; replaces lifted_shared.rs)

pub trait Stage2SugarsShared<UN, H, R>:
    Sized
where UN: Clone + Send + Sync + 'static,
      H: Clone + Send + Sync + 'static,
      R: Clone + Send + Sync + 'static,
{
    type Base: Stage2Base<Domain = Shared, H = H, R = R>;
    type With<L2>;

    fn then_lift<L2>(self, l: L2) -> Self::With<L2>
    where L2: Lift<Shared, <Self::Base as Stage2Base>::Wrap::Of<UN>, H, R>;

    fn wrap_init<W>(self, w: W) -> Self::With<ShapeLift<Shared, _, H, R, _, H, R>>
    where W: Fn(&UN, &dyn Fn(&UN) -> H) -> H + Send + Sync + 'static;

    fn wrap_accumulate<W>(self, w: W) -> Self::With<ShapeLift<Shared, _, H, R, _, H, R>>
    where W: Fn(&mut H, &R, &dyn Fn(&mut H, &R)) + Send + Sync + 'static;

    fn wrap_finalize<W>(self, w: W) -> Self::With<ShapeLift<Shared, _, H, R, _, H, R>>
    where W: Fn(&H, &dyn Fn(&H) -> R) -> R + Send + Sync + 'static;

    fn zipmap<X, M>(self, m: M) -> Self::With<ShapeLift<Shared, _, H, R, _, H, (R, X)>>
    where X: Clone + Send + Sync + 'static,
          M: Fn(&R) -> X + Send + Sync + 'static;

    fn map_r_bi<RNew, Fwd, Bwd>(self, fwd: Fwd, bwd: Bwd)
        -> Self::With<ShapeLift<Shared, _, H, R, _, H, RNew>>
    where RNew: Clone + Send + Sync + 'static,
          Fwd: Fn(&R) -> RNew + Send + Sync + 'static,
          Bwd: Fn(&RNew) -> R + Send + Sync + 'static;

    fn filter_edges<P>(self, p: P) -> Self::With<ShapeLift<Shared, _, H, R, _, H, R>>
    where P: Fn(&UN) -> bool + Send + Sync + 'static;

    fn wrap_visit<W>(self, w: W) -> Self::With<ShapeLift<Shared, _, H, R, _, H, R>>
    where W: Fn(&UN, &mut dyn FnMut(&UN), &dyn Fn(&UN, &mut dyn FnMut(&UN)))
         + Send + Sync + 'static;

    fn memoize_by<K, F>(self, key: F) -> Self::With<ShapeLift<Shared, _, H, R, _, H, R>>
    where K: Eq + Hash + Send + Sync + 'static,
          F: Fn(&UN) -> K + Send + Sync + 'static;

    fn map_n_bi<UN2, Co, Contra>(self, co: Co, contra: Contra)
        -> Self::With<ShapeLift<Shared, _, H, R, _, H, R>>
    where UN2: Clone + Send + Sync + 'static,
          Co:     Fn(&UN ) -> UN2 + Send + Sync + Clone + 'static,
          Contra: Fn(&UN2) -> UN  + Send + Sync + Clone + 'static;

    fn explain(self) -> Self::With<ShapeLift<Shared, _, H, R, _,
        ExplainerHeap<<Self::Base as Stage2Base>::Wrap::Of<UN>, H,
                       ExplainerResult<<Self::Base as Stage2Base>::Wrap::Of<UN>, H, R>>,
        ExplainerResult<<Self::Base as Stage2Base>::Wrap::Of<UN>, H, R>>>;

    fn explain_describe<FmtFold, Emit>(self, fmt_ctor: FmtFold, emit: Emit)
        -> Self::With<ShapeLift<Shared, _, H, R, _,
            ExplainerHeap<<Self::Base as Stage2Base>::Wrap::Of<UN>, H, R>, R>>
    where FmtFold: Fn() -> Fold<ExplainerHeap<_, H, R>, String, String>
                   + Send + Sync + 'static,
          Emit: Fn(&str) + Send + Sync + 'static;
}
```

The single blanket impl, dispatching via `Base::Wrap`:

```rust
impl<Base, L, UN, H, R> Stage2SugarsShared<UN, H, R> for Stage2Pipeline<Base, L>
where Base: Stage2Base<Domain = Shared, H = H, R = R, UserN = UN>,
      L: Lift<Shared, <Base::Wrap as Wrap>::Of<UN>, H, R>,
      UN: Clone + Send + Sync + 'static,
      H: Clone + Send + Sync + 'static, R: Clone + Send + Sync + 'static,
{
    type Base = Base;
    type With<L2> = Stage2Pipeline<Base, ComposedLift<L, L2>>;

    fn wrap_init<W>(self, user_w: W) -> Self::With<...>
    where W: Fn(&UN, &dyn Fn(&UN) -> H) -> H + Send + Sync + 'static
    {
        let user = Arc::new(user_w);
        let dispatched = move |cn: &<Base::Wrap as Wrap>::Of<UN>,
                                orig: &dyn Fn(&<Base::Wrap as Wrap>::Of<UN>) -> H| -> H {
            match Base::Wrap::project::<UN>(cn) {
                Some(un) => {
                    let user = user.clone();
                    user(un, &|user_n: &UN| orig(&Base::Wrap::wrap::<UN>(user_n.clone())))
                }
                None => orig(cn),  // Identity wrap: dead branch (project always Some).
                                    // SeedWrap: pass-through for EntryRoot.
            }
        };
        self.then_lift(Shared::wrap_init_lift::<<Base::Wrap as Wrap>::Of<UN>, H, R, _>(dispatched))
    }
    /* … other sugars analogous */
}
```

Mirror for `Stage2SugarsLocal` with Local domain bounds.

## Run methods — per Base

```rust
// On Stage2Pipeline<TreeishPipeline<D, N, H, R>, L>:
impl<D, N, H, R, L> Stage2Pipeline<TreeishPipeline<D, N, H, R>, L>
where D: Domain<N>, /* … */
{
    pub fn run_from_node<E>(&self, exec: &E, root: &L::N2) -> L::MapR
    where E: Executor<L::N2, L::MapR, D, _>;
}

// On Stage2Pipeline<SeedPipeline<Shared, ...>, L>:
impl<N, Seed, H, R, L, CurUN> Stage2Pipeline<SeedPipeline<Shared, N, Seed, H, R>, L>
where Shared: ShapeCapable<N>,
      L: Lift<Shared, SeedNode<N>, H, R, N2 = SeedNode<CurUN>>,
      /* Send+Sync chain */
{
    pub fn run<E>(&self, exec: &E, root_seeds: Edgy<(), Seed>, h₀: H) -> L::MapR;
    pub fn run_from_slice<E>(&self, exec: &E, seeds: &[Seed], h₀: H) -> L::MapR;
}

// Local mirror:
impl<...> Stage2Pipeline<SeedPipeline<Local, N, Seed, H, R>, L> { /* same shape */ }
```

## `SeedExplainerResult` — From conversion

```rust
// hylic/src/prelude/explainer.rs (extend)

pub struct SeedExplainerResult<N: Clone, H: Clone, R: Clone> {
    pub entry_initial_heap: H,
    pub entry_working_heap: H,
    pub orig_result        : R,
    pub roots              : Vec<ExplainerResult<N, H, R>>,
}

impl<N: Clone, H: Clone, R: Clone> From<ExplainerResult<SeedNode<N>, H, R>>
    for SeedExplainerResult<N, H, R>
{
    fn from(r: ExplainerResult<SeedNode<N>, H, R>) -> Self {
        // The body of today's SeedExplainerResult::from_lifted.
    }
}

// SeedExplainerResult::from_lifted — DELETED.
```

## What does NOT exist after refactor

- `LiftedNode<N>` (renamed to `SeedNode<N>`; deprecated alias for one cycle)
- `lifted_node_internal` module (renamed `seed_node_internal` if needed; or removed if accessors are sufficient)
- `EntryHeapFn<D, H>` enum (replaced by `ShapeCapable::EntryHeap<H>` GAT)
- `ConstructFold` trait + impls + `unsafe fn make_fold_unchecked`
- `LiftedPipeline` and `LiftedSeedPipeline` as distinct structs
- `hylic-pipeline/src/lifted/` and `hylic-pipeline/src/lifted_seed/` directories
- `hylic-pipeline/src/sugars/lifted_shared.rs` and `lifted_local.rs`
- `gat_helpers.rs` (no longer needed; chain types are uniform via Wrap)
- `SeedExplainerResult::from_lifted` standalone fn (replaced by From impl)
- `n_φ` sentinel approach (rejected; replaced by SeedNode sum)
- `.upstream()` method (rejected; raw chain-tip is the chain-tip)

## What gets added

- `Wrap` trait with two impls: `Identity` and `SeedWrap`.
- `Stage2Base` trait with two impls: `TreeishPipeline` and `SeedPipeline`.
- `Stage2Pipeline<Base, L>` struct.
- `Stage2SugarsShared`/`Stage2SugarsLocal` trait + blanket impl.
- `SeedNode` type alias + module rename + variant rename.
- `ShapeCapable::EntryHeap<H>` GAT.
- `From<ExplainerResult<SeedNode<N>, H, R>>` impl on `SeedExplainerResult`.

## What stays the same

- `Lift<D, N, H, R>` trait — exactly as today.
- `IdentityLift`, `ComposedLift`, `ShapeLift` — exactly as today.
- `FoldOps`, `TreeOps`, `Executor` — exactly as today.
- `Domain`, `Shared`, `Local`, `Owned` — exactly as today (plus the
  `EntryHeap` GAT addition).
- `SeedPipeline`, `TreeishPipeline` Stage-1 surfaces — exactly as today.
- `OwnedPipeline` — exactly as today.
- All Stage-1 sugars (`reshape`-based) — exactly as today.
- Executor variants (`Fused`, `Funnel`, `ParLazy`) — only ParLazy
  changes (its lift impl no longer uses `unsafe` `ConstructFold`).
