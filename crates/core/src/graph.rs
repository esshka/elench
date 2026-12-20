use std::collections::{BTreeMap, BTreeSet, VecDeque};

use petgraph::Direction;
use petgraph::graph::{DiGraph, NodeIndex};
use petgraph::visit::EdgeRef;
use thiserror::Error;

use crate::bandit::{BanditError, RewardEstimator, RuleStats};
use crate::id::NodeId;
use crate::node::{EdgeKind, Node, NodeKind};

mod queries;
mod snapshot;

pub use snapshot::{GraphBase, GraphSnapshot};

#[derive(Clone, Copy, Debug, PartialEq, Error)]
pub enum GraphError {
    #[error("node {0} is already in the graph")]
    DuplicateNode(NodeId),
    #[error("node {0} is not in the graph")]
    UnknownNode(NodeId),
    #[error("edge from node {0} to itself")]
    SelfEdge(NodeId),
    #[error("a derived memory must have a manifest that is not empty")]
    EmptyManifest,
    #[error("node {0} is not a derived memory")]
    NotDerived(NodeId),
    #[error("node {0} is not a rule")]
    NotRule(NodeId),
    #[error("{kind:?} from {from} to {to} makes a cycle")]
    Cycle {
        kind: EdgeKind,
        from: NodeId,
        to: NodeId,
    },
    #[error("node {node} depends on {dependency}, which is dirty or superseded")]
    StaleDependency { node: NodeId, dependency: NodeId },
    #[error("trust {0} is not in [0, 1]")]
    InvalidTrust(f64),
    #[error("rule mean {0} is not in [0, 1]")]
    InvalidRuleMean(f64),
    #[error(transparent)]
    Bandit(#[from] BanditError),
}

/// Nodes with typed edges. A call that returns an error does not change the graph.
#[derive(Clone, Debug, Default)]
pub struct EvidenceGraph {
    graph: DiGraph<Node, EdgeKind>,
    index: BTreeMap<NodeId, NodeIndex>,
    /// The id of each node, by its position in `graph`. An id is a hash of the node
    /// content, so it is calculated one time. No node is removed, so a position stays.
    ids: Vec<NodeId>,
    /// A Supersedes edge is permanent. Rebuild these flags through link on restore.
    superseded: Vec<bool>,
    // Clones share the baseline but have separate sets of modified nodes.
    base: Option<GraphBase>,
    changed: BTreeSet<NodeIndex>,
}

impl EvidenceGraph {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.index.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    #[must_use]
    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.index.get(&id).map(|&ix| &self.graph[ix])
    }

    pub fn insert_fact(
        &mut self,
        text: impl Into<String>,
        source: impl Into<String>,
        timestamp: i64,
        trust: f64,
    ) -> Result<NodeId, GraphError> {
        if !(0.0..=1.0).contains(&trust) {
            return Err(GraphError::InvalidTrust(trust));
        }
        self.insert_node(Node {
            text: text.into(),
            kind: NodeKind::SourceFact {
                source: source.into(),
                timestamp,
                trust,
            },
        })
    }

    pub fn insert_rule(
        &mut self,
        text: impl Into<String>,
        token_cost: usize,
    ) -> Result<NodeId, GraphError> {
        self.insert_node(Node {
            text: text.into(),
            kind: NodeKind::Rule {
                stats: RuleStats::default(),
                token_cost,
                retired: false,
            },
        })
    }

    /// The new node is dirty from the start if one of its dependencies is stale.
    pub fn insert_derived(
        &mut self,
        text: impl Into<String>,
        timestamp: i64,
        manifest: &[NodeId],
    ) -> Result<NodeId, GraphError> {
        let deps = self.resolve_manifest(manifest)?;
        let dirty = deps.values().any(|&dep| self.is_stale(dep));
        let id = self.insert_node(Node {
            text: text.into(),
            kind: NodeKind::DerivedMemory { timestamp, dirty },
        })?;
        let ix = self.index[&id];
        for &dep in deps.values() {
            self.graph.add_edge(ix, dep, EdgeKind::DependsOn);
        }
        Ok(id)
    }

    /// Returns the ids of the derived memories that this edge made dirty, sorted.
    /// An edge that is already in the graph is not added again.
    pub fn add_edge(
        &mut self,
        from: NodeId,
        to: NodeId,
        kind: EdgeKind,
    ) -> Result<Vec<NodeId>, GraphError> {
        let Some((a, b)) = self.link(from, to, kind)? else {
            return Ok(Vec::new());
        };

        let stale = match kind {
            EdgeKind::Supersedes => self.reaching(b, EdgeKind::DependsOn),
            EdgeKind::DependsOn if self.is_stale(b) => {
                let mut stale = self.reaching(a, EdgeKind::DependsOn);
                stale.insert(a);
                stale
            }
            _ => BTreeSet::new(),
        };
        Ok(self.mark_dirty(stale))
    }

