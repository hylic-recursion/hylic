//! A run may start above the roots, where there is no node. Each side says
//! what it does there.

use super::*;
use crate::algebra::Fold;
use crate::coalgebra::{InMemory, Listing, Visiting};
use std::rc::Rc;
use std::sync::Arc;

// ANCHOR: enter
/// `E → [N]`, the roots of an entry.
pub trait EnterCoalgebra<N, E: ?Sized>: Coalgebra<N> {
    /// Hands each root to `f`, in order.
    fn enter(&self, entry: &E, f: &mut dyn FnMut(N));
}

/// `H → Heap`, the entry's own heap.
pub trait EnterAlgebra<N, H>: Algebra<N> {
    /// Takes the place of `init`.
    fn enter(&self, heap: H) -> Self::Heap;
}
// ANCHOR_END: enter

macro_rules! through_pointer {
    ($([$($lt:lifetime)?] $pointer:ty),*) => { $(
        impl<$($lt,)? N, E: ?Sized, T: EnterCoalgebra<N, E> + ?Sized> EnterCoalgebra<N, E> for $pointer {
            fn enter(&self, entry: &E, f: &mut dyn FnMut(N)) {
                (**self).enter(entry, f)
            }
        }
        impl<$($lt,)? N, H, T: EnterAlgebra<N, H> + ?Sized> EnterAlgebra<N, H> for $pointer {
            fn enter(&self, heap: H) -> T::Heap {
                (**self).enter(heap)
            }
        }
    )* };
}
through_pointer!(['a] &'a T, [] Arc<T>, [] Rc<T>, [] Box<T>);

// ── Where a chain begins ──

macro_rules! roots_are_nodes {
    ([$($gen:tt)*] $of:ty) => {
        impl<N: Clone, $($gen)*> EnterCoalgebra<N, [N]> for $of
        where
            $of: Coalgebra<N>,
        {
            fn enter(&self, roots: &[N], f: &mut dyn FnMut(N)) {
                roots.iter().cloned().for_each(f)
            }
        }
    };
}
roots_are_nodes!([F] Visiting<F>);
roots_are_nodes!([F, I] Listing<F, I>);
roots_are_nodes!([F] InMemory<F>);
roots_are_nodes!([] dyn Coalgebra<N> + Send + Sync);

impl<N, S: Clone, D: Fn(&N, &mut dyn FnMut(S)), F: Fn(S) -> N> EnterCoalgebra<N, [S]> for Grown<D, F, S> {
    fn enter(&self, seeds: &[S], f: &mut dyn FnMut(N)) {
        seeds.iter().cloned().for_each(|s| f((self.grow)(s)))
    }
}

impl<N, H, R, I, A, F> EnterAlgebra<N, H> for Fold<I, A, F, H, R>
where
    I: Fn(&N) -> H,
    A: Fn(&mut H, R),
    F: Fn(H) -> R,
{
    fn enter(&self, heap: H) -> H {
        heap
    }
}

impl<N, H, R> EnterAlgebra<N, H> for dyn Algebra<N, Heap = H, Out = R> + Send + Sync {
    fn enter(&self, heap: H) -> H {
        heap
    }
}

// ── Lifts ──

impl<N, E: ?Sized, G: EnterCoalgebra<N, E>, P: Fn(&N) -> bool> EnterCoalgebra<N, E> for Filter<G, P> {
    fn enter(&self, entry: &E, f: &mut dyn FnMut(N)) {
        self.0.enter(entry, &mut self.kept(f))
    }
}

impl<N, E: ?Sized, G: EnterCoalgebra<N, E>, W> EnterCoalgebra<N, E> for WrapVisit<G, W>
where
    Self: Coalgebra<N>,
{
    fn enter(&self, entry: &E, f: &mut dyn FnMut(N)) {
        self.0.enter(entry, f)
    }
}

impl<N, E: ?Sized, G: EnterCoalgebra<N, E>, K, F> EnterCoalgebra<N, E> for Memoized<G, F, K, N>
where
    Self: Coalgebra<N>,
{
    fn enter(&self, entry: &E, f: &mut dyn FnMut(N)) {
        self.graph.enter(entry, f)
    }
}

impl<N, M, E: ?Sized, G: EnterCoalgebra<N, E>, F: Fn(N) -> M, B: Fn(&M) -> N> EnterCoalgebra<M, E>
    for MapN<G, F, B, N>
{
    fn enter(&self, entry: &E, f: &mut dyn FnMut(M)) {
        self.0.enter(entry, &mut |n| f((self.1)(n)))
    }
}

macro_rules! same_heap {
    ($([$($gen:tt)*] $lift:ty),*) => { $(
        impl<N, H, A: EnterAlgebra<N, H>, $($gen)*> EnterAlgebra<N, H> for $lift
        where
            $lift: Algebra<N, Heap = A::Heap>,
        {
            fn enter(&self, heap: H) -> A::Heap {
                self.0.enter(heap)
            }
        }
    )* };
}
same_heap!([W] WrapInit<A, W>, [W] WrapAccumulate<A, W>, [W] WrapFinalize<A, W>, [F, X] ZipMap<A, F, X>, [F, B, R] Iso<A, F, B, R>);

impl<N, M, H, A: EnterAlgebra<N, H>, F: Fn(&M) -> N> EnterAlgebra<M, H> for ContramapN<A, F, N> {
    fn enter(&self, heap: H) -> A::Heap {
        self.0.enter(heap)
    }
}

impl<N, H, K, A: EnterAlgebra<N, H>, B: EnterAlgebra<N, K>> EnterAlgebra<N, (H, K)> for Zip<A, B> {
    fn enter(&self, (heap, other): (H, K)) -> Self::Heap {
        (self.0.enter(heap), self.1.enter(other))
    }
}

impl<N, H, A: EnterAlgebra<N, H>> EnterAlgebra<N, H> for Explain<A>
where
    N: Clone,
    A::Heap: Clone,
    A::Out: Clone,
{
    fn enter(&self, heap: H) -> Self::Heap {
        Trace::new(None, self.0.enter(heap))
    }
}

impl<N, H, A: EnterAlgebra<N, H>, F> EnterAlgebra<N, H> for Describe<A, F>
where
    Self: Algebra<N, Heap = Trace<N, A::Heap, A::Out>>,
    A::Heap: Clone,
{
    fn enter(&self, heap: H) -> Self::Heap {
        Trace::new(None, self.0.enter(heap))
    }
}
