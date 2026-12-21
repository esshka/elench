use super::*;
use crate::bandit::RewardEstimator::SampleMean;

/// A graph with each node kind, each edge kind, a dirty node, a cleared node and a rule
/// with trials. `flipped` changes the insertion order only.
fn sample(flipped: bool) -> EvidenceGraph {
    let mut graph = EvidenceGraph::new();
    let (old, other) = if flipped {
        let other = graph.insert_fact("other", "web", 2, 0.4).unwrap();
        (graph.insert_fact("old", "user", 1, 0.9).unwrap(), other)
    } else {
        (
            graph.insert_fact("old", "user", 1, 0.9).unwrap(),
            graph.insert_fact("other", "web", 2, 0.4).unwrap(),
        )
    };
    let stale = derived(&mut graph, "stale", &[old]);
    let cleared = derived(&mut graph, "cleared", &[old, other]);
    let rule = graph.insert_rule("cite the source", 12).unwrap();
    let new = graph.insert_fact("new", "user", 3, 1.0).unwrap();

    let mut links = vec![
        (new, old, EdgeKind::Supersedes),
        (other, new, EdgeKind::Supports),
        (other, old, EdgeKind::Contradicts),
    ];
    if flipped {
        links.reverse();
    }
    for (from, to, kind) in links {
        graph.add_edge(from, to, kind).unwrap();
    }
    graph.replace_manifest(cleared, &[new, other]).unwrap();
    graph.clear_dirty(cleared).unwrap();
    graph.record_reward(rule, 1.0, SampleMean).unwrap();
    graph.record_reward(rule, 0.5, SampleMean).unwrap();

    assert_eq!(graph.dirty(), vec![stale]);
    graph
}

#[test]
fn restore_gives_the_same_snapshot() {
    let snapshot = sample(false).snapshot();
    let restored = EvidenceGraph::restore(&snapshot).unwrap();
    assert_eq!(restored.snapshot(), snapshot);
}

#[test]
fn restore_keeps_the_state_of_each_node() {
    let graph = sample(false);
    let restored = EvidenceGraph::restore(&graph.snapshot()).unwrap();

    assert_eq!(restored.dirty(), graph.dirty());
    assert_eq!(restored.dirty().len(), 1);
    assert_eq!(restored.rule_stats(), graph.rule_stats());
    assert_eq!(restored.rule_stats().values().next().unwrap().trials, 2);
    assert_eq!(restored.edges(), graph.edges());
}

#[test]
fn the_insertion_order_does_not_change_the_snapshot() {
    assert_eq!(sample(false).snapshot(), sample(true).snapshot());
}

#[test]
fn snapshot_nodes_are_sorted_by_id() {
    let snapshot = sample(false).snapshot();
    let ids: Vec<NodeId> = snapshot.nodes.iter().map(Node::id).collect();
    assert_eq!(ids, sorted(ids.clone()));
    assert_eq!(snapshot.edges, {
        let mut edges = snapshot.edges.clone();
        edges.sort_unstable();
        edges
    });
}

#[test]
fn a_restored_graph_obeys_the_same_rules() {
    let graph = sample(false);
    let mut restored = EvidenceGraph::restore(&graph.snapshot()).unwrap();
    let stale = graph.dirty()[0];

    assert!(matches!(
        restored.clear_dirty(stale),
        Err(GraphError::StaleDependency { .. })
    ));
    assert!(is_acyclic(&restored, EdgeKind::DependsOn));
    assert!(is_acyclic(&restored, EdgeKind::Supersedes));
}

#[test]
fn restore_rejects_a_node_that_is_there_twice() {
    let mut snapshot = sample(false).snapshot();
    let first = snapshot.nodes[0].clone();
    snapshot.nodes.push(first.clone());

    assert_eq!(
        EvidenceGraph::restore(&snapshot).err(),
        Some(GraphError::DuplicateNode(first.id()))
    );
}

#[test]
fn restore_rejects_an_edge_to_an_unknown_node() {
    let mut snapshot = sample(false).snapshot();
    let known = snapshot.nodes[0].id();
    snapshot.edges.push((known, UNKNOWN, EdgeKind::Supports));

    assert_eq!(
        EvidenceGraph::restore(&snapshot).err(),
        Some(GraphError::UnknownNode(UNKNOWN))
    );
}

#[test]
fn restore_rejects_a_cycle() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let d1 = derived(&mut graph, "d1", &[a]);
    let d2 = derived(&mut graph, "d2", &[d1]);
    let mut snapshot = graph.snapshot();
    snapshot.edges.push((d1, d2, EdgeKind::DependsOn));

    assert!(matches!(
        EvidenceGraph::restore(&snapshot),
        Err(GraphError::Cycle {
            kind: EdgeKind::DependsOn,
            ..
        })
    ));
}

#[test]
fn restore_rejects_a_derived_memory_without_a_manifest() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    derived(&mut graph, "d", &[a]);
    let mut snapshot = graph.snapshot();
    snapshot.edges.clear();

    assert_eq!(
        EvidenceGraph::restore(&snapshot).err(),
        Some(GraphError::EmptyManifest)
    );
}

#[test]
fn restore_rejects_a_bad_trust() {
    let mut graph = EvidenceGraph::new();
    fact(&mut graph, "a");
    let mut snapshot = graph.snapshot();
    if let NodeKind::SourceFact { trust, .. } = &mut snapshot.nodes[0].kind {
        *trust = 2.0;
    }

    assert_eq!(
        EvidenceGraph::restore(&snapshot).err(),
        Some(GraphError::InvalidTrust(2.0))
    );
}

#[test]
fn restore_rejects_a_rule_mean_that_is_not_in_the_unit_interval() {
    let mut graph = EvidenceGraph::new();
    graph.insert_rule("Cite the source.", 4).unwrap();
    assert!(EvidenceGraph::restore(&graph.snapshot()).is_ok());

    for bad in [1.5, -0.1, f64::NAN] {
        let mut snapshot = graph.snapshot();
        if let NodeKind::Rule { stats, .. } = &mut snapshot.nodes[0].kind {
            stats.mean = bad;
        }
        assert!(matches!(
            EvidenceGraph::restore(&snapshot),
            Err(GraphError::InvalidRuleMean(_))
        ));
    }
}

#[test]
fn restore_and_a_change_set_keep_the_citations() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");
    let d = derived(&mut graph, "d", &[a, b]);
    let base = graph.track_changes();
    graph.cite(d, &[b]).unwrap();

    let restored = EvidenceGraph::restore(&graph.snapshot()).unwrap();
    assert_eq!(restored.citations(d), Ok(vec![b]));
    let changes = graph.changes_since(&base).unwrap();
    assert_eq!(changes.nodes.len(), 1);
    assert!(changes.edges.contains(&(d, b, EdgeKind::Cites)));
}