    /// Replaces all `DependsOn` edges of a derived memory. It does not clear the dirty flag.
    /// Returns the ids that became dirty because a new dependency is stale, sorted.
    pub fn replace_manifest(
        &mut self,
        id: NodeId,
        manifest: &[NodeId],
    ) -> Result<Vec<NodeId>, GraphError> {
        let ix = self.ix(id)?;
        if !self.is_derived(ix) {
            return Err(GraphError::NotDerived(id));
        }
        let deps = self.resolve_manifest(manifest)?;
        // The edges that go out of `ix` are not on a path to `ix`, so the old manifest
        // does not change the result of this check.
        let dependents = self.reaching(ix, EdgeKind::DependsOn);
        for (&dep_id, &dep) in &deps {
            if dep == ix {
                return Err(GraphError::SelfEdge(id));
            }
            if dependents.contains(&dep) {
                return Err(GraphError::Cycle {
                    kind: EdgeKind::DependsOn,
                    from: id,
                    to: dep_id,
                });
            }
        }

        self.touch(ix);
        // Only the edges of this node are examined. A removal moves a different edge
        // to the free position, so the next edge is searched again after each removal.
        while let Some(edge) = self
            .graph
            .edges(ix)
            .find(|edge| *edge.weight() == EdgeKind::DependsOn)
            .map(|edge| edge.id())
        {
            self.graph.remove_edge(edge);
        }
        for &dep in deps.values() {
            self.graph.add_edge(ix, dep, EdgeKind::DependsOn);
        }

        if !deps.values().any(|&dep| self.is_stale(dep)) {
            return Ok(Vec::new());
        }
        let mut stale = dependents;
        stale.insert(ix);
        Ok(self.mark_dirty(stale))
    }

    /// Adds the edge and changes no node state. `None` if the edge was already there.
    fn link(
        &mut self,
        from: NodeId,
        to: NodeId,
        kind: EdgeKind,
    ) -> Result<Option<(NodeIndex, NodeIndex)>, GraphError> {
        let (a, b) = (self.ix(from)?, self.ix(to)?);
        if a == b {
            return Err(GraphError::SelfEdge(from));
        }
        if self.connects(a, b, kind) {
            return Ok(None);
        }
        if kind == EdgeKind::DependsOn && !self.is_derived(a) {
            return Err(GraphError::NotDerived(from));
        }
        // `a -> b` closes a cycle only if `b` already has a path to `a`.
        let acyclic = matches!(kind, EdgeKind::DependsOn | EdgeKind::Supersedes);
        if acyclic && self.reaching(a, kind).contains(&b) {
            return Err(GraphError::Cycle { kind, from, to });
        }
        self.graph.add_edge(a, b, kind);
        self.touch(a);
        if kind == EdgeKind::Supersedes {
            self.superseded[b.index()] = true;
        }
        Ok(Some((a, b)))
    }

    #[must_use]
    pub fn has_edge(&self, from: NodeId, to: NodeId, kind: EdgeKind) -> bool {
        match (self.index.get(&from), self.index.get(&to)) {
            (Some(&a), Some(&b)) => self.connects(a, b, kind),
            _ => false,
        }
    }

    /// All edges as `(from, to, kind)`, sorted. The order does not depend on the insertion order.
    #[must_use]
    pub fn edges(&self) -> BTreeSet<(NodeId, NodeId, EdgeKind)> {
        self.graph
            .edge_references()
            .map(|edge| {
                let (from, to) = (self.id_of(edge.source()), self.id_of(edge.target()));
                (from, to, *edge.weight())
            })
            .collect()
    }

    /// The edges that start or end at the node, as `(from, to, kind)`, sorted. The cost
    /// is the number of these edges, not the size of the graph.
    pub fn edges_of(&self, id: NodeId) -> Result<Vec<(NodeId, NodeId, EdgeKind)>, GraphError> {
        let ix = self.ix(id)?;
        let outgoing = self.graph.edges_directed(ix, Direction::Outgoing);
        let incoming = self.graph.edges_directed(ix, Direction::Incoming);
        let mut edges: Vec<(NodeId, NodeId, EdgeKind)> = outgoing
            .chain(incoming)
            .map(|edge| {
                let (from, to) = (self.id_of(edge.source()), self.id_of(edge.target()));
                (from, to, *edge.weight())
            })
            .collect();
        edges.sort_unstable();
        Ok(edges)
    }

    /// The ids that the node depends on, sorted.
    pub fn manifest(&self, id: NodeId) -> Result<Vec<NodeId>, GraphError> {
        let ix = self.ix(id)?;
        let mut deps: Vec<NodeId> = self.dependencies(ix).map(|dep| self.id_of(dep)).collect();
        deps.sort_unstable();
        Ok(deps)
    }

    /// The ids of all dirty derived memories, sorted.
    #[must_use]
    pub fn dirty(&self) -> Vec<NodeId> {
        self.index
            .iter()
            .filter(|&(_, &ix)| {
                matches!(
                    self.graph[ix].kind,
                    NodeKind::DerivedMemory { dirty: true, .. }
                )
            })
            .map(|(&id, _)| id)
            .collect()
    }

