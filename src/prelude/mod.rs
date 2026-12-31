//! `use hylic::prelude::*;`

mod folds;
mod format;

pub use folds::{VecHeap, count, depth, seeds_for_fallible, vec_fold};
pub use format::TreeFormatCfg;

pub use crate::exec::{Executor, Fused, funnel};
pub use crate::hylo::{EnterAlgebra, EnterCoalgebra, Explained, Path, Trace, grown, grown_visit};
pub use crate::{
    Algebra, Coalgebra, Hylo, IntoCoalgebra, Lift, SharedFold, SharedTreeish, children, fold, hylo, treeish,
    treeish_in, treeish_visit,
};
