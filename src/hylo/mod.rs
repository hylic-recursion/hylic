//! A coalgebra and an algebra over the same nodes, and what maps such pairs
//! to others.

mod algebras;
mod coalgebras;
mod entry;
mod path;
mod trace;

pub use algebras::{ContramapN, Iso, WrapAccumulate, WrapFinalize, WrapInit, Zip, ZipMap};
pub use coalgebras::{Filter, Grown, MapN, Memoized, WrapVisit, grown, grown_visit};
pub use entry::{EnterAlgebra, EnterCoalgebra};
pub use path::{Path, Paths};
pub use trace::{Describe, Explain, Explained, Step, Trace};

use crate::exec::Executor;
use crate::{Algebra, Coalgebra, IntoCoalgebra};
use std::hash::Hash;
use std::marker::PhantomData;

// ANCHOR: hylo_struct
/// (ψ, φ) over `N`.
#[must_use]
pub struct Hylo<N, G, A> {
    /// ψ
    pub graph: G,
    /// φ
    pub algebra: A,
    _node: PhantomData<fn(&N)>,
}
// ANCHOR_END: hylo_struct

/// Pairs ψ and φ. ψ can be a function, and φ the triple of its steps.
pub fn hylo<N, Form, G: IntoCoalgebra<N, Form>, A: Algebra<N>>(graph: G, algebra: A) -> Hylo<N, G::Coalgebra, A> {
    pair(graph.into_coalgebra(), algebra)
}

fn pair<N, G, A>(graph: G, algebra: A) -> Hylo<N, G, A> {
    Hylo {
        graph,
        algebra,
        _node: PhantomData,
    }
}

// ANCHOR: lift_trait
/// (ψ, φ) ↦ (ψ′, φ′). Every function from one [`Hylo`] to another is a lift.
pub trait Lift<H> {
    /// The pair it makes.
    type To;
    /// Applies the lift.
    fn lift(self, from: H) -> Self::To;
}

impl<H, T, F: FnOnce(H) -> T> Lift<H> for F {
    type To = T;
    fn lift(self, from: H) -> T {
        self(from)
    }
}
// ANCHOR_END: lift_trait

impl<N, G: Coalgebra<N>, A: Algebra<N>> Hylo<N, G, A> {
    /// Runs from one node.
    pub fn run(&self, exec: &impl Executor<N, G, A>, root: N) -> A::Out {
        exec.run(&self.graph, &self.algebra, root)
    }

    // ANCHOR: run_from
    /// Runs from an entry: its roots come from ψ, its heap from `heap`.
    pub fn run_from<E: ?Sized, H>(&self, exec: &impl Executor<N, G, A>, entry: &E, heap: H) -> A::Out
    where
        G: EnterCoalgebra<N, E>,
        A: EnterAlgebra<N, H>,
    {
        let (graph, algebra) = (&self.graph, &self.algebra);
        exec.forest(graph, algebra, algebra.enter(heap), &mut |f| graph.enter(entry, f))
    }
    // ANCHOR_END: run_from

    /// The same pair, borrowed: the lifts of a copy leave `self` as it is.
    pub fn by_ref(&self) -> Hylo<N, &G, &A> {
        pair(&self.graph, &self.algebra)
    }

    /// Applies any lift.
    pub fn lift<L: Lift<Self>>(self, lift: L) -> L::To {
        lift.lift(self)
    }

    /// `w` runs in place of `init` and may call it.
    pub fn wrap_init<W>(self, w: W) -> Hylo<N, G, WrapInit<A, W>>
    where
        W: Fn(&N, &dyn Fn(&N) -> A::Heap) -> A::Heap,
    {
        pair(self.graph, WrapInit(self.algebra, w))
    }

    /// `w` runs in place of `accumulate` and may call it.
    pub fn wrap_accumulate<W>(self, w: W) -> Hylo<N, G, WrapAccumulate<A, W>>
    where
        W: Fn(&mut A::Heap, A::Out, &dyn Fn(&mut A::Heap, A::Out)),
    {
        pair(self.graph, WrapAccumulate(self.algebra, w))
    }

    /// `w` runs in place of `finalize` and may call it.
    pub fn wrap_finalize<W>(self, w: W) -> Hylo<N, G, WrapFinalize<A, W>>
    where
        W: Fn(A::Heap, &dyn Fn(A::Heap) -> A::Out) -> A::Out,
    {
        pair(self.graph, WrapFinalize(self.algebra, w))
    }

    /// Beside each result, what `f` makes of it. `fst ∘ h′ = h`.
    pub fn zipmap<X, F: Fn(&A::Out) -> X>(self, f: F) -> Hylo<N, G, ZipMap<A, F, X>> {
        pair(self.graph, ZipMap(self.algebra, f, PhantomData))
    }

    /// Results in another form. `h′ = to ∘ h`, where `from ∘ to = id`.
    pub fn iso<R, F: Fn(A::Out) -> R, B: Fn(R) -> A::Out>(self, to: F, from: B) -> Hylo<N, G, Iso<A, F, B, R>> {
        pair(self.graph, Iso(self.algebra, to, from, PhantomData))
    }

    /// Two algebras in one pass. `h⟨φ, χ⟩ = ⟨hφ, hχ⟩`.
    pub fn zip<B: Algebra<N>>(self, other: B) -> Hylo<N, G, Zip<A, B>> {
        pair(self.graph, Zip(self.algebra, other))
    }

    /// Drops the children that `keep` refuses, with all beneath them.
    pub fn filter<P: Fn(&N) -> bool>(self, keep: P) -> Hylo<N, Filter<G, P>, A> {
        pair(Filter(self.graph, keep), self.algebra)
    }

    /// `w` runs in place of `visit` and may call it.
    pub fn wrap_visit<W>(self, w: W) -> Hylo<N, WrapVisit<G, W>, A>
    where
        W: Fn(&N, &mut dyn FnMut(N), &dyn Fn(&N, &mut dyn FnMut(N))),
    {
        pair(WrapVisit(self.graph, w), self.algebra)
    }

    /// Visits each key once and keeps its children, for as long as this pair
    /// lives. `h′ = h`, where equal keys have equal children.
    pub fn memoize_by<K: Eq + Hash, F: Fn(&N) -> K>(self, key: F) -> Hylo<N, Memoized<G, F, K, N>, A>
    where
        N: Clone,
    {
        pair(Memoized::new(self.graph, key), self.algebra)
    }

    /// The same tree over other nodes. `h′ ∘ to = h`, where `from ∘ to = id`.
    #[allow(clippy::type_complexity)]
    pub fn map_n<M, F, B>(self, to: F, from: B) -> Hylo<M, MapN<G, F, B, N>, ContramapN<A, B, N>>
    where
        F: Fn(N) -> M,
        B: Fn(&M) -> N + Clone,
    {
        pair(
            MapN(self.graph, to, from.clone(), PhantomData),
            ContramapN(self.algebra, from, PhantomData),
        )
    }

    /// Each result with all that led to it. `out ∘ h′ = h`.
    pub fn explain(self) -> Hylo<N, G, Explain<A>>
    where
        N: Clone,
        A::Heap: Clone,
        A::Out: Clone,
    {
        pair(self.graph, Explain(self.algebra))
    }

    /// Shows `emit` each node as it closes. `h′ = h`.
    pub fn describe<F: Fn(&Trace<N, A::Heap, A::Out>)>(self, emit: F) -> Hylo<N, G, Describe<A, F>>
    where
        N: Clone,
        A::Heap: Clone,
        A::Out: Clone,
    {
        pair(self.graph, Describe(self.algebra, emit))
    }
}
