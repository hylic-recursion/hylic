//! The sequential executor: plain recursion.

use super::super::{Each, Executor};
use crate::{Algebra, Coalgebra};

/// Runs on the calling thread, for any algebra and coalgebra.
#[derive(Clone, Copy, Debug)]
pub struct Fused;

// ANCHOR: run_inner
impl<N, G: Coalgebra<N>, A: Algebra<N>> Executor<N, G, A> for Fused {
    fn forest(&self, graph: &G, algebra: &A, mut heap: A::Heap, roots: &mut Each<N>) -> A::Out {
        roots(&mut |n| algebra.accumulate(&mut heap, self.run(graph, algebra, n)));
        algebra.finalize(heap)
    }

    fn run(&self, graph: &G, algebra: &A, root: N) -> A::Out {
        let mut heap = algebra.init(&root);
        graph.visit(&root, &mut |n| {
            algebra.accumulate(&mut heap, self.run(graph, algebra, n))
        });
        algebra.finalize(heap)
    }
}
// ANCHOR_END: run_inner
