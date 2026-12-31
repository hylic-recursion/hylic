use crate::Algebra;
use std::marker::PhantomData;

/// The steps that a lift leaves to the algebra beneath.
macro_rules! beneath {
    (init) => {
        fn init(&self, node: &N) -> A::Heap {
            self.0.init(node)
        }
    };
    (accumulate) => {
        fn accumulate(&self, heap: &mut A::Heap, result: A::Out) {
            self.0.accumulate(heap, result)
        }
    };
    (finalize) => {
        fn finalize(&self, heap: A::Heap) -> A::Out {
            self.0.finalize(heap)
        }
    };
}

/// See [`Hylo::wrap_init`](super::Hylo::wrap_init).
#[derive(Clone)]
pub struct WrapInit<A, W>(pub(super) A, pub(super) W);

// ANCHOR: wrap_init
impl<N, A: Algebra<N>, W> Algebra<N> for WrapInit<A, W>
where
    W: Fn(&N, &dyn Fn(&N) -> A::Heap) -> A::Heap,
{
    type Heap = A::Heap;
    type Out = A::Out;
    fn init(&self, node: &N) -> A::Heap {
        (self.1)(node, &|n| self.0.init(n))
    }
    beneath!(accumulate);
    beneath!(finalize);
}
// ANCHOR_END: wrap_init

/// See [`Hylo::wrap_accumulate`](super::Hylo::wrap_accumulate).
#[derive(Clone)]
pub struct WrapAccumulate<A, W>(pub(super) A, pub(super) W);

impl<N, A: Algebra<N>, W> Algebra<N> for WrapAccumulate<A, W>
where
    W: Fn(&mut A::Heap, A::Out, &dyn Fn(&mut A::Heap, A::Out)),
{
    type Heap = A::Heap;
    type Out = A::Out;
    beneath!(init);
    fn accumulate(&self, heap: &mut A::Heap, result: A::Out) {
        (self.1)(heap, result, &|h, r| self.0.accumulate(h, r))
    }
    beneath!(finalize);
}

/// See [`Hylo::wrap_finalize`](super::Hylo::wrap_finalize).
#[derive(Clone)]
pub struct WrapFinalize<A, W>(pub(super) A, pub(super) W);

impl<N, A: Algebra<N>, W> Algebra<N> for WrapFinalize<A, W>
where
    W: Fn(A::Heap, &dyn Fn(A::Heap) -> A::Out) -> A::Out,
{
    type Heap = A::Heap;
    type Out = A::Out;
    beneath!(init);
    beneath!(accumulate);
    fn finalize(&self, heap: A::Heap) -> A::Out {
        (self.1)(heap, &|h| self.0.finalize(h))
    }
}

/// See [`Hylo::zipmap`](super::Hylo::zipmap).
pub struct ZipMap<A, F, X>(pub(super) A, pub(super) F, pub(super) PhantomData<fn() -> X>);

impl<N, A: Algebra<N>, X, F: Fn(&A::Out) -> X> Algebra<N> for ZipMap<A, F, X> {
    type Heap = A::Heap;
    type Out = (A::Out, X);
    beneath!(init);
    fn accumulate(&self, heap: &mut A::Heap, (result, _): (A::Out, X)) {
        self.0.accumulate(heap, result)
    }
    fn finalize(&self, heap: A::Heap) -> (A::Out, X) {
        let result = self.0.finalize(heap);
        let beside = (self.1)(&result);
        (result, beside)
    }
}

/// See [`Hylo::iso`](super::Hylo::iso).
pub struct Iso<A, F, B, R>(
    pub(super) A,
    pub(super) F,
    pub(super) B,
    pub(super) PhantomData<fn() -> R>,
);

impl<N, A: Algebra<N>, R, F: Fn(A::Out) -> R, B: Fn(R) -> A::Out> Algebra<N> for Iso<A, F, B, R> {
    type Heap = A::Heap;
    type Out = R;
    beneath!(init);
    fn accumulate(&self, heap: &mut A::Heap, result: R) {
        self.0.accumulate(heap, (self.2)(result))
    }
    fn finalize(&self, heap: A::Heap) -> R {
        (self.1)(self.0.finalize(heap))
    }
}

/// See [`Hylo::zip`](super::Hylo::zip).
#[derive(Clone)]
pub struct Zip<A, B>(pub(super) A, pub(super) B);

impl<N, A: Algebra<N>, B: Algebra<N>> Algebra<N> for Zip<A, B> {
    type Heap = (A::Heap, B::Heap);
    type Out = (A::Out, B::Out);
    fn init(&self, node: &N) -> Self::Heap {
        (self.0.init(node), self.1.init(node))
    }
    fn accumulate(&self, heap: &mut Self::Heap, result: Self::Out) {
        self.0.accumulate(&mut heap.0, result.0);
        self.1.accumulate(&mut heap.1, result.1);
    }
    fn finalize(&self, heap: Self::Heap) -> Self::Out {
        (self.0.finalize(heap.0), self.1.finalize(heap.1))
    }
}

/// φ over other nodes; see [`Hylo::map_n`](super::Hylo::map_n).
pub struct ContramapN<A, F, N>(pub(super) A, pub(super) F, pub(super) PhantomData<fn() -> N>);

impl<N, M, A: Algebra<N>, F: Fn(&M) -> N> Algebra<M> for ContramapN<A, F, N> {
    type Heap = A::Heap;
    type Out = A::Out;
    fn init(&self, node: &M) -> A::Heap {
        self.0.init(&(self.1)(node))
    }
    beneath!(accumulate);
    beneath!(finalize);
}
