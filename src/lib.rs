//! Tree computations as `h = φ ∘ F h ∘ ψ`.
//!
//! A [`Coalgebra`] ψ gives the children of a node, an [`Algebra`] φ says what
//! a node comes to, and an [`Executor`](exec::Executor) runs the two.
//! [`Hylo`] pairs them, and its methods map one pair to another.
//!
//! ```
//! use hylic::prelude::*;
//!
//! struct Dir { size: u64, children: Vec<Dir> }
//! let dir = |size, children| Dir { size, children };
//! let root = dir(1, vec![dir(2, vec![]), dir(3, vec![dir(4, vec![])])]);
//!
//! let total = hylo(
//!     treeish_in(|d: &Dir| &d.children[..]),
//!     fold(|d: &&Dir| d.size, |sum: &mut u64, r: u64| *sum += r, |sum| sum),
//! );
//! assert_eq!(total.run(&Fused, &root), 10);
//! assert_eq!(total.run(&funnel::Spec::default(4), &root), 10);
//! ```

#![warn(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

mod algebra;
mod coalgebra;
pub mod exec;
pub mod hylo;
pub mod prelude;

pub use algebra::{Algebra, SharedFold, fold};
pub use coalgebra::{
    Coalgebra, IntoCoalgebra, Listing, ListingCopy, SharedTreeish, Visiting, children, form, treeish, treeish_in,
    treeish_visit,
};
pub use hylo::{Hylo, Lift, hylo};

#[cfg(test)]
mod tests;
