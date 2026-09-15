//! POC-1: Wrap-as-dispatcher.
//!
//! Architectural test: does it work to put the lift-construction
//! methods directly on `Wrap`, and have the sugar trait's default
//! body call them via the same projection used in the return type?
//!
//! Concretely we model the actual hylic shape, minified:
//!
//! ```text
//!   Wrap          -- trait with type Of<UN> + lift-builder methods
//!   Identity      -- impl Wrap; Of<UN> = UN          (treeish-rooted)
//!   SeedW         -- impl Wrap; Of<UN> = SeedNode<UN> (seed-rooted)
//!
//!   Stage2Base    -- a Stage-1 base; carries Wrap selection
//!   TreeishBase   -- impl Stage2Base; W = Identity
//!   SeedBase      -- impl Stage2Base; W = SeedW
//!
//!   ShapeLift<N>  -- a fake lift carrying its node type
//!   Stage2Pipe<B,L> -- chain over a Stage2Base
//!
//!   Stage2Sugars  -- one trait, one body per sugar, blanket-impl on
//!                    Stage2Pipe<B, L> for any B: Stage2Base.
//!                    Body forwards through Wrap::build_*.
//! ```
//!
//! If this compiles AND a downstream call site picks the right impl
//! AND produces a value of the right type, the architecture works.

#![allow(dead_code, clippy::needless_lifetimes)]

use std::marker::PhantomData;

// ── SeedNode<N> minified ───────────────────────────────────────

#[derive(Clone, Debug)]
pub enum SeedNode<N> {
    EntryRoot,
    Node(N),
}

// ── Wrap trait + impls (the dispatch backbone) ─────────────────

pub trait Wrap: 'static {
    type Of<UN: 'static>: 'static;

    /// Build a `wrap_init`-style lift, dispatching closure-adaptation
    /// per-impl. The trait's return type is the projection; each impl
    /// returns the concrete reduction.
    fn build_wrap_init<UN, H, W>(w: W) -> ShapeLift<Self::Of<UN>, H>
    where
        UN: Clone + 'static,
        H: Clone + 'static,
        W: Fn(&UN) -> H + 'static;

    /// N-free sugar: body identical for every Wrap (no peel).
    fn build_zipmap<N, H, R, M>(m: M) -> ShapeLift<N, (R, R)>
    where
        N: 'static,
        H: 'static,
        R: 'static,
        M: Fn(&R) -> R + 'static,
    {
        // Default body — no dispatch needed for N-free.
        ShapeLift { _m: PhantomData, _make_h: Box::new(|_| unimplemented!()) }
    }
}

pub struct Identity;
pub struct SeedW;

impl Wrap for Identity {
    type Of<UN: 'static> = UN;

    fn build_wrap_init<UN, H, W>(w: W) -> ShapeLift<UN, H>
    where
        UN: Clone + 'static,
        H: Clone + 'static,
        W: Fn(&UN) -> H + 'static,
    {
        ShapeLift {
            _m: PhantomData,
            _make_h: Box::new(move |n| w(n)),
        }
    }
}

impl Wrap for SeedW {
    type Of<UN: 'static> = SeedNode<UN>;

    fn build_wrap_init<UN, H, W>(w: W) -> ShapeLift<SeedNode<UN>, H>
    where
        UN: Clone + 'static,
        H: Clone + 'static,
        W: Fn(&UN) -> H + 'static,
    {
        // The actual closure-adapter. In the real codebase this peels
        // SeedNode::Node(un) and forwards to `w`; here just plumbing.
        ShapeLift {
            _m: PhantomData,
            _make_h: Box::new(move |n| match n {
                SeedNode::Node(un) => w(un),
                SeedNode::EntryRoot => unimplemented!("entry uses orig"),
            }),
        }
    }
}

// ── Minimal lift / pipeline plumbing ───────────────────────────

pub struct ShapeLift<N: 'static, H: 'static> {
    _m: PhantomData<fn(N) -> H>,
    _make_h: Box<dyn Fn(&N) -> H>,
}

pub trait Lift: 'static {
    type N: 'static;
}

impl<N: 'static, H: 'static> Lift for ShapeLift<N, H> {
    type N = N;
}

pub struct Identity_Lift<N: 'static>(PhantomData<fn() -> N>);
impl<N: 'static> Lift for Identity_Lift<N> { type N = N; }

pub struct ComposedLift<L1, L2>(PhantomData<(L1, L2)>);
impl<L1: Lift, L2: Lift> Lift for ComposedLift<L1, L2> { type N = L2::N; }
impl<L1, L2> ComposedLift<L1, L2> {
    pub fn compose(_a: L1, _b: L2) -> Self { ComposedLift(PhantomData) }
}

// ── Stage2Base + its impls ─────────────────────────────────────

pub trait Stage2Base: 'static {
    type W: Wrap;
    type N: 'static;
}

pub struct TreeishBase<N: 'static>(PhantomData<fn() -> N>);
impl<N: 'static> Stage2Base for TreeishBase<N> {
    type W = Identity;
    type N = N;
}

pub struct SeedBase<N: 'static>(PhantomData<fn() -> N>);
impl<N: 'static> Stage2Base for SeedBase<N> {
    type W = SeedW;
    type N = N;
}

// ── The pipeline struct ────────────────────────────────────────

