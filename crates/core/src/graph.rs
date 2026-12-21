use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use petgraph::graph::NodeIndex;
use thiserror::Error;

use crate::bandit::{BanditError, RewardEstimator, RuleStats};
use crate::id::NodeId;
use crate::node::{EdgeKind, Node, NodeKind};
use crate::ordered_index::OrderedIndex;

mod bulk;
mod pages;
mod queries;
mod snapshot;

pub use bulk::DerivedReplacement;
pub use queries::RecomputeTarget;
pub use snapshot::{GraphBase, GraphDelta, GraphSnapshot};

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
    #[error("node {node} cannot cite {cited}, which is not in its manifest")]
    NotInManifest { node: NodeId, cited: NodeId },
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
    graph: pages::Pages,
    index: OrderedIndex<NodeId, NodeIndex>,
    // Clones share the baseline but have separate sets of modified nodes.
    base: Option<GraphBase>,
    changed: Arc<BTreeSet<NodeIndex>>,
}

impl EvidenceGraph {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.graph.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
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
        .map(|(id, _)| id)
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
        .map(|(id, _)| id)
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
        let (id, ix) = self.insert_node(Node {
            text: text.into(),
            kind: NodeKind::DerivedMemory { timestamp, dirty },
        })?;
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
            EdgeKind::Supersedes
                if self.graph.incoming(b).len() >= self.len().div_ceil(pages::PAGE_SIZE) =>
            {
                return Ok(self.invalidate_dense(b));
            }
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

    /// Tells which dependencies the text of a derived memory uses. A context must take
    /// only these with the node. The full manifest still makes the node dirty.
    ///
    /// The new citations replace the old ones. If they are the full manifest, the graph
    /// adds no edge.
    pub fn cite(&mut self, id: NodeId, cited: &[NodeId]) -> Result<(), GraphError> {
        let ix = self.ix(id)?;
        if !self.is_derived(ix) {
            return Err(GraphError::NotDerived(id));
        }
        let cited = self.resolve_manifest(cited)?;
        let manifest: BTreeSet<NodeIndex> = self.dependencies(ix).collect();
        if let Some((&cited, _)) = cited.iter().find(|(_, dep)| !manifest.contains(dep)) {
            return Err(GraphError::NotInManifest { node: id, cited });
        }

        self.touch(ix);
        self.graph.remove_manifest(ix);
        for &dep in &manifest {
            self.graph.add_edge(ix, dep, EdgeKind::DependsOn);
        }
        if cited.len() < manifest.len() {
            for &dep in cited.values() {
                self.graph.add_edge(ix, dep, EdgeKind::Cites);
            }
        }
        Ok(())
    }

