use crate::fold;
use crate::hylo::EnterAlgebra;
use either::Either;
use std::iter::Flatten;

/// How many nodes there are.
pub fn count<N>() -> impl EnterAlgebra<N, usize, Heap = usize, Out = usize> {
    fold(|_: &N| 1, |n: &mut usize, r: usize| *n += r, |n| n)
}

/// How many nodes lie on the longest way down.
pub fn depth<N>() -> impl EnterAlgebra<N, usize, Heap = usize, Out = usize> {
    fold(|_: &N| 1, |n: &mut usize, r: usize| *n = (*n).max(r + 1), |n| n)
}

/// A node with the results of its children.
#[derive(Clone, Debug)]
pub struct VecHeap<N, R> {
    /// The node.
    pub node: N,
    /// In order.
    pub childresults: Vec<R>,
}

impl<N, R> VecHeap<N, R> {
    /// Before any child.
    pub fn new(node: N) -> Self {
        VecHeap {
            node,
            childresults: Vec::new(),
        }
    }
}

/// φ in one step, from a node and all its results.
pub fn vec_fold<N: Clone, R>(
    f: impl Fn(VecHeap<N, R>) -> R,
) -> impl EnterAlgebra<N, VecHeap<N, R>, Heap = VecHeap<N, R>, Out = R> {
    fold(
        |n: &N| VecHeap::new(n.clone()),
        |h: &mut VecHeap<N, R>, r: R| h.childresults.push(r),
        f,
    )
}

/// The seeds of a node that may be an error, which has none.
pub fn seeds_for_fallible<V, E, I: IntoIterator>(
    seeds: impl Fn(&V) -> I,
) -> impl Fn(&Either<E, V>) -> Flatten<std::option::IntoIter<I>> {
    move |node| node.as_ref().right().map(&seeds).into_iter().flatten()
}