pub struct Stage2Pipe<B, L = Identity_Lift<<B as Stage2Base>::N>>
where
    B: Stage2Base,
{
    _b: PhantomData<B>,
    _l: PhantomData<L>,
}

impl<B: Stage2Base, L> Stage2Pipe<B, L> {
    pub fn new() -> Self {
        Stage2Pipe { _b: PhantomData, _l: PhantomData }
    }

    /// Unconstrained `then_lift` — pure construction, like the real one.
    pub fn then_lift<L2>(self, _l: L2) -> Stage2Pipe<B, ComposedLift<L, L2>> {
        Stage2Pipe { _b: PhantomData, _l: PhantomData }
    }
}

// ── Stage2Sugars — the single canonical trait ──────────────────
//
// Body forwards through Wrap::build_*. The projection
// <<B::W as Wrap>::Of<UN>> appears uniformly: in the lift-builder's
// return type AND in our sugar's With-type construction. Same
// syntactic projection on both sides.

pub trait Stage2Sugars<UN: Clone + 'static, H: Clone + 'static>: Sized {
    type B: Stage2Base;
    type With<L2>;

    fn then_lift_proxy<L2>(self, l: L2) -> Self::With<L2>;

    /// Default body: build via Wrap, forward via then_lift.
    fn wrap_init<W>(self, w: W) -> Self::With<ShapeLift<<<Self::B as Stage2Base>::W as Wrap>::Of<UN>, H>>
    where
        W: Fn(&UN) -> H + 'static,
    {
        let lift = <<Self::B as Stage2Base>::W as Wrap>::build_wrap_init::<UN, H, _>(w);
        self.then_lift_proxy(lift)
    }
}

// ── Blanket impl ───────────────────────────────────────────────

impl<B: Stage2Base, L, UN: Clone + 'static, H: Clone + 'static>
    Stage2Sugars<UN, H> for Stage2Pipe<B, L>
{
    type B = B;
    type With<L2> = Stage2Pipe<B, ComposedLift<L, L2>>;

    fn then_lift_proxy<L2>(self, l: L2) -> Self::With<L2> {
        self.then_lift(l)
    }
}

// ── Call sites ─────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn treeish_rooted_call_site() {
        let pipe: Stage2Pipe<TreeishBase<u64>, Identity_Lift<u64>> =
            Stage2Pipe::new();
        // User closure over &u64 (the underlying N).
        // For TreeishBase, Wrap::Of<u64> = u64, so the chain N stays u64.
        let _next = pipe.wrap_init(|n: &u64| *n);
        // _next has type:
        //   Stage2Pipe<TreeishBase<u64>,
        //     ComposedLift<Identity_Lift<u64>, ShapeLift<u64, u64>>>
        // ↑ projection reduced — chain N is `u64`, not <Identity::Of<u64>>.
    }

    #[test]
    fn seed_rooted_call_site() {
        let pipe: Stage2Pipe<SeedBase<u64>, Identity_Lift<u64>> =
            Stage2Pipe::new();
        // User closure over &u64 (the user-facing N).
        // For SeedBase, Wrap::Of<u64> = SeedNode<u64>; the dispatch
        // builds a SeedNode<u64>-typed ShapeLift.
        let _next = pipe.wrap_init(|n: &u64| *n);
        // _next has type:
        //   Stage2Pipe<SeedBase<u64>,
        //     ComposedLift<Identity_Lift<u64>, ShapeLift<SeedNode<u64>, u64>>>
        // ↑ projection reduced through TWO hops to `SeedNode<u64>`.
    }

    /// Static type witness — the chain N really is the projected value.
    #[test]
    fn chain_n_witnesses() {
        fn assert_n<L: Lift, N: 'static>() where L::N: SameAs<N> {}

        // Treeish-rooted: chain N after wrap_init is u64.
        type T1 = ComposedLift<Identity_Lift<u64>, ShapeLift<u64, u64>>;
        assert_n::<T1, u64>();

        // Seed-rooted: chain N after wrap_init is SeedNode<u64>.
        type T2 = ComposedLift<Identity_Lift<u64>, ShapeLift<SeedNode<u64>, u64>>;
        assert_n::<T2, SeedNode<u64>>();
    }

    /// Type-equality witness via subtyping.
    pub trait SameAs<T> {}
    impl<T> SameAs<T> for T {}

    /// The hard case: sugar after sugar. The blanket impl handles
    /// arbitrary chain L; the second wrap_init wraps the projection-
    /// based ShapeLift from the first.
    #[test]
    fn chained_sugars_compose() {
        let pipe: Stage2Pipe<SeedBase<u64>, Identity_Lift<u64>> =
            Stage2Pipe::new();
        let _next = pipe
            .wrap_init(|n: &u64| *n)        // chain: …, ShapeLift<SeedNode<u64>, u64>
            .wrap_init(|n: &u64| *n + 1);   // chain extended again

        // The user wrote `&u64` both times. Internally each call
        // dispatched to SeedW::build_wrap_init, peeling SeedNode.
        // The chain's stored type at the tip records both lifts.
    }

    /// Treeish + multi-step composition.
    #[test]
    fn treeish_chained() {
        let pipe: Stage2Pipe<TreeishBase<u64>, Identity_Lift<u64>> =
            Stage2Pipe::new();
        let _next = pipe
            .wrap_init(|n: &u64| *n)
            .wrap_init(|n: &u64| *n + 1);
    }
}
