//! Accumulation strategy axis.
//!
//! Controls HOW child results are accumulated into the parent's heap:
//! - OnArrival: streaming sweep with CAS gate. Accumulate as results arrive.
//! - OnFinalize: bulk sweep by the last event. Accumulate all at once.

#![allow(missing_docs)] // module-level: public items are per-domain/per-policy mirrors of documented primitives

pub mod on_arrival;
pub mod on_finalize;

pub use on_arrival::OnArrival;
pub use on_finalize::OnFinalize;

use crate::Algebra;
use crate::exec::funnel::cps::chain::{FoldChain, SlotRef};

// ANCHOR: accumulate_strategy_trait
/// Accumulation strategy: how child results flow into the parent's heap.
pub trait AccumulateStrategy: 'static {
    type Spec: Copy + Default + Send + Sync;

    fn deliver<N, H, R>(
        chain: &FoldChain<H, R>,
        slot: SlotRef,
        result: R,
        fold: &impl Algebra<N, Heap = H, Out = R>,
    ) -> Option<R>;

    fn set_total<N, H, R>(chain: &FoldChain<H, R>, fold: &impl Algebra<N, Heap = H, Out = R>) -> Option<R>;
}
// ANCHOR_END: accumulate_strategy_trait
