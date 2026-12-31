use crate::Algebra;
use std::fmt::{Debug, Write};

/// One child taken in, and the heap after it.
#[derive(Clone, Debug)]
pub struct Step<H, C> {
    /// The child's result.
    pub result: C,
    /// The heap once it was in.
    pub heap: H,
}

/// What happened at a node.
#[derive(Clone, Debug)]
pub struct Trace<N, H, C> {
    /// None for the entry of a run.
    pub node: Option<N>,
    /// The heap before any child.
    pub initial: H,
    /// Each child, in order.
    pub steps: Vec<Step<H, C>>,
    /// The heap as it is now.
    pub heap: H,
}

impl<N, H: Clone, C> Trace<N, H, C> {
    pub(super) fn new(node: Option<N>, heap: H) -> Self {
        Trace {
            node,
            initial: heap.clone(),
            steps: Vec::new(),
            heap,
        }
    }

    fn step(&mut self, result: C) {
        let heap = self.heap.clone();
        self.steps.push(Step { result, heap });
    }
}

impl<N: Debug, H: Debug, C: Debug> Trace<N, H, C> {
    fn name(&self) -> String {
        self.node.as_ref().map_or("<entry>".into(), |n| format!("{n:?}"))
    }

    /// The node and its last heap, in a line.
    pub fn brief(&self) -> String {
        format!("{} ({} children) => {:?}", self.name(), self.steps.len(), self.heap)
    }

    /// Every step, a line each.
    pub fn full(&self) -> String {
        let mut out = format!("{}\n  init {:?}\n", self.name(), self.initial);
        for (i, s) in self.steps.iter().enumerate() {
            _ = writeln!(out, "  [{i}] {:?} => {:?}", s.result, s.heap);
        }
        out + &format!("  heap {:?}", self.heap)
    }
}

/// A result, and all that led to it.
#[derive(Clone, Debug)]
pub struct Explained<N, H, R> {
    /// The result without the explanation.
    pub out: R,
    /// Its node, with the explained result of each child.
    pub trace: Trace<N, H, Explained<N, H, R>>,
}

/// See [`Hylo::explain`](super::Hylo::explain).
#[derive(Clone)]
pub struct Explain<A>(pub(super) A);

impl<N: Clone, A: Algebra<N>> Algebra<N> for Explain<A>
where
    A::Heap: Clone,
    A::Out: Clone,
{
    type Heap = Trace<N, A::Heap, Self::Out>;
    type Out = Explained<N, A::Heap, A::Out>;
    fn init(&self, node: &N) -> Self::Heap {
        Trace::new(Some(node.clone()), self.0.init(node))
    }
    fn accumulate(&self, trace: &mut Self::Heap, result: Self::Out) {
        self.0.accumulate(&mut trace.heap, result.out.clone());
        trace.step(result);
    }
    fn finalize(&self, trace: Self::Heap) -> Self::Out {
        Explained {
            out: self.0.finalize(trace.heap.clone()),
            trace,
        }
    }
}

/// See [`Hylo::describe`](super::Hylo::describe).
#[derive(Clone)]
pub struct Describe<A, F>(pub(super) A, pub(super) F);

impl<N: Clone, A: Algebra<N>, F: Fn(&Trace<N, A::Heap, A::Out>)> Algebra<N> for Describe<A, F>
where
    A::Heap: Clone,
    A::Out: Clone,
{
    type Heap = Trace<N, A::Heap, A::Out>;
    type Out = A::Out;
    fn init(&self, node: &N) -> Self::Heap {
        Trace::new(Some(node.clone()), self.0.init(node))
    }
    fn accumulate(&self, trace: &mut Self::Heap, result: A::Out) {
        self.0.accumulate(&mut trace.heap, result.clone());
        trace.step(result);
    }
    fn finalize(&self, trace: Self::Heap) -> A::Out {
        (self.1)(&trace);
        self.0.finalize(trace.heap)
    }
}
