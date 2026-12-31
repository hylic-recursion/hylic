//! `φ : N × [Out] → Out`, what a tree comes to.

use std::rc::Rc;
use std::sync::Arc;

// ANCHOR: algebra_trait
/// `φ : N × [Out] → Out`, one child at a time:
/// `φ(n, rs) = finalize(foldl accumulate (init n) rs)`.
pub trait Algebra<N> {
    /// What a node holds until its last child is in.
    type Heap;
    /// What a node comes to.
    type Out;

    /// The heap of a node before any child.
    fn init(&self, node: &N) -> Self::Heap;
    /// Takes in the next child, in order.
    fn accumulate(&self, heap: &mut Self::Heap, result: Self::Out);
    /// Closes the heap.
    fn finalize(&self, heap: Self::Heap) -> Self::Out;
}
// ANCHOR_END: algebra_trait

/// An algebra with a name. It is one itself.
pub type SharedFold<N, H, R> = Arc<dyn Algebra<N, Heap = H, Out = R> + Send + Sync>;

macro_rules! through_pointer {
    ($([$($lt:lifetime)?] $pointer:ty),*) => { $(
        impl<$($lt,)? N, T: Algebra<N> + ?Sized> Algebra<N> for $pointer {
            type Heap = T::Heap;
            type Out = T::Out;
            fn init(&self, node: &N) -> T::Heap {
                (**self).init(node)
            }
            fn accumulate(&self, heap: &mut T::Heap, result: T::Out) {
                (**self).accumulate(heap, result)
            }
            fn finalize(&self, heap: T::Heap) -> T::Out {
                (**self).finalize(heap)
            }
        }
    )* };
}
through_pointer!(['a] &'a T, [] Arc<T>, [] Rc<T>, [] Box<T>);

/// φ from its three steps. The steps are the algebra already; this gives
/// their closures a type to go by.
pub fn fold<N, H, R, I, A, F>(init: I, accumulate: A, finalize: F) -> (I, A, F)
where
    I: Fn(&N) -> H,
    A: Fn(&mut H, R),
    F: Fn(H) -> R,
{
    (init, accumulate, finalize)
}

// ANCHOR: steps
/// `(init, accumulate, finalize)`
impl<N, H, R, I, A, F> Algebra<N> for (I, A, F)
where
    I: Fn(&N) -> H,
    A: Fn(&mut H, R),
    F: Fn(H) -> R,
{
    type Heap = H;
    type Out = R;
    fn init(&self, node: &N) -> H {
        (self.0)(node)
    }
    fn accumulate(&self, heap: &mut H, result: R) {
        (self.1)(heap, result)
    }
    fn finalize(&self, heap: H) -> R {
        (self.2)(heap)
    }
}
// ANCHOR_END: steps
