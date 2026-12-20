use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{EvidenceGraph, GraphError};
use crate::id::NodeId;
use crate::node::{EdgeKind, Node, NodeKind};

/// Identity of a graph state before edits. This token stays in memory.
#[derive(Debug, Clone)]
pub struct GraphBase(Arc<()>);

/// All data of a graph as plain values. Two graphs with the same content give equal
/// snapshots: the insertion order has no effect.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GraphSnapshot {
    /// Sorted by node id.
    pub nodes: Vec<Node>,
    /// `(from, to, kind)`, sorted.
    pub edges: Vec<(NodeId, NodeId, EdgeKind)>,
}

/// A tracked change set for serialization. References keep the same
/// order and serialized values as the nodes in a graph snapshot.
#[derive(Serialize)]
pub struct GraphDelta<'a> {
    nodes: Vec<&'a Node>,
    edges: Vec<(NodeId, NodeId, EdgeKind)>,
}

impl EvidenceGraph {
    /// Track edits from this state. A clone retains the same starting point.
    pub fn track_changes(&mut self) -> GraphBase {
        let base = GraphBase(Arc::new(()));
        self.base = Some(base.clone());
        self.changed = Arc::default();
        base
    }

    /// Return current nodes for a read index. Limit the scan to edits
    /// when the supplied tracking point belongs to this graph.
    pub fn current_nodes_since(&self, base: Option<&GraphBase>) -> impl Iterator<Item = &Node> {
        self.current_indices(base).map(|ix| &self.graph[ix])
    }

    /// Return the outgoing edges of each current node. Both endpoints
    /// are available without a second lookup by ID.
    pub fn current_adjacency_since(
        &self,
        base: Option<&GraphBase>,
    ) -> impl Iterator<
        Item = (
            NodeId,
            &Node,
            impl Iterator<Item = (EdgeKind, NodeId, &Node)>,
        ),
    > {
        self.current_indices(base).map(|ix| {
            let links = self
                .graph
                .outgoing(ix)
                .iter()
                .map(|&(to, kind)| (kind, self.id_of(to), &self.graph[to]));
            (self.id_of(ix), &self.graph[ix], links)
        })
    }

    /// Check for pending work without sorting the dirty nodes.
    #[must_use]
    pub fn has_pending_outputs(&self) -> bool {
        self.graph
            .dirty_indices()
            .any(|ix| !self.graph.superseded(ix))
    }

    fn current_indices(&self, base: Option<&GraphBase>) -> impl Iterator<Item = super::NodeIndex> {
        let tracked = self
            .base
            .as_ref()
            .zip(base)
            .is_some_and(|(a, b)| Arc::ptr_eq(&a.0, &b.0));
        let edited =
            self.changed
                .iter()
                .copied()
                .take(if tracked { self.changed.len() } else { 0 });
        let all = self
            .graph
            .node_indices()
            .take(if tracked { 0 } else { self.len() });
        edited.chain(all).filter(|&ix| !self.graph.superseded(ix))
    }

    /// Return edited nodes with all their outgoing edges. Other endpoints
    /// can be in the base. An unrelated graph must use a full snapshot.
    #[must_use]
    pub fn changes_since(&self, base: &GraphBase) -> Option<GraphSnapshot> {
        let delta = self.borrow_changes_since(base)?;
        Some(GraphSnapshot {
            nodes: delta.nodes.into_iter().cloned().collect(),
            edges: delta.edges,
        })
    }

    /// Borrow edited nodes for an immediate write without copying payloads.
    #[must_use]
    pub fn borrow_changes_since(&self, base: &GraphBase) -> Option<GraphDelta<'_>> {
        if !Arc::ptr_eq(&self.base.as_ref()?.0, &base.0) {
            return None;
        }
        let mut indices: Vec<_> = self.changed.iter().copied().collect();
        indices.sort_unstable_by_key(|&ix| self.id_of(ix));
        let mut edges = Vec::with_capacity(indices.len().saturating_mul(2));
        let mut nodes = Vec::with_capacity(indices.len());
        for ix in indices {
            nodes.push(&self.graph[ix]);
            // Sources are already sorted. Only sort the edges of this node.
            let start = edges.len();
            edges.extend(self.outgoing(ix));
            edges[start..].sort_unstable();
        }
        Some(GraphDelta { nodes, edges })
    }

    #[must_use]
    pub fn snapshot(&self) -> GraphSnapshot {
        GraphSnapshot {
            nodes: self
                .index
                .values()
                .map(|&ix| self.graph[ix].clone())
                .collect(),
            edges: self.edges().into_iter().collect(),
        }
    }

    /// Builds the graph again. The state of each node (trust, dirty flag, rule statistics)
    /// stays as stored: an edge marks no node dirty here.
    pub fn restore(snapshot: &GraphSnapshot) -> Result<Self, GraphError> {
        Self::from_parts(snapshot.nodes.iter().cloned(), &snapshot.edges)
    }

    /// Move stored payloads into the graph when the caller can give up the snapshot.
    pub fn restore_owned(snapshot: GraphSnapshot) -> Result<Self, GraphError> {
        Self::from_parts(snapshot.nodes, &snapshot.edges)
    }

    fn from_parts(
        nodes: impl IntoIterator<Item = Node>,
        edges: &[(NodeId, NodeId, EdgeKind)],
    ) -> Result<Self, GraphError> {
        let mut graph = Self::new();
        for node in nodes {
            // `contains` is false for NaN.
            match node.kind {
                NodeKind::SourceFact { trust, .. } if !(0.0..=1.0).contains(&trust) => {
                    return Err(GraphError::InvalidTrust(trust));
                }
                NodeKind::Rule { stats, .. } if !(0.0..=1.0).contains(&stats.mean) => {
                    return Err(GraphError::InvalidRuleMean(stats.mean));
                }
                _ => {}
            }
            graph.insert_node(node)?;
        }
        for &(from, to, kind) in edges {
            graph.link(from, to, kind)?;
        }
        // Only possible after all edges are in the graph.
        let derived_without_manifest = graph
            .index
            .values()
            .any(|&ix| graph.is_derived(ix) && graph.dependencies(ix).next().is_none());
        if derived_without_manifest {
            return Err(GraphError::EmptyManifest);
        }
        Ok(graph)
    }
}
