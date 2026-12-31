//! Executors run a coalgebra and an algebra.

/// [`Fused`] and [`funnel`].
pub mod variant;

pub use variant::funnel;
pub use variant::fused::Fused;

use crate::{Algebra, Coalgebra};

/// A list, as the function that hands over each element.
pub type Each<'a, N> = dyn FnMut(&mut dyn FnMut(N)) + 'a;

// ANCHOR: executor_trait
/// `h = φ ∘ F h ∘ ψ`. Each executor says in its impl what it needs of `N`,
/// `G` and `A`.
pub trait Executor<N, G: Coalgebra<N>, A: Algebra<N>> {
    /// `forest(heap, roots) = finalize(foldl accumulate heap (map run roots))`
    fn forest(&self, graph: &G, algebra: &A, heap: A::Heap, roots: &mut Each<N>) -> A::Out;

    /// `run = forest ∘ ⟨init, visit⟩`
    fn run(&self, graph: &G, algebra: &A, root: N) -> A::Out {
        self.forest(graph, algebra, algebra.init(&root), &mut |f| graph.visit(&root, f))
    }
}
// ANCHOR_END: executor_trait

impl<N, G: Coalgebra<N>, A: Algebra<N>, E: Executor<N, G, A> + ?Sized> Executor<N, G, A> for &E {
    fn forest(&self, graph: &G, algebra: &A, heap: A::Heap, roots: &mut Each<N>) -> A::Out {
        (**self).forest(graph, algebra, heap, roots)
    }
    fn run(&self, graph: &G, algebra: &A, root: N) -> A::Out {
        (**self).run(graph, algebra, root)
    }
}
