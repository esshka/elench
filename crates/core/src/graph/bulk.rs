//! Independent replacements. All edges start at fresh nodes and end at
//! existing nodes. Validate the entire group before changing either index.

use std::collections::VecDeque;

use smallvec::SmallVec;

use super::{
    EdgeKind, EvidenceGraph, GraphError, Node, NodeId, NodeIndex, NodeKind, RecomputeTarget,
};

/// A new version of a scheduled output. Inputs must be current when the
/// group is applied. Publish a group before using one of its new IDs.
#[derive(Clone)]
pub struct DerivedReplacement {
    previous: RecomputeTarget,
    node: Node,
    id: NodeId,
    inputs: Vec<NodeId>,
}

impl DerivedReplacement {
    #[must_use]
    pub fn new(
        previous: RecomputeTarget,
        text: String,
        timestamp: i64,
        mut inputs: Vec<NodeId>,
    ) -> Self {
        inputs.sort_unstable();
        inputs.dedup();
        let node = Node {
            text,
            kind: NodeKind::DerivedMemory {
                timestamp,
                dirty: false,
            },
        };
        Self {
            previous,
            id: node.id(),
            node,
            inputs,
        }
    }

    #[must_use]
    pub fn id(&self) -> NodeId {
        self.id
    }

    #[must_use]
    pub fn previous_id(&self) -> NodeId {
        self.previous.id()
    }
}

