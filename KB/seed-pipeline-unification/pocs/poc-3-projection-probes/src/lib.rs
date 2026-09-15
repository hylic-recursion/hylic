//! POC-3: direct probes of GAT projection normalisation.
//!
//! Each `mod probe_*` is a minimal, isolated test of one specific
//! position where `<<X as TraitA>::B as TraitB>::Of<U>` might or
//! might not normalise to a concrete type in modern Rust (1.83+,
//! current solver).
//!
//! No semantic content — just type plumbing. If `cargo build` passes,
//! the probe succeeded. If a probe is expected to fail, it lives in
//! `mod fail_*` with a `compile_fail` doctest.

#![allow(dead_code, clippy::needless_lifetimes)]

// ── Setup: the smallest trait chain that reproduces the shape ──

pub trait Wrap {
    type Of<U>;
}

pub struct Id;
impl Wrap for Id { type Of<U> = U; }

pub struct Seed;
impl Wrap for Seed { type Of<U> = Vec<U>; }

pub trait Base {
    type W: Wrap;
}

pub struct BaseId;
impl Base for BaseId { type W = Id; }

pub struct BaseSeed;
impl Base for BaseSeed { type W = Seed; }

// ── PROBE A: projection in trait-method return type ────────────
//
// Trait declares `fn f<U>() -> <<Self::W as Wrap>::Of<U>>`.
// Impl declares `fn f<U>() -> U` (after projection).
// Does Rust accept this as a matching impl?

mod probe_a_return_type {
    use super::*;

    pub trait Sugar {
        type W: Wrap;
        fn make<U>() -> <Self::W as Wrap>::Of<U>;
    }

    impl Sugar for BaseId {
        type W = Id;
        fn make<U>() -> U {
            // U is concrete here — Identity::Of<U> = U
            // Does Rust accept `U` as matching `<Id as Wrap>::Of<U>`?
            unimplemented!()
        }
    }

    impl Sugar for BaseSeed {
        type W = Seed;
        fn make<U>() -> Vec<U> {
            unimplemented!()
        }
    }
}

// ── PROBE B: projection in trait-method argument type ──────────

mod probe_b_argument_type {
    use super::*;

    pub trait Sugar {
        type W: Wrap;
        fn consume<U>(_x: <Self::W as Wrap>::Of<U>);
    }

    impl Sugar for BaseId {
        type W = Id;
        fn consume<U>(_x: U) {}
    }

    impl Sugar for BaseSeed {
        type W = Seed;
        fn consume<U>(_x: Vec<U>) {}
    }
}

// ── PROBE C: projection in where-clause bound ──────────────────

mod probe_c_where_bound {
    use super::*;

    pub trait Bound: Sized {}
    impl<T> Bound for T {}

    pub trait Sugar {
        type W: Wrap;
        fn check<U>()
        where
            <Self::W as Wrap>::Of<U>: Bound;
    }

    impl Sugar for BaseId {
        type W = Id;
        // The trait bound `<Id::Of<U>>: Bound` reduces to `U: Bound`,
        // which is true for any U via the blanket impl. Do we restate
        // it as `U: Bound`, or as the projection?
        fn check<U>()
        where
            U: Bound,  // tighter — ought to fail E0276
        {}
    }
}

// ── PROBE D: projection in trait HEADER where-clause ───────────

mod probe_d_header_bound {
    use super::*;

    pub trait Bound: Sized {}
    impl<T> Bound for T {}

    pub trait Sugar<U>
    where
        <Self::W as Wrap>::Of<U>: Bound,
    {
        type W: Wrap;
        fn anything();
    }

    impl<U> Sugar<U> for BaseId {
        type W = Id;
        fn anything() {}
    }

    impl<U> Sugar<U> for BaseSeed {
        type W = Seed;
        fn anything() {}
    }
}

// ── PROBE E: projection through Self in default method body ────
//
// The original Phase 4 problem: a default body needs the projection
// to NAME a concrete type. In a generic Self context, can we get
// there?

#[cfg(any())] // disabled — see RESULT note below
mod probe_e_default_body {
    use super::*;

    pub trait Sugar {
        type W: Wrap;

        fn forward<U>() -> <Self::W as Wrap>::Of<U>
        where
            Self: WrapMethods<U>,
        {
            <Self as WrapMethods<U>>::build()
        }
    }

    pub trait WrapMethods<U> {
        type N;
        fn build() -> Self::N;
    }

    // Wire WrapMethods through Wrap's GAT.
    // For BaseId: WrapMethods<U>::N must be Id::Of<U> = U.
    // For BaseSeed: WrapMethods<U>::N must be Seed::Of<U> = Vec<U>.

    impl<U> WrapMethods<U> for BaseId {
        type N = U;
        fn build() -> U { unimplemented!() }
    }

    impl<U> WrapMethods<U> for BaseSeed {
        type N = Vec<U>;
        fn build() -> Vec<U> { unimplemented!() }
    }

    impl Sugar for BaseId  { type W = Id; }
    impl Sugar for BaseSeed { type W = Seed; }
    // RESULT: FAILS with E0308. The solver does not reduce
    // <<Self as Sugar>::W as Wrap>::Of<U> to <Self as WrapMethods<U>>::N
    // even when both should equal U in the BaseId impl. The default
    // body cannot bridge two different associated-type projections
    // even when they are extensionally equal.
}

// ── PROBE F: symmetric projection ──────────────────────────────
//
// What if both sides of the equation use the SAME projection,
// without trying to reduce? Does syntactic equality save us?

mod probe_f_symmetric {
    use super::*;

    pub trait Sugar {
        type W: Wrap;
        fn make<U>() -> <Self::W as Wrap>::Of<U>;
    }

    impl Sugar for BaseId {
        type W = Id;
        // Use the projection on both sides — declared identically.
        fn make<U>() -> <Id as Wrap>::Of<U> {
            unimplemented!()
        }
    }

    impl Sugar for BaseSeed {
        type W = Seed;
        fn make<U>() -> <Seed as Wrap>::Of<U> {
            unimplemented!()
        }
    }
}

// ── PROBE G: projection nested through TWO assoc-type hops ─────
//
// The actual phase-4 shape: <<Self::Base as B>::W as Wrap>::Of<U>.

mod probe_g_two_hop {
    use super::*;

    pub trait Sugar {
        type B: Base;
        fn make<U>() -> <<Self::B as Base>::W as Wrap>::Of<U>;
    }

    pub struct Pipe<B>(std::marker::PhantomData<B>);

    impl<B: Base> Sugar for Pipe<B> {
        type B = B;
        // Body must construct a value of <<B as Base>::W as Wrap>::Of<U>.
        // Without further info on B, we can't construct one.
        // So the body needs SOMETHING to provide a value.
        fn make<U>() -> <<B as Base>::W as Wrap>::Of<U> {
            unimplemented!()
        }
    }
}
