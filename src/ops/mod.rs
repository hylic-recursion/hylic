pub mod fold;
pub mod lift;
pub mod tree;

pub use fold::{FoldOps, FoldTransformsByRef, FoldTransformsByValue};
pub use lift::{
    ComposedLift, IdentityLift, Lift, LiftBare, PureLift, SeedLift, SeedNode, ShapeCapable, ShapeLift, ShareableLift,
};
pub use tree::{GraphTransformsByRef, GraphTransformsByValue, TreeOps};

// Doc-hidden passthrough for `hylic-pipeline`'s internal Node/EntryRoot
// dispatch. Not part of the stable surface.
#[doc(hidden)]
pub use lift::seed_node_internal;
