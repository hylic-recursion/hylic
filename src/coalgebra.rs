//! ψ : N → \[N\], the shape of a tree.

use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Arc;

// ANCHOR: coalgebra_trait
/// ψ : N → \[N\]
pub trait Coalgebra<N> {
    /// Hands each child of `node` to `f`, in order.
    fn visit(&self, node: &N, f: &mut dyn FnMut(N));
}
// ANCHOR_END: coalgebra_trait

/// The children of `node` as a `Vec`.
pub fn children<N>(graph: &impl Coalgebra<N>, node: &N) -> Vec<N> {
    let mut all = Vec::new();
    graph.visit(node, &mut |n| all.push(n));
    all
}

/// A coalgebra with a name. It is one itself.
pub type SharedTreeish<N> = Arc<dyn Coalgebra<N> + Send + Sync>;

macro_rules! through_pointer {
    ($([$($lt:lifetime)?] $pointer:ty),*) => { $(
        impl<$($lt,)? N, T: Coalgebra<N> + ?Sized> Coalgebra<N> for $pointer {
            fn visit(&self, node: &N, f: &mut dyn FnMut(N)) {
                (**self).visit(node, f)
            }
        }
    )* };
}
through_pointer!(['a] &'a T, [] Arc<T>, [] Rc<T>, [] Box<T>);

/// See [`treeish_visit`].
#[derive(Clone, Copy)]
pub struct Visiting<F>(F);

/// ψ from a function that calls back with each child.
pub fn treeish_visit<N, F: Fn(&N, &mut dyn FnMut(N))>(visit: F) -> Visiting<F> {
    Visiting(visit)
}

impl<N, F: Fn(&N, &mut dyn FnMut(N))> Coalgebra<N> for Visiting<F> {
    fn visit(&self, node: &N, f: &mut dyn FnMut(N)) {
        (self.0)(node, f)
    }
}

/// See [`treeish`].
pub struct Listing<F, I>(F, PhantomData<fn() -> I>);

/// ψ from a function that returns the children.
pub fn treeish<N, I: IntoIterator<Item = N>, F: Fn(&N) -> I>(children: F) -> Listing<F, I> {
    Listing(children, PhantomData)
}

impl<N, I: IntoIterator<Item = N>, F: Fn(&N) -> I> Coalgebra<N> for Listing<F, I> {
    fn visit(&self, node: &N, f: &mut dyn FnMut(N)) {
        (self.0)(node).into_iter().for_each(f)
    }
}

/// See [`treeish_in`].
#[derive(Clone, Copy)]
pub struct InMemory<F>(F);

/// ψ over a tree in memory. Its nodes are references: `treeish_in(|d: &Dir| &d.children[..])`.
pub fn treeish_in<'t, T: 't, F: Fn(&'t T) -> &'t [T]>(children: F) -> InMemory<F> {
    InMemory(children)
}

impl<'t, T: 't, F: Fn(&'t T) -> &'t [T]> Coalgebra<&'t T> for InMemory<F> {
    fn visit(&self, node: &&'t T, f: &mut dyn FnMut(&'t T)) {
        (self.0)(node).iter().for_each(f)
    }
}
