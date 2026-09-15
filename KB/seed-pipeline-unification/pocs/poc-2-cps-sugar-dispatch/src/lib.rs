//! POC-2: CPS-style sugar dispatch (comparison with POC-1).
//!
//! POC-1 showed that direct return-type projection works. This POC
//! sketches the CPS alternative for the same problem: sugar methods
//! take a continuation, the projection only appears inside the
//! continuation's argument.
//!
//! The point of this POC is to document the ergonomic delta. CPS at
//! the sugar layer does compile, but the user's call site becomes
//! deeply nested. POC-1's direct architecture is preferable on every
//! axis except possibly compile-error diagnostics.

#![allow(dead_code, clippy::needless_lifetimes)]

use std::marker::PhantomData;

#[derive(Clone, Debug)]
pub enum SeedNode<N> { EntryRoot, Node(N) }

pub trait Wrap: 'static {
    type Of<UN: 'static>: 'static;
}
pub struct Identity;
impl Wrap for Identity { type Of<UN: 'static> = UN; }
pub struct SeedW;
impl Wrap for SeedW { type Of<UN: 'static> = SeedNode<UN>; }

pub trait Stage2Base: 'static {
    type W: Wrap;
}
pub struct TreeishBase;
impl Stage2Base for TreeishBase { type W = Identity; }
pub struct SeedBase;
impl Stage2Base for SeedBase { type W = SeedW; }

pub struct Pipe<B, L>(PhantomData<(B, L)>);

impl<B: Stage2Base, L: 'static> Pipe<B, L> {
    pub fn new() -> Self { Pipe(PhantomData) }

    /// CPS sugar: instead of returning the new pipeline, hand it to
    /// the caller's continuation. The new chain type appears only as
    /// the continuation's argument; the caller never names it.
    pub fn wrap_init_cps<UN, H, W, Cont, T>(self, _w: W, cont: Cont) -> T
    where
        UN: Clone + 'static,
        H: Clone + 'static,
        W: Fn(&UN) -> H + 'static,
        Cont: FnOnce(Pipe<B, ChainAfter<L, UN, H, B::W>>) -> T,
    {
        cont(Pipe(PhantomData))
    }
}

/// The new chain type after a wrap_init. Type-level only.
pub struct ChainAfter<L, UN, H, W>(PhantomData<(L, UN, H, W)>);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cps_chains_but_nests() {
        let pipe: Pipe<SeedBase, ()> = Pipe::new();
        // CPS call: every step nests a continuation.
        let _r: i32 = pipe.wrap_init_cps::<u64, u64, _, _, _>(
            |n: &u64| *n,
            |p1| {
                p1.wrap_init_cps::<u64, u64, _, _, _>(
                    |n: &u64| *n + 1,
                    |_p2| 42,
                )
            },
        );
        // Nested closures grow N levels deep for N sugar calls.
        // Diagnostics surface from the innermost continuation outward.
    }

    /// What the user wants instead — direct fluent chain (POC-1 form).
    #[test]
    fn direct_form_for_comparison() {
        // pipe.wrap_init(...).wrap_init(...).run(...)
        // POC-1 shows this works without CPS; this POC demonstrates the
        // alternative is uglier with no advantage.
    }
}
