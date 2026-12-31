//! `ψ : N → [N]`, the shape of a tree.

use std::rc::Rc;
use std::sync::Arc;

// ANCHOR: coalgebra_trait
/// `ψ : N → [N]`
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

/// ψ as a function that calls back with each child.
#[derive(Clone, Copy)]
pub struct Visiting<F>(F);

impl<N, F: Fn(&N, &mut dyn FnMut(N))> Coalgebra<N> for Visiting<F> {
    fn visit(&self, node: &N, f: &mut dyn FnMut(N)) {
        (self.0)(node, f)
    }
}

/// ψ as a function that returns the children.
#[derive(Clone, Copy)]
pub struct Listing<F>(F);

impl<N, I: IntoIterator<Item = N>, F: Fn(&N) -> I> Coalgebra<N> for Listing<F> {
    fn visit(&self, node: &N, f: &mut dyn FnMut(N)) {
        (self.0)(node).into_iter().for_each(f)
    }
}

/// ψ as a function that takes a node by value and returns the children.
#[derive(Clone, Copy)]
pub struct ListingCopy<F>(F);

impl<N: Copy, I: IntoIterator<Item = N>, F: Fn(N) -> I> Coalgebra<N> for ListingCopy<F> {
    fn visit(&self, node: &N, f: &mut dyn FnMut(N)) {
        (self.0)(*node).into_iter().for_each(f)
    }
}

// ANCHOR: into_coalgebra
/// What can be ψ: a [`Coalgebra`], or a function with one of the forms below.
/// `Form` is inferred.
#[diagnostic::on_unimplemented(
    message = "`{Self}` doesn't give the children of a node",
    label = "not a coalgebra",
    note = "it can be a `Coalgebra<N>`, or a function `&N -> impl IntoIterator<Item = N>`,",
    note = "`N -> impl IntoIterator<Item = N>` where `N: Copy`, or `(&N, &mut dyn FnMut(N))`",
    note = "a closure over a tree in memory goes through `treeish_in`"
)]
pub trait IntoCoalgebra<N, Form> {
    /// The coalgebra.
    type Coalgebra: Coalgebra<N>;
    /// Makes it one.
    fn into_coalgebra(self) -> Self::Coalgebra;
}
// ANCHOR_END: into_coalgebra

/// The forms of [`IntoCoalgebra`].
pub mod form {
    /// A coalgebra already.
    pub enum Itself {}
    /// `&N → [N]`
    pub enum ByRef {}
    /// `N → [N]`, where `N: Copy`
    pub enum ByCopy {}
    /// `(&N, &mut dyn FnMut(N))`
    pub enum Visit {}
}

impl<N, G: Coalgebra<N>> IntoCoalgebra<N, form::Itself> for G {
    type Coalgebra = G;
    fn into_coalgebra(self) -> G {
        self
    }
}

impl<N, I: IntoIterator<Item = N>, F: Fn(&N) -> I> IntoCoalgebra<N, form::ByRef> for F {
    type Coalgebra = Listing<F>;
    fn into_coalgebra(self) -> Listing<F> {
        Listing(self)
    }
}

impl<N: Copy, I: IntoIterator<Item = N>, F: Fn(N) -> I> IntoCoalgebra<N, form::ByCopy> for F {
    type Coalgebra = ListingCopy<F>;
    fn into_coalgebra(self) -> ListingCopy<F> {
        ListingCopy(self)
    }
}

impl<N, F: Fn(&N, &mut dyn FnMut(N))> IntoCoalgebra<N, form::Visit> for F {
    type Coalgebra = Visiting<F>;
    fn into_coalgebra(self) -> Visiting<F> {
        Visiting(self)
    }
}

// The constructors name the form. That gives the compiler the lifetimes of a
// closure, and makes a `Coalgebra` where one is stored.

/// ψ from a closure that returns the children.
pub fn treeish<N, I: IntoIterator<Item = N>, F: Fn(&N) -> I>(children: F) -> Listing<F> {
    Listing(children)
}

/// ψ from a closure over a tree in memory: `treeish_in(|d: &Dir| &d.children)`.
pub fn treeish_in<'t, T: 't, F: Fn(&'t T) -> &'t [T]>(children: F) -> ListingCopy<F> {
    ListingCopy(children)
}

/// ψ from a closure that calls back with each child.
pub fn treeish_visit<N, F: Fn(&N, &mut dyn FnMut(N))>(visit: F) -> Visiting<F> {
    Visiting(visit)
}
