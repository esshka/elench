use std::collections::{BTreeMap, BTreeSet};

use petgraph::graph::NodeIndex;

use super::{EvidenceGraph, GraphError};
use crate::id::NodeId;
use crate::node::{EdgeKind, Node, NodeKind};

/// A scheduled output. A graph can grow while a batch is in progress.
/// The ID protects against reuse of the same position in another graph.
#[derive(Clone, Copy, Debug)]
pub struct RecomputeTarget {
    pub(super) ix: NodeIndex,
    id: NodeId,
}

impl RecomputeTarget {
    #[must_use]
    pub fn position(self) -> usize {
        self.ix.index()
    }

    #[must_use]
    pub fn id(self) -> NodeId {
        self.id
    }
}

impl EvidenceGraph {
    /// All nodes, sorted by id.
    pub fn nodes(&self) -> impl Iterator<Item = (NodeId, &Node)> + '_ {
        self.index.iter().map(|(&id, &ix)| (id, &self.graph[ix]))
    }

    /// A live node keeps its position as the graph grows. A restore can
    /// assign different positions. Never store a position as an identity.
    pub fn current_position(&self, id: NodeId) -> Result<Option<usize>, GraphError> {
        let ix = self.ix(id)?;
        Ok((!self.superseded(ix)).then_some(ix.index()))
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
                for &(target, kind) in self.graph.outgoing(ix) {
                    if kind == EdgeKind::Supersedes && found.insert(target) {
                        next.push(target);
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
        self.recompute_indices()
            .into_iter()
            .map(|ix| self.id_of(ix))
            .collect()
    }

    /// Read the same ordered outputs without another search by ID.
    #[must_use]
    pub fn recompute_nodes(&self) -> impl ExactSizeIterator<Item = &Node> {
        self.recompute_indices()
            .into_iter()
            .map(|ix| &self.graph[ix])
    }

    /// Resolve the positions once for a batch of calculations.
    #[must_use]
    pub fn recompute_batch(&self) -> Vec<RecomputeTarget> {
        self.recompute_indices()
            .into_iter()
            .map(|ix| RecomputeTarget {
                ix,
                id: self.id_of(ix),
            })
            .collect()
    }

    /// Check the inputs after earlier calculations in the batch. Return
    /// the original node and whether it needs a calculation. Nested reads
    /// can already have replaced it. Clear the flag for unchanged inputs.
    pub fn prepare_recompute(
        &mut self,
        target: RecomputeTarget,
    ) -> Result<(&Node, bool), GraphError> {
        let RecomputeTarget { ix, id } = target;
        if ix.index() >= self.len() || self.id_of(ix) != id {
            return Err(GraphError::UnknownNode(id));
        }
        let mut calculate = false;
        if !self.superseded(ix) && self.is_dirty(ix) {
            if self.dependencies(ix).any(|dep| self.is_stale(dep)) {
                calculate = true;
            } else {
                self.graph.set_dirty(ix, false);
                self.touch(ix);
            }
        }
        Ok((&self.graph[ix], calculate))
    }

    /// Give the caller a read hint from the previous manifest. The caller
    /// must check the logical key. Ignore stale and replaced versions.
    #[must_use]
    pub fn clean_output_input(&self, target: RecomputeTarget) -> Option<(NodeId, &Node)> {
        let ix = target.ix;
        if ix.index() >= self.len() || self.id_of(ix) != target.id {
            return None;
        }
        self.dependencies(ix)
            .find(|&dep| self.is_derived(dep) && !self.is_stale(dep))
            .map(|dep| (self.id_of(dep), &self.graph[dep]))
    }

    fn recompute_indices(&self) -> Vec<NodeIndex> {
        // Count only dependencies on live dirty nodes. Resolve a shared
        // replacement once per walk, even if thousands of nodes read it.
        let mut latest = BTreeMap::new();
        let mut users = BTreeMap::<NodeIndex, Vec<NodeIndex>>::new();
        let mut waiting = BTreeMap::new();
        let mut level = Vec::new();
        for ix in self.graph.dirty_indices() {
            if self.superseded(ix) {
                continue;
            }
            let mut count = 0_usize;
            for dep in self.dependencies(ix) {
                let current = if self.superseded(dep) {
                    latest
                        .entry(dep)
                        .or_insert_with(|| {
                            self.latest_of(dep)
                                .into_iter()
                                .filter(|&d| self.is_dirty(d))
                                .collect::<Vec<_>>()
                        })
                        .as_slice()
                } else if self.is_dirty(dep) {
                    std::slice::from_ref(&dep)
                } else {
                    continue;
                };
                for &input in current {
                    users.entry(input).or_default().push(ix);
                    count += 1;
                }
            }
            if count == 0 {
                level.push(ix);
            } else {
                waiting.insert(ix, count);
            }
        }

        let mut order = Vec::with_capacity(waiting.len() + level.len());
        let mut next = Vec::new();
        while !level.is_empty() {
            level.sort_unstable_by_key(|&ix| self.id_of(ix));
            for ix in level.drain(..) {
                order.push(ix);
                if let Some(children) = users.get(&ix) {
                    for child in children {
                        let count = waiting.get_mut(child).unwrap();
                        *count -= 1;
                        if *count == 0 {
                            waiting.remove(child);
                            next.push(*child);
                        }
                    }
                }
            }
            std::mem::swap(&mut level, &mut next);
        }
        // A loop across edge kinds can block a whole suffix. Keep the
        // original fallback order for all nodes in that suffix.
        let start = order.len();
        order.extend(waiting.keys().copied());
        order[start..].sort_unstable_by_key(|&ix| self.id_of(ix));
        order
    }

    pub(super) fn is_dirty(&self, ix: NodeIndex) -> bool {
        matches!(
            self.graph[ix].kind,
            NodeKind::DerivedMemory { dirty: true, .. }
        )
    }

    fn superseded(&self, ix: NodeIndex) -> bool {
        self.graph.superseded(ix)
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
