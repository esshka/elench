//! Deterministic core of Elench: content-addressed nodes, the evidence graph
//! and the rule bandit. No I/O, no async, no clock, no randomness.

mod bandit;
pub mod derivation;
mod graph;
mod id;
mod lock;
mod node;
#[doc(hidden)]
pub mod ordered_index;

pub use bandit::{
    BanditError, NEUTRAL_REWARD, RewardEstimator, RuleStats, leave_out_reward, probe_group_size,
    select_ucb,
};
pub use graph::{
    DerivedReplacement, EvidenceGraph, GraphBase, GraphDelta, GraphError, GraphSnapshot,
    RecomputeTarget,
};
pub use id::{NodeId, ParseNodeIdError};
pub use lock::ContextLock;
pub use node::{EdgeKind, Node, NodeKind};
