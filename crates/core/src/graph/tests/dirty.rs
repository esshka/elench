use super::*;

#[test]
fn supersede_marks_all_transitive_dependents() {
    let mut graph = EvidenceGraph::new();
    let old = fact(&mut graph, "old");
    let other = fact(&mut graph, "other");
    let d1 = derived(&mut graph, "d1", &[old]);
    let d2 = derived(&mut graph, "d2", &[d1]);
    let d3 = derived(&mut graph, "d3", &[d2, other]);
    let unrelated = derived(&mut graph, "unrelated", &[other]);
    let new = fact(&mut graph, "new");

    let marked = supersede(&mut graph, new, old);

    assert_eq!(marked, sorted(vec![d1, d2, d3]));
    assert_eq!(graph.dirty(), sorted(vec![d1, d2, d3]));
    assert!(!is_dirty(&graph, unrelated));
}

#[test]
fn supersede_marks_a_shared_dependent_one_time() {
    let mut graph = EvidenceGraph::new();
    let old = fact(&mut graph, "old");
    let left = derived(&mut graph, "left", &[old]);
    let right = derived(&mut graph, "right", &[old]);
    let join = derived(&mut graph, "join", &[left, right]);
    let new = fact(&mut graph, "new");

    assert_eq!(
        supersede(&mut graph, new, old),
        sorted(vec![left, right, join])
    );
}

#[test]
fn supersede_reports_only_the_nodes_that_became_dirty() {
    let mut graph = EvidenceGraph::new();
    let old = fact(&mut graph, "old");
    let d1 = derived(&mut graph, "d1", &[old]);
    let d2 = derived(&mut graph, "d2", &[d1]);
    let new = fact(&mut graph, "new");
    let newer = fact(&mut graph, "newer");

    supersede(&mut graph, new, old);
    graph.replace_manifest(d1, &[new]).unwrap();
    graph.clear_dirty(d1).unwrap();

    assert_eq!(supersede(&mut graph, newer, new), vec![d1]);
    assert_eq!(graph.dirty(), sorted(vec![d1, d2]));
}

#[test]
fn supersede_of_a_derived_memory_marks_its_dependents_only() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let old = derived(&mut graph, "old", &[a]);
    let child = derived(&mut graph, "child", &[old]);
    let new = derived(&mut graph, "new", &[a]);

    assert_eq!(supersede(&mut graph, new, old), vec![child]);
    assert!(!is_dirty(&graph, old));
}

#[test]
fn supports_and_contradicts_mark_nothing() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");
    derived(&mut graph, "d", &[a]);

    assert_eq!(graph.add_edge(b, a, EdgeKind::Supports), Ok(vec![]));
    assert_eq!(graph.add_edge(b, a, EdgeKind::Contradicts), Ok(vec![]));
    assert!(graph.dirty().is_empty());
}

#[test]
fn a_derived_memory_on_a_superseded_fact_starts_dirty() {
    let mut graph = EvidenceGraph::new();
    let old = fact(&mut graph, "old");
    let new = fact(&mut graph, "new");
    supersede(&mut graph, new, old);

    let d = derived(&mut graph, "d", &[old]);
    assert!(is_dirty(&graph, d));
}

#[test]
fn a_derived_memory_on_a_dirty_node_starts_dirty() {
    let mut graph = EvidenceGraph::new();
    let old = fact(&mut graph, "old");
    let d1 = derived(&mut graph, "d1", &[old]);
    let new = fact(&mut graph, "new");
    supersede(&mut graph, new, old);

    let d2 = derived(&mut graph, "d2", &[d1]);
    assert!(is_dirty(&graph, d2));
}

#[test]
fn a_depends_on_edge_to_a_stale_node_marks_the_source_and_its_dependents() {
    let mut graph = EvidenceGraph::new();
    let fresh = fact(&mut graph, "fresh");
    let old = fact(&mut graph, "old");
    let new = fact(&mut graph, "new");
    supersede(&mut graph, new, old);
    let d1 = derived(&mut graph, "d1", &[fresh]);
    let d2 = derived(&mut graph, "d2", &[d1]);

    let marked = graph.add_edge(d1, old, EdgeKind::DependsOn).unwrap();
    assert_eq!(marked, sorted(vec![d1, d2]));
}

#[test]
fn clear_dirty_refuses_while_a_dependency_is_superseded() {
    let mut graph = EvidenceGraph::new();
    let old = fact(&mut graph, "old");
    let d = derived(&mut graph, "d", &[old]);
    let new = fact(&mut graph, "new");
    supersede(&mut graph, new, old);

    assert_eq!(
        graph.clear_dirty(d),
        Err(GraphError::StaleDependency {
            node: d,
            dependency: old
        })
    );
    assert!(is_dirty(&graph, d));
}

#[test]
fn clear_dirty_refuses_while_a_dependency_is_dirty() {
    let mut graph = EvidenceGraph::new();
    let old = fact(&mut graph, "old");
    let d1 = derived(&mut graph, "d1", &[old]);
    let d2 = derived(&mut graph, "d2", &[d1]);
    let new = fact(&mut graph, "new");
    supersede(&mut graph, new, old);

    assert_eq!(
        graph.clear_dirty(d2),
        Err(GraphError::StaleDependency {
            node: d2,
            dependency: d1
        })
    );
    assert!(is_dirty(&graph, d2));
}

