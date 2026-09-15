//! POC-4: WrapShared / WrapLocal subtrait pattern.
//!
//! Validates that the supertrait/subtrait split — Wrap (type-only)
//! + WrapShared (build methods with Send+Sync bounds) + WrapLocal
//! (build methods without) — composes correctly when used by
//! per-domain Stage2Sugars traits.
//!
//! The hairy bit: the sugar trait body projects through TWO assoc-
//! type hops AND through a subtrait. Probe G in POC-3 showed two
//! hops on a single trait reduce; we need to check that adding a
//! subtrait layer preserves that.

#![allow(dead_code, clippy::needless_lifetimes)]

use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub enum SeedNode<N> { EntryRoot, Node(N) }

// ── Wrap (type-only supertrait) ────────────────────────────────

pub trait Wrap: 'static {
    type Of<UN: 'static>: 'static;
}

pub struct Identity;
impl Wrap for Identity { type Of<UN: 'static> = UN; }

pub struct SeedWrap;
impl Wrap for SeedWrap { type Of<UN: 'static> = SeedNode<UN>; }

// ── Per-domain subtraits with build methods ────────────────────
//
// Each adds a `build_wrap_init` carrying the domain's storage and
// closure bounds. Identity's bodies pass through; SeedWrap's bodies
// peel.

pub struct ShapeLift<D, N>(PhantomData<fn() -> (D, N)>);
pub struct Shared;
pub struct Local;

pub trait WrapShared: Wrap {
    fn build_wrap_init<UN, H, W>(w: W) -> ShapeLift<Shared, Self::Of<UN>>
    where
        UN: Clone + Send + Sync + 'static,
        H: Clone + Send + Sync + 'static,
        Self::Of<UN>: Clone + Send + Sync + 'static,
        W: Fn(&UN) -> H + Send + Sync + 'static;
}

pub trait WrapLocal: Wrap {
    fn build_wrap_init<UN, H, W>(w: W) -> ShapeLift<Local, Self::Of<UN>>
    where
        UN: Clone + 'static,
        H: Clone + 'static,
        Self::Of<UN>: Clone + 'static,
        W: Fn(&UN) -> H + 'static;
}

// ── Identity impls ─────────────────────────────────────────────

impl WrapShared for Identity {
    fn build_wrap_init<UN, H, W>(_w: W) -> ShapeLift<Shared, UN>
    where
        UN: Clone + Send + Sync + 'static,
        H: Clone + Send + Sync + 'static,
        W: Fn(&UN) -> H + Send + Sync + 'static,
    {
        // Pass-through stub — in real code this calls
        // Shared::wrap_init_lift::<UN, H, R, _>(w).
        ShapeLift(PhantomData)
    }
}

impl WrapLocal for Identity {
    fn build_wrap_init<UN, H, W>(_w: W) -> ShapeLift<Local, UN>
    where
        UN: Clone + 'static,
        H: Clone + 'static,
        W: Fn(&UN) -> H + 'static,
    {
        ShapeLift(PhantomData)
    }
}

// ── SeedWrap impls ─────────────────────────────────────────────

impl WrapShared for SeedWrap {
    fn build_wrap_init<UN, H, W>(_w: W) -> ShapeLift<Shared, SeedNode<UN>>
    where
        UN: Clone + Send + Sync + 'static,
        H: Clone + Send + Sync + 'static,
        W: Fn(&UN) -> H + Send + Sync + 'static,
    {
        // Real body: wrap user in Arc, build SeedNode-peeling closure
        // adapter, call Shared::wrap_init_lift.
        let _user = Arc::new(_w);
        ShapeLift(PhantomData)
    }
}

impl WrapLocal for SeedWrap {
    fn build_wrap_init<UN, H, W>(_w: W) -> ShapeLift<Local, SeedNode<UN>>
    where
        UN: Clone + 'static,
        H: Clone + 'static,
        W: Fn(&UN) -> H + 'static,
    {
        let _user = Rc::new(_w);
        ShapeLift(PhantomData)
    }
}

// ── Stage2Base ─────────────────────────────────────────────────

pub trait Stage2Base: 'static {
    type W: Wrap;
}
pub struct TreeishBase;
impl Stage2Base for TreeishBase { type W = Identity; }
pub struct SeedBase;
impl Stage2Base for SeedBase { type W = SeedWrap; }

// ── Stage2Pipeline + then_lift ─────────────────────────────────

pub struct Pipe<B: Stage2Base, L>(PhantomData<(B, L)>);
impl<B: Stage2Base, L> Pipe<B, L> {
    pub fn new() -> Self { Pipe(PhantomData) }
    pub fn then_lift<L2>(self, _l: L2) -> Pipe<B, (L, L2)> { Pipe(PhantomData) }
}

// ── Per-domain Stage2Sugars traits ─────────────────────────────
//
// Each forwards through the right WrapShared/WrapLocal subtrait.
// The projection chain is:
//   <<Self::B as Stage2Base>::W as WrapShared>::Of<UN>
// Two assoc-type hops + one subtrait layer.

pub trait Stage2SugarsShared<UN, H>: Sized
where
    UN: Clone + Send + Sync + 'static,
    H: Clone + Send + Sync + 'static,
{
    type B: Stage2Base;

    fn then_lift_proxy<L2>(self, l: L2) -> Self::With<L2>;
    type With<L2>;

    fn wrap_init<W>(self, w: W)
        -> Self::With<ShapeLift<Shared, <<Self::B as Stage2Base>::W as Wrap>::Of<UN>>>
    where
        <Self::B as Stage2Base>::W: WrapShared,
        <<Self::B as Stage2Base>::W as Wrap>::Of<UN>: Clone + Send + Sync + 'static,
        W: Fn(&UN) -> H + Send + Sync + 'static,
    {
        let lift = <<Self::B as Stage2Base>::W as WrapShared>::build_wrap_init::<UN, H, _>(w);
        self.then_lift_proxy(lift)
    }
}

pub trait Stage2SugarsLocal<UN, H>: Sized
where
    UN: Clone + 'static,
    H: Clone + 'static,
{
    type B: Stage2Base;

    fn then_lift_proxy<L2>(self, l: L2) -> Self::With<L2>;
    type With<L2>;

    fn wrap_init<W>(self, w: W)
        -> Self::With<ShapeLift<Local, <<Self::B as Stage2Base>::W as Wrap>::Of<UN>>>
    where
        <Self::B as Stage2Base>::W: WrapLocal,
        <<Self::B as Stage2Base>::W as Wrap>::Of<UN>: Clone + 'static,
        W: Fn(&UN) -> H + 'static,
    {
        let lift = <<Self::B as Stage2Base>::W as WrapLocal>::build_wrap_init::<UN, H, _>(w);
        self.then_lift_proxy(lift)
    }
}

// ── Blanket impls ──────────────────────────────────────────────

impl<B: Stage2Base, L, UN, H> Stage2SugarsShared<UN, H> for Pipe<B, L>
where
    UN: Clone + Send + Sync + 'static,
    H: Clone + Send + Sync + 'static,
{
    type B = B;
    type With<L2> = Pipe<B, (L, L2)>;
    fn then_lift_proxy<L2>(self, l: L2) -> Self::With<L2> { self.then_lift(l) }
}

impl<B: Stage2Base, L, UN, H> Stage2SugarsLocal<UN, H> for Pipe<B, L>
where
    UN: Clone + 'static,
    H: Clone + 'static,
{
    type B = B;
    type With<L2> = Pipe<B, (L, L2)>;
    fn then_lift_proxy<L2>(self, l: L2) -> Self::With<L2> { self.then_lift(l) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_treeish() {
        let p: Pipe<TreeishBase, ()> = Pipe::new();
        let _next = <Pipe<TreeishBase, ()> as Stage2SugarsShared<u64, u64>>::wrap_init(p, |n: &u64| *n);
        // Projection reduces: Identity::Of<u64> = u64.
    }

    #[test]
    fn shared_seed() {
        let p: Pipe<SeedBase, ()> = Pipe::new();
        let _next = <Pipe<SeedBase, ()> as Stage2SugarsShared<u64, u64>>::wrap_init(p, |n: &u64| *n);
        // Projection reduces through TWO hops + WrapShared subtrait:
        // <<SeedBase::W as Wrap>::Of<u64> = SeedNode<u64>.
    }

    #[test]
    fn local_treeish_non_send() {
        // Local closures don't need Send+Sync. A non-Send capture
        // should be accepted.
        let rc_state: Rc<u64> = Rc::new(0);
        let p: Pipe<TreeishBase, ()> = Pipe::new();
        let _next = <Pipe<TreeishBase, ()> as Stage2SugarsLocal<u64, u64>>::wrap_init(
            p,
            move |_n: &u64| *rc_state, // captures Rc — not Send+Sync
        );
        // ↑ This compiles iff WrapLocal::build_wrap_init's bound is
        // genuinely Send+Sync-free.
    }

    #[test]
    fn local_seed_non_send() {
        let rc_state: Rc<u64> = Rc::new(0);
        let p: Pipe<SeedBase, ()> = Pipe::new();
        let _next = <Pipe<SeedBase, ()> as Stage2SugarsLocal<u64, u64>>::wrap_init(
            p,
            move |_n: &u64| *rc_state,
        );
    }
}
