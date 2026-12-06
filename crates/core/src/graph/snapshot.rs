use serde::{Deserialize, Serialize};

use super::{EvidenceGraph, GraphError};
use crate::id::NodeId;
use crate::node::{EdgeKind, Node, NodeKind};

/// All data of a graph as plain values. Two graphs with the same content give equal
/// snapshots: the insertion order has no effect.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GraphSnapshot {
    /// Sorted by node id.
    pub nodes: Vec<Node>,
    /// `(from, to, kind)`, sorted.
    pub edges: Vec<(NodeId, NodeId, EdgeKind)>,
}

impl EvidenceGraph {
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
        let mut graph = Self::new();
        for node in &snapshot.nodes {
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
            graph.insert_node(node.clone())?;
        }
        for &(from, to, kind) in &snapshot.edges {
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