impl EvidenceGraph {
    /// Replace distinct outputs together. Consume the group only on success.
    /// The graph keeps each old version and its original dependencies.
    pub fn replace_derived_batch(
        &mut self,
        group: &mut Vec<DerivedReplacement>,
    ) -> Result<(), GraphError> {
        if group.is_empty() {
            return Ok(());
        }
        let mut all_dirty = true;
        let mut previous = Vec::with_capacity(group.len());
        let mut additions = Vec::with_capacity(group.len());
        for (offset, item) in group.iter().enumerate() {
            let old = item.previous.ix;
            if old.index() >= self.len() || self.id_of(old) != item.previous_id() {
                return Err(GraphError::UnknownNode(item.previous_id()));
            }
            if self.graph.superseded(old) {
                return Err(GraphError::StaleDependency {
                    node: item.id,
                    dependency: item.previous_id(),
                });
            }
            all_dirty &= self.is_dirty(old);
            previous.push(old);
            additions.push((item.id, NodeIndex::new(self.len() + offset)));
        }
        previous.sort_unstable();
        if let Some(pair) = previous.windows(2).find(|p| p[0] == p[1]) {
            return Err(GraphError::DuplicateNode(self.id_of(pair[0])));
        }
        additions.sort_unstable_by_key(|p| p.0);
        let mut last = None;
        for &(id, _) in &additions {
            if last == Some(id) || self.index.contains_key(&id) {
                return Err(GraphError::DuplicateNode(id));
            }
            last = Some(id);
        }

        // No input can be a new node or a version that this group replaces.
        // Thus no DependsOn or Supersedes edge can close a cycle.
        let mut manifests = Vec::with_capacity(group.len());
        for item in group.iter() {
            if item.inputs.is_empty() {
                return Err(GraphError::EmptyManifest);
            }
            let mut deps = SmallVec::<[NodeIndex; 2]>::new();
            for &id in &item.inputs {
                let dep = self.ix(id)?;
                if self.is_stale(dep) || (!all_dirty && previous.binary_search(&dep).is_ok()) {
                    return Err(GraphError::StaleDependency {
                        node: item.id,
                        dependency: id,
                    });
                }
                deps.push(dep);
            }
            manifests.push(deps);
        }

        for (item, deps) in group.drain(..).zip(manifests) {
            let ix = self.graph.push(item.id, item.node);
            self.touch(ix);
            for dep in deps {
                self.graph.add_edge(ix, dep, EdgeKind::DependsOn);
            }
            self.graph
                .add_edge(ix, item.previous.ix, EdgeKind::Supersedes);
        }
        for (id, ix) in additions {
            self.index.insert(id, ix);
        }

        // Walk the union once, even if several outputs have the same users.
        let users = self.reaching_many(VecDeque::from(previous), EdgeKind::DependsOn);
        self.mark_dirty(users);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_matches_individual_writes_and_deltas_for_shared_users() {
        let mut graph = EvidenceGraph::new();
        let source = graph.insert_fact("a", "d", 1, 1.0).unwrap();
        let old: Vec<_> = (0..300)
            .map(|i| graph.insert_derived(format!("v{i}"), 1, &[source]).unwrap())
            .collect();
        let sum = graph.insert_derived("sum", 1, &old).unwrap();
        let new = graph.insert_fact("b", "d", 2, 1.0).unwrap();
        graph.add_edge(new, source, EdgeKind::Supersedes).unwrap();
        let plan = graph.recompute_batch();
        assert_eq!(plan.last().unwrap().id(), sum);
        let base = graph.track_changes();
        let mut reference = graph.clone();
        let mut group = Vec::new();
        for (i, target) in plan[..old.len()].iter().enumerate() {
            let text = format!("new {i}");
            let id = reference.insert_derived(text.clone(), 2, &[new]).unwrap();
            reference
                .add_edge(id, target.id(), EdgeKind::Supersedes)
                .unwrap();
            let edit = DerivedReplacement::new(*target, text, 2, vec![new, new]);
            assert_eq!(edit.id(), id);
            group.push(edit);
        }
        graph.replace_derived_batch(&mut group).unwrap();
        assert!(group.is_empty());
        assert_eq!(graph.recompute_order(), [sum]);
        assert_eq!(graph.snapshot(), reference.snapshot());
        assert_eq!(graph.changes_since(&base), reference.changes_since(&base));
        assert_eq!(graph.changes_since(&base).unwrap().nodes.len(), old.len());
    }

    #[test]
    fn invalid_last_edit_keeps_the_entire_group_and_graph() {
        let mut graph = EvidenceGraph::new();
        let old = graph.insert_fact("old", "d", 0, 1.0).unwrap();
        graph.insert_derived("one", 0, &[old]).unwrap();
        graph.insert_derived("two", 0, &[old]).unwrap();
        let new = graph.insert_fact("new", "d", 1, 1.0).unwrap();
        graph.add_edge(new, old, EdgeKind::Supersedes).unwrap();
        let targets = graph.recompute_batch();
        let base = graph.track_changes();
        let before = graph.snapshot();
        let first = DerivedReplacement::new(targets[0], "A".into(), 2, vec![new]);
        for invalid in [
            DerivedReplacement::new(targets[1], "B".into(), 2, vec![]),
            DerivedReplacement::new(targets[1], "B".into(), 2, vec![old]),
            DerivedReplacement::new(targets[1], "B".into(), 2, vec![first.id()]),
            DerivedReplacement::new(targets[1], "B".into(), 2, vec![targets[0].id()]),
            DerivedReplacement::new(targets[1], "A".into(), 2, vec![new]),
            DerivedReplacement::new(targets[1], "one".into(), 0, vec![new]),
            DerivedReplacement::new(targets[0], "B".into(), 2, vec![new]),
        ] {
            let mut group = vec![first.clone(), invalid];
            assert!(graph.replace_derived_batch(&mut group).is_err());
            assert_eq!(group.len(), 2);
            assert_eq!(graph.snapshot(), before);
            assert!(graph.changes_since(&base).unwrap().nodes.is_empty());
        }
        graph
            .replace_derived_batch(&mut vec![first.clone()])
            .unwrap();
        let mut stale = vec![DerivedReplacement::new(
            targets[0],
            "C".into(),
            3,
            vec![new],
        )];
        assert!(graph.replace_derived_batch(&mut stale).is_err());
    }
}
