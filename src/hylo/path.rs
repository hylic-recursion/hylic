use super::{Hylo, hylo};
use crate::{Algebra, Coalgebra};
use std::sync::Arc;

/// A node with the way to it from the root.
#[derive(Debug)]
pub struct Path<N>(Arc<Placed<N>>);

#[derive(Debug)]
struct Placed<N> {
    node: N,
    from: Option<(Path<N>, usize)>,
}

impl<N> Clone for Path<N> {
    fn clone(&self) -> Self {
        Path(self.0.clone())
    }
}

impl<N> Path<N> {
    /// The path of a root.
    pub fn root(node: N) -> Self {
        Path(Arc::new(Placed { node, from: None }))
    }

    /// The node at its end.
    pub fn node(&self) -> &N {
        &self.0.node
    }

    /// The parent's path, and which of its children this is.
    pub fn parent(&self) -> Option<(&Path<N>, usize)> {
        self.0.from.as_ref().map(|(parent, nth)| (parent, *nth))
    }
}

/// See [`Hylo::with_path`].
#[derive(Clone)]
pub struct Paths<T>(T);

impl<N, G: Coalgebra<N>> Coalgebra<Path<N>> for Paths<G> {
    fn visit(&self, path: &Path<N>, f: &mut dyn FnMut(Path<N>)) {
        let mut nth = 0;
        self.0.visit(path.node(), &mut |node| {
            let from = Some((path.clone(), nth));
            f(Path(Arc::new(Placed { node, from })));
            nth += 1;
        })
    }
}

impl<N, A: Algebra<N>> Algebra<Path<N>> for Paths<A> {
    type Heap = A::Heap;
    type Out = A::Out;
    fn init(&self, path: &Path<N>) -> A::Heap {
        self.0.init(path.node())
    }
    fn accumulate(&self, heap: &mut A::Heap, result: A::Out) {
        self.0.accumulate(heap, result)
    }
    fn finalize(&self, heap: A::Heap) -> A::Out {
        self.0.finalize(heap)
    }
}

impl<N, G: Coalgebra<N>, A: Algebra<N>> Hylo<N, G, A> {
    /// Nodes that know the way to them. `h′ ∘ Path::root = h`.
    pub fn with_path(self) -> Hylo<Path<N>, Paths<G>, Paths<A>> {
        hylo(Paths(self.graph), Paths(self.algebra))
    }
}
