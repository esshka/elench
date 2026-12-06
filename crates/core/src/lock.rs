use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::id::NodeId;

/// The solved context for one generation. Sets keep the serialized form sorted.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextLock {
    pub generation: u64,
    pub active_nodes: BTreeSet<NodeId>,
    /// Each pair is `(kept, dropped)`: a contradiction where only the first node is selected.
    pub dropped_conflicts: BTreeSet<(NodeId, NodeId)>,
}