    /// Refuses while a dependency is dirty or superseded: replace the manifest or clear
    /// the dependency first.
    pub fn clear_dirty(&mut self, id: NodeId) -> Result<(), GraphError> {
        let ix = self.ix(id)?;
        if !self.is_derived(ix) {
            return Err(GraphError::NotDerived(id));
        }
        let stale = self
            .dependencies(ix)
            .filter(|&dep| self.is_stale(dep))
            .map(|dep| self.id_of(dep))
            .min();
        if let Some(dependency) = stale {
            return Err(GraphError::StaleDependency {
                node: id,
                dependency,
            });
        }
        if let NodeKind::DerivedMemory { dirty, .. } = &mut self.graph[ix].kind {
            *dirty = false;
            self.touch(ix);
        }
        Ok(())
    }

    pub fn record_reward(
        &mut self,
        rule: NodeId,
        reward: f64,
        estimator: RewardEstimator,
    ) -> Result<(), GraphError> {
        let ix = self.ix(rule)?;
        match &mut self.graph[ix].kind {
            NodeKind::Rule { stats, .. } => {
                *stats = stats.record(reward, estimator)?;
                self.touch(ix);
                Ok(())
            }
            _ => Err(GraphError::NotRule(rule)),
        }
    }

    /// Takes a rule out of the playbook. The node and its statistics stay.
    pub fn retire_rule(&mut self, rule: NodeId) -> Result<(), GraphError> {
        let ix = self.ix(rule)?;
        match &mut self.graph[ix].kind {
            NodeKind::Rule { retired, .. } => {
                *retired = true;
                self.touch(ix);
                Ok(())
            }
            _ => Err(GraphError::NotRule(rule)),
        }
    }

    /// The statistics of all rules: the input for `select_ucb`.
    #[must_use]
    pub fn rule_stats(&self) -> BTreeMap<NodeId, RuleStats> {
        self.index
            .iter()
            .filter_map(|(&id, &ix)| match self.graph[ix].kind {
                NodeKind::Rule { stats, .. } => Some((id, stats)),
                _ => None,
            })
            .collect()
    }

    fn touch(&mut self, ix: NodeIndex) {
        if self.base.is_some() {
            self.changed.insert(ix);
        }
    }

    fn insert_node(&mut self, node: Node) -> Result<NodeId, GraphError> {
        let id = node.id();
        if self.index.contains_key(&id) {
            return Err(GraphError::DuplicateNode(id));
        }
        let ix = self.graph.add_node(node);
        self.index.insert(id, ix);
        self.touch(ix);
        self.ids.push(id);
        self.superseded.push(false);
        Ok(id)
    }

    fn id_of(&self, ix: NodeIndex) -> NodeId {
        self.ids[ix.index()]
    }

    fn ix(&self, id: NodeId) -> Result<NodeIndex, GraphError> {
        self.index
            .get(&id)
            .copied()
            .ok_or(GraphError::UnknownNode(id))
    }

    fn resolve_manifest(
        &self,
        manifest: &[NodeId],
    ) -> Result<BTreeMap<NodeId, NodeIndex>, GraphError> {
        if manifest.is_empty() {
            return Err(GraphError::EmptyManifest);
        }
        manifest.iter().map(|&id| Ok((id, self.ix(id)?))).collect()
    }

    fn is_derived(&self, ix: NodeIndex) -> bool {
        matches!(self.graph[ix].kind, NodeKind::DerivedMemory { .. })
    }

    fn connects(&self, a: NodeIndex, b: NodeIndex, kind: EdgeKind) -> bool {
        self.graph
            .edges_connecting(a, b)
            .any(|edge| *edge.weight() == kind)
    }

    fn dependencies(&self, ix: NodeIndex) -> impl Iterator<Item = NodeIndex> + '_ {
        self.graph
            .edges(ix)
            .filter(|edge| *edge.weight() == EdgeKind::DependsOn)
            .map(|edge| edge.target())
    }

    fn is_stale(&self, ix: NodeIndex) -> bool {
        self.superseded[ix.index()]
            || matches!(
                self.graph[ix].kind,
                NodeKind::DerivedMemory { dirty: true, .. }
            )
    }

    /// All nodes that have a path of `kind` edges to `start`. Breadth-first.
    fn reaching(&self, start: NodeIndex, kind: EdgeKind) -> BTreeSet<NodeIndex> {
        let mut seen = BTreeSet::new();
        let mut queue = VecDeque::from([start]);
        while let Some(ix) = queue.pop_front() {
            for edge in self.graph.edges_directed(ix, Direction::Incoming) {
                if *edge.weight() == kind && seen.insert(edge.source()) {
                    queue.push_back(edge.source());
                }
            }
        }
        seen
    }

    fn mark_dirty(&mut self, nodes: BTreeSet<NodeIndex>) -> Vec<NodeId> {
        let mut marked = Vec::new();
        for ix in nodes {
            if let NodeKind::DerivedMemory { dirty, .. } = &mut self.graph[ix].kind {
                if !*dirty {
                    *dirty = true;
                    self.touch(ix);
                    marked.push(self.ids[ix.index()]);
                }
            }
        }
        marked.sort_unstable();
        marked
    }
}

#[cfg(test)]
mod tests;
