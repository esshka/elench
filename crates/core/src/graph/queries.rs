use std::collections::{BTreeMap, BTreeSet};

use petgraph::Direction;
use petgraph::graph::NodeIndex;
use petgraph::visit::EdgeRef;

use super::{EvidenceGraph, GraphError};
use crate::id::NodeId;
use crate::node::{EdgeKind, Node, NodeKind};

impl EvidenceGraph {
    /// All nodes, sorted by id.
    pub fn nodes(&self) -> impl Iterator<Item = (NodeId, &Node)> + '_ {
        self.index.iter().map(|(&id, &ix)| (id, &self.graph[ix]))
    }

    pub fn is_superseded(&self, id: NodeId) -> Result<bool, GraphError> {
        Ok(self.superseded(self.ix(id)?))
    }

    /// The nodes that replace `id` and are not superseded, through all levels, sorted.
    /// A node that is not superseded gives itself.
    pub fn latest(&self, id: NodeId) -> Result<Vec<NodeId>, GraphError> {
        let mut latest: Vec<NodeId> = self
            .latest_of(self.ix(id)?)
            .into_iter()
            .map(|ix| self.id_of(ix))
            .collect();
        latest.sort_unstable();
        Ok(latest)
    }

    /// The nodes that `id` replaced: the targets of its `Supersedes` edges, through
    /// `depth` levels, sorted. Depth 1 gives only the nodes that `id` replaced directly.
    pub fn replaces(&self, id: NodeId, depth: usize) -> Result<Vec<NodeId>, GraphError> {
        let mut found = BTreeSet::new();
        let mut level = vec![self.ix(id)?];
        for _ in 0..depth {
            // A caller can give a very large depth.
            if level.is_empty() {
                break;
            }
            let mut next = Vec::new();
            for ix in level {
                for edge in self.graph.edges(ix) {
                    if *edge.weight() == EdgeKind::Supersedes && found.insert(edge.target()) {
                        next.push(edge.target());
                    }
                }
            }
            level = next;
        }
        let mut replaced: Vec<NodeId> = found.into_iter().map(|ix| self.id_of(ix)).collect();
        replaced.sort_unstable();
        Ok(replaced)
    }

    /// The dirty derived memories that are not superseded, in the order for a rebuild:
    /// each node comes after the dirty nodes that it will depend on. A dependency that
    /// is superseded counts as its latest nodes. Nodes of one level are sorted by id.
    #[must_use]
    pub fn recompute_order(&self) -> Vec<NodeId> {
        let mut remaining: BTreeSet<NodeIndex> = self
            .index
            .values()
            .copied()
            .filter(|&ix| self.is_dirty(ix) && !self.superseded(ix))
            .collect();
        let waits_for: BTreeMap<NodeIndex, BTreeSet<NodeIndex>> = remaining
            .iter()
            .map(|&ix| {
                let dependencies = self
                    .dependencies(ix)
                    .flat_map(|dep| self.latest_of(dep))
                    .filter(|dep| remaining.contains(dep))
                    .collect();
                (ix, dependencies)
            })
            .collect();

        let mut order = Vec::new();
        while !remaining.is_empty() {
            let mut level: Vec<(NodeId, NodeIndex)> = remaining
                .iter()
                .filter(|ix| waits_for[ix].is_disjoint(&remaining))
                .map(|&ix| (self.id_of(ix), ix))
                .collect();
            // `DependsOn` and `Supersedes` together can make a loop. Then no node is
            // ready, and the remaining nodes go in id order.
            if level.is_empty() {
                level = remaining.iter().map(|&ix| (self.id_of(ix), ix)).collect();
            }
            level.sort_unstable();
            for (id, ix) in level {
                remaining.remove(&ix);
                order.push(id);
            }
        }
        order
    }

    fn is_dirty(&self, ix: NodeIndex) -> bool {
        matches!(
            self.graph[ix].kind,
            NodeKind::DerivedMemory { dirty: true, .. }
        )
    }

    fn superseded(&self, ix: NodeIndex) -> bool {
        self.graph
            .edges_directed(ix, Direction::Incoming)
            .any(|edge| *edge.weight() == EdgeKind::Supersedes)
    }

    fn latest_of(&self, ix: NodeIndex) -> BTreeSet<NodeIndex> {
        if !self.superseded(ix) {
            return BTreeSet::from([ix]);
        }
        self.reaching(ix, EdgeKind::Supersedes)
            .into_iter()
            .filter(|&newer| !self.superseded(newer))
            .collect()
    }
}
