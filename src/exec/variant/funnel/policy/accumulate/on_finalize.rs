//! OnFinalize: bulk sweep by the last event.
//!
//! Deliveries store + ticket only. No CAS gate, no contention.
//! The last event bulk-sweeps all slots and accumulates sequentially.
//! Lower per-delivery overhead. No CAS contention on heavy accumulate.

#![allow(missing_docs)] // module-level: public items are per-domain/per-policy mirrors of documented primitives

use super::AccumulateStrategy;
use crate::Algebra;
use crate::exec::funnel::cps::chain::{FoldChain, SlotRef};

pub struct OnFinalize;

#[derive(Clone, Copy, Default)]
pub struct OnFinalizeSpec;
impl AccumulateStrategy for OnFinalize {
    type Spec = OnFinalizeSpec;

    fn deliver<N, H, R>(
        chain: &FoldChain<H, R>,
        slot: SlotRef,
        result: R,
        fold: &impl Algebra<N, Heap = H, Out = R>,
    ) -> Option<R> {
        chain.deliver_and_finalize(slot, result, fold)
    }

    fn set_total<N, H, R>(chain: &FoldChain<H, R>, fold: &impl Algebra<N, Heap = H, Out = R>) -> Option<R> {
        chain.set_total_and_finalize(fold)
    }
}