#[test]
fn clear_dirty_goes_up_the_chain_after_the_manifest_is_replaced() {
    let mut graph = EvidenceGraph::new();
    let old = fact(&mut graph, "old");
    let d1 = derived(&mut graph, "d1", &[old]);
    let d2 = derived(&mut graph, "d2", &[d1]);
    let new = fact(&mut graph, "new");
    supersede(&mut graph, new, old);

    assert_eq!(graph.replace_manifest(d1, &[new]), Ok(vec![]));
    assert_eq!(graph.clear_dirty(d1), Ok(()));
    assert_eq!(graph.clear_dirty(d2), Ok(()));
    assert!(graph.dirty().is_empty());
}

#[test]
fn clear_dirty_rejects_nodes_that_are_not_derived() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");

    assert_eq!(graph.clear_dirty(a), Err(GraphError::NotDerived(a)));
    assert_eq!(
        graph.clear_dirty(UNKNOWN),
        Err(GraphError::UnknownNode(UNKNOWN))
    );
}

#[test]
fn replace_manifest_replaces_all_depends_on_edges() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");
    let c = fact(&mut graph, "c");
    let d = derived(&mut graph, "d", &[a, b]);
    graph.add_edge(a, d, EdgeKind::Supports).unwrap();

    assert_eq!(graph.replace_manifest(d, &[c, b, c]), Ok(vec![]));

    assert_eq!(graph.manifest(d), Ok(sorted(vec![b, c])));
    assert!(!graph.has_edge(d, a, EdgeKind::DependsOn));
    assert!(graph.has_edge(a, d, EdgeKind::Supports));
}

#[test]
fn replace_manifest_keeps_the_edges_of_other_nodes() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");
    let d1 = derived(&mut graph, "d1", &[a]);
    let d2 = derived(&mut graph, "d2", &[a, d1]);

    graph.replace_manifest(d1, &[b]).unwrap();

    assert_eq!(graph.manifest(d1), Ok(vec![b]));
    assert_eq!(graph.manifest(d2), Ok(sorted(vec![a, d1])));
}

#[test]
fn replace_manifest_does_not_clear_the_dirty_flag() {
    let mut graph = EvidenceGraph::new();
    let old = fact(&mut graph, "old");
    let d = derived(&mut graph, "d", &[old]);
    let new = fact(&mut graph, "new");
    supersede(&mut graph, new, old);

    graph.replace_manifest(d, &[new]).unwrap();
    assert!(is_dirty(&graph, d));
}

#[test]
fn replace_manifest_with_a_stale_dependency_marks_the_node_and_its_dependents() {
    let mut graph = EvidenceGraph::new();
    let fresh = fact(&mut graph, "fresh");
    let old = fact(&mut graph, "old");
    let new = fact(&mut graph, "new");
    supersede(&mut graph, new, old);
    let d1 = derived(&mut graph, "d1", &[fresh]);
    let d2 = derived(&mut graph, "d2", &[d1]);

    assert_eq!(graph.replace_manifest(d1, &[old]), Ok(sorted(vec![d1, d2])));
}

#[test]
fn replace_manifest_rejects_a_cycle_and_changes_nothing() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let d1 = derived(&mut graph, "d1", &[a]);
    let d2 = derived(&mut graph, "d2", &[d1]);
    let d3 = derived(&mut graph, "d3", &[d2]);
    let edges_before = graph.edges();

    assert_eq!(
        graph.replace_manifest(d1, &[a, d3]),
        Err(GraphError::Cycle {
            kind: EdgeKind::DependsOn,
            from: d1,
            to: d3
        })
    );
    assert_eq!(
        graph.replace_manifest(d1, &[d1]),
        Err(GraphError::SelfEdge(d1))
    );
    assert_eq!(graph.edges(), edges_before);
    assert!(is_acyclic(&graph, EdgeKind::DependsOn));
}

#[test]
fn replace_manifest_rejects_bad_input_and_changes_nothing() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let d = derived(&mut graph, "d", &[a]);
    let edges_before = graph.edges();

    assert_eq!(
        graph.replace_manifest(d, &[]),
        Err(GraphError::EmptyManifest)
    );
    assert_eq!(
        graph.replace_manifest(d, &[a, UNKNOWN]),
        Err(GraphError::UnknownNode(UNKNOWN))
    );
    assert_eq!(
        graph.replace_manifest(a, &[d]),
        Err(GraphError::NotDerived(a))
    );
    assert_eq!(
        graph.replace_manifest(UNKNOWN, &[a]),
        Err(GraphError::UnknownNode(UNKNOWN))
    );
    assert_eq!(graph.edges(), edges_before);
}

