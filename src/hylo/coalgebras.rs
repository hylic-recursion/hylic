use crate::Coalgebra;
use std::collections::HashMap;
use std::hash::Hash;
use std::marker::PhantomData;
use std::sync::{Mutex, PoisonError};

/// See [`Hylo::filter`](super::Hylo::filter).
#[derive(Clone)]
pub struct Filter<G, P>(pub(super) G, pub(super) P);

impl<N, G: Coalgebra<N>, P: Fn(&N) -> bool> Coalgebra<N> for Filter<G, P> {
    fn visit(&self, node: &N, f: &mut dyn FnMut(N)) {
        self.0.visit(node, &mut self.kept(f))
    }
}

impl<G, P> Filter<G, P> {
    pub(super) fn kept<'f, N>(&'f self, f: &'f mut dyn FnMut(N)) -> impl FnMut(N) + 'f
    where
        P: Fn(&N) -> bool,
        N: 'f,
    {
        move |n| {
            if (self.1)(&n) {
                f(n)
            }
        }
    }
}

/// See [`Hylo::wrap_visit`](super::Hylo::wrap_visit).
#[derive(Clone)]
pub struct WrapVisit<G, W>(pub(super) G, pub(super) W);

impl<N, G: Coalgebra<N>, W> Coalgebra<N> for WrapVisit<G, W>
where
    W: Fn(&N, &mut dyn FnMut(N), &dyn Fn(&N, &mut dyn FnMut(N))),
{
    fn visit(&self, node: &N, f: &mut dyn FnMut(N)) {
        (self.1)(node, f, &|n, f| self.0.visit(n, f))
    }
}

/// See [`Hylo::memoize_by`](super::Hylo::memoize_by).
pub struct Memoized<G, F, K, N> {
    pub(super) graph: G,
    key: F,
    seen: Mutex<HashMap<K, Vec<N>>>,
}

impl<G, F, K, N> Memoized<G, F, K, N> {
    pub(super) fn new(graph: G, key: F) -> Self {
        Memoized {
            graph,
            key,
            seen: Mutex::new(HashMap::new()),
        }
    }
}

impl<N: Clone, G: Coalgebra<N>, K: Eq + Hash, F: Fn(&N) -> K> Coalgebra<N> for Memoized<G, F, K, N> {
    fn visit(&self, node: &N, f: &mut dyn FnMut(N)) {
        let key = (self.key)(node);
        let seen = || self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let known = seen().get(&key).cloned();
        let children = known.unwrap_or_else(|| {
            let children = crate::children(&self.graph, node);
            seen().insert(key, children.clone());
            children
        });
        children.into_iter().for_each(f)
    }
}

/// See [`Hylo::map_n`](super::Hylo::map_n).
pub struct MapN<G, F, B, N>(
    pub(super) G,
    pub(super) F,
    pub(super) B,
    pub(super) PhantomData<fn() -> N>,
);

impl<N, M, G: Coalgebra<N>, F: Fn(N) -> M, B: Fn(&M) -> N> Coalgebra<M> for MapN<G, F, B, N> {
    fn visit(&self, node: &M, f: &mut dyn FnMut(M)) {
        self.0.visit(&(self.2)(node), &mut |n| f((self.1)(n)))
    }
}

// ANCHOR: grown
/// `ψ = map grow ∘ seeds`
pub struct Grown<D, F, S> {
    seeds: D,
    pub(super) grow: F,
    _seed: PhantomData<fn(S)>,
}

/// ψ for nodes that are found by a seed each: `seeds : N → [S]`, `grow : S → N`.
pub fn grown_visit<N, S, D, F>(seeds: D, grow: F) -> Grown<D, F, S>
where
    D: Fn(&N, &mut dyn FnMut(S)),
    F: Fn(S) -> N,
{
    Grown {
        seeds,
        grow,
        _seed: PhantomData,
    }
}

impl<N, S, D: Fn(&N, &mut dyn FnMut(S)), F: Fn(S) -> N> Coalgebra<N> for Grown<D, F, S> {
    fn visit(&self, node: &N, f: &mut dyn FnMut(N)) {
        (self.seeds)(node, &mut |s| f((self.grow)(s)))
    }
}
// ANCHOR_END: grown

/// [`grown_visit`] from a function that returns the seeds.
#[allow(clippy::type_complexity)]
pub fn grown<N, S, I, D, F>(seeds: D, grow: F) -> Grown<impl Fn(&N, &mut dyn FnMut(S)), F, S>
where
    I: IntoIterator<Item = S>,
    D: Fn(&N) -> I,
    F: Fn(S) -> N,
{
    grown_visit(
        move |n: &N, f: &mut dyn FnMut(S)| seeds(n).into_iter().for_each(f),
        grow,
    )
}