    /// Replaces all `DependsOn` edges of a derived memory and removes its citations. It
    /// does not clear the dirty flag.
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
        self.graph.remove_manifest(ix);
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
        if kind == EdgeKind::Cites && !self.connects(a, b, EdgeKind::DependsOn) {
            return Err(GraphError::NotInManifest {
                node: from,
                cited: to,
            });
        }
        // `a -> b` closes a cycle only if `b` already has a path to `a`.
        let acyclic = matches!(kind, EdgeKind::DependsOn | EdgeKind::Supersedes);
        if acyclic && self.reaching(a, kind).contains(&b) {
            return Err(GraphError::Cycle { kind, from, to });
        }
        self.graph.add_edge(a, b, kind);
        self.touch(a);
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
            .node_indices()
            .flat_map(|ix| self.outgoing(ix))
            .collect()
    }

    fn outgoing(&self, ix: NodeIndex) -> impl Iterator<Item = (NodeId, NodeId, EdgeKind)> + '_ {
        let id = self.id_of(ix);
        self.graph
            .outgoing(ix)
            .iter()
            .map(move |&(to, kind)| (id, self.id_of(to), kind))
    }

    /// The edges that start or end at this node, sorted.
    pub fn edges_of(&self, id: NodeId) -> Result<Vec<(NodeId, NodeId, EdgeKind)>, GraphError> {
        let ix = self.ix(id)?;
        let incoming = self
            .graph
            .incoming(ix)
            .iter()
            .map(|&(from, kind)| (self.id_of(from), id, kind));
        let mut edges: Vec<_> = self.outgoing(ix).chain(incoming).collect();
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

    /// The dependencies that the text of the node uses, sorted. It is the full manifest
    /// if the node has no `Cites` edge.
    pub fn citations(&self, id: NodeId) -> Result<Vec<NodeId>, GraphError> {
        let ix = self.ix(id)?;
        let mut cited: Vec<NodeId> = self
            .graph
            .outgoing(ix)
            .iter()
            .filter(|(_, kind)| *kind == EdgeKind::Cites)
            .map(|&(to, _)| self.id_of(to))
            .collect();
        if cited.is_empty() {
            return self.manifest(id);
        }
        cited.sort_unstable();
        Ok(cited)
    }

    /// The ids of the derived memories that depend on the node, directly or not.
    pub fn dependents(&self, id: NodeId) -> Result<BTreeSet<NodeId>, GraphError> {
        let above = self.reaching(self.ix(id)?, EdgeKind::DependsOn);
        Ok(above.into_iter().map(|ix| self.id_of(ix)).collect())
    }

    /// The ids of all dirty derived memories, sorted.
    #[must_use]
    pub fn dirty(&self) -> Vec<NodeId> {
        let mut ids: Vec<_> = self
            .graph
            .dirty_indices()
            .map(|ix| self.id_of(ix))
            .collect();
        ids.sort_unstable();
        ids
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
        if self.is_dirty(ix) {
            self.graph.set_dirty(ix, false);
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
            Arc::make_mut(&mut self.changed).insert(ix);
        }
    }

    fn insert_node(&mut self, node: Node) -> Result<(NodeId, NodeIndex), GraphError> {
        let id = node.id();
        if self.index.contains_key(&id) {
            return Err(GraphError::DuplicateNode(id));
        }
        let ix = self.graph.push(id, node);
        self.index.insert(id, ix);
        self.touch(ix);
        Ok((id, ix))
    }

    fn id_of(&self, ix: NodeIndex) -> NodeId {
        self.graph.id(ix)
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
        self.graph.outgoing(a).contains(&(b, kind))
    }

    fn dependencies(&self, ix: NodeIndex) -> impl Iterator<Item = NodeIndex> + '_ {
        self.graph
            .outgoing(ix)
            .iter()
            .filter_map(|&(to, kind)| (kind == EdgeKind::DependsOn).then_some(to))
    }

    fn is_stale(&self, ix: NodeIndex) -> bool {
        self.graph.superseded(ix)
            || matches!(
                self.graph[ix].kind,
                NodeKind::DerivedMemory { dirty: true, .. }
            )
    }

    /// All nodes that have a path of `kind` edges to `start`. Breadth-first.
    fn reaching(&self, start: NodeIndex, kind: EdgeKind) -> BTreeSet<NodeIndex> {
        self.reaching_many(VecDeque::from([start]), kind)
    }

    fn reaching_many(&self, mut queue: VecDeque<NodeIndex>, kind: EdgeKind) -> BTreeSet<NodeIndex> {
        let mut seen = BTreeSet::new();
        while let Some(ix) = queue.pop_front() {
            for &(from, relation) in self.graph.incoming(ix) {
                if relation == kind && seen.insert(from) {
                    queue.push_back(from);
                }
            }
        }
        seen
    }

    // For a large fan-out the bit set needs at most one word per
    // incoming edge. Use the sparse walk for small edits.
    fn invalidate_dense(&mut self, root: NodeIndex) -> Vec<NodeId> {
        let mut visited = vec![0_u64; self.len().div_ceil(pages::PAGE_SIZE)];
        let mut queue = VecDeque::from([root]);
        while let Some(ix) = queue.pop_front() {
            for &(user, kind) in self.graph.incoming(ix) {
                if kind != EdgeKind::DependsOn {
                    continue;
                }
                let word = &mut visited[user.index() / pages::PAGE_SIZE];
                let mask = 1_u64 << (user.index() % pages::PAGE_SIZE);
                if *word & mask == 0 {
                    *word |= mask;
                    queue.push_back(user);
                }
            }
        }
        let nodes = visited
            .into_iter()
            .enumerate()
            .flat_map(|(page, bits)| pages::mask_indices(page, bits));
        self.mark_dirty(nodes)
    }

    fn mark_dirty(&mut self, nodes: impl IntoIterator<Item = NodeIndex>) -> Vec<NodeId> {
        let mut marked = Vec::new();
        for ix in nodes {
            if self.is_derived(ix) && !self.is_dirty(ix) {
                self.graph.set_dirty(ix, true);
                self.touch(ix);
                marked.push(self.id_of(ix));
            }
        }
        marked.sort_unstable();
        marked
    }
}

#[cfg(test)]
mod tests;