#[test]
fn insertion_order_does_not_change_the_outputs() {
    fn build(flipped: bool) -> (EvidenceGraph, Vec<NodeId>, NodeId) {
        let mut graph = EvidenceGraph::new();
        let (f1, f2) = if flipped {
            let f2 = fact(&mut graph, "f2");
            (fact(&mut graph, "f1"), f2)
        } else {
            (fact(&mut graph, "f1"), fact(&mut graph, "f2"))
        };
        let new = fact(&mut graph, "f1 v2");
        let (d1, d3) = if flipped {
            let d3 = derived(&mut graph, "d3", &[f2]);
            (derived(&mut graph, "d1", &[f1]), d3)
        } else {
            (
                derived(&mut graph, "d1", &[f1]),
                derived(&mut graph, "d3", &[f2]),
            )
        };
        let manifest = if flipped { [f2, d1] } else { [d1, f2] };
        let d2 = derived(&mut graph, "d2", &manifest);
        if flipped {
            graph.add_edge(d3, d2, EdgeKind::DependsOn).unwrap();
            graph.add_edge(d3, d1, EdgeKind::DependsOn).unwrap();
        } else {
            graph.add_edge(d3, d1, EdgeKind::DependsOn).unwrap();
            graph.add_edge(d3, d2, EdgeKind::DependsOn).unwrap();
        }
        let marked = supersede(&mut graph, new, f1);
        (graph, marked, d3)
    }

    let (plain, plain_marked, d3) = build(false);
    let (flipped, flipped_marked, _) = build(true);

    assert_eq!(plain_marked.len(), 3);
    assert_eq!(plain_marked, flipped_marked);
    assert_eq!(plain.dirty(), flipped.dirty());
    assert_eq!(plain.manifest(d3), flipped.manifest(d3));
    assert_eq!(plain.edges(), flipped.edges());
}

#[test]
fn dirty_masks_and_adjacency_are_isolated_across_versions() {
    let mut original = EvidenceGraph::new();
    let source = fact(&mut original, "source");
    let other = fact(&mut original, "other");
    let keys: Vec<_> = (0..140)
        .map(|i| derived(&mut original, &format!("node {i}"), &[source]))
        .collect();
    let before = original.snapshot();
    let base = original.track_changes();
    let mut fork = original.clone();
    let replacement = fact(&mut fork, "replacement");
    supersede(&mut fork, replacement, source);
    let mut clean = fork.clone();
    for &key in &keys {
        clean.replace_manifest(key, &[other]).unwrap();
        clean.clear_dirty(key).unwrap();
    }
    assert_eq!(fork.dirty(), sorted(keys.clone()));
    assert_eq!(fork.recompute_order(), sorted(keys.clone()));
    assert!(clean.dirty().is_empty());
    assert!(original.dirty().is_empty());
    assert_eq!(original.snapshot(), before);
    assert!(original.changes_since(&base).unwrap().nodes.is_empty());
    assert_eq!(
        fork.changes_since(&base).unwrap().nodes.len(),
        keys.len() + 1
    );
    assert_eq!(fork.edges_of(source).unwrap().len(), keys.len() + 1);
    assert_eq!(clean.edges_of(source).unwrap().len(), 1);
    assert_eq!(clean.edges_of(other).unwrap().len(), keys.len());
    let mut reopened = EvidenceGraph::restore(&fork.snapshot()).unwrap();
    assert_eq!(reopened.dirty(), fork.dirty());
    reopened.replace_manifest(keys[63], &[other]).unwrap();
    reopened.clear_dirty(keys[63]).unwrap();
    assert_eq!(reopened.dirty().len(), keys.len() - 1);
    assert_eq!(fork.dirty().len(), keys.len());
}

#[test]
fn dense_walk_matches_the_sparse_walk_on_shared_and_replaced_inputs() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");
    let independent = derived(&mut graph, "independent", &[b]);
    graph.add_edge(independent, a, EdgeKind::Supports).unwrap();
    let items: Vec<_> = (0..257)
        .map(|i| derived(&mut graph, &format!("item {i}"), &[a]))
        .collect();
    let subtotal = derived(&mut graph, "subtotal", &items);
    let total = derived(&mut graph, "total", &[subtotal, items[0]]);
    let replacement = derived(&mut graph, "replacement", &[b]);
    supersede(&mut graph, replacement, items[1]);
    let next = fact(&mut graph, "next");
    let base = graph.track_changes();
    let mut reference = graph.clone();
    let (_, root) = reference
        .link(next, a, EdgeKind::Supersedes)
        .unwrap()
        .unwrap();
    let users = reference.reaching(root, EdgeKind::DependsOn);
    let expected = reference.mark_dirty(users);
    assert_eq!(supersede(&mut graph, next, a), expected);
    assert!(is_dirty(&graph, total));
    assert!(!is_dirty(&graph, independent));
    assert_eq!(graph.snapshot(), reference.snapshot());
    assert_eq!(graph.changes_since(&base), reference.changes_since(&base));
    let order = graph.recompute_order();
    assert!(!order.contains(&items[1]));
    assert_eq!(
        graph.recompute_nodes().map(Node::id).collect::<Vec<_>>(),
        order
    );
    assert_eq!(order.last(), Some(&total));
}
