use super::*;

#[test]
fn add_edge_rejects_unknown_nodes() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");

    assert_eq!(
        graph.add_edge(a, UNKNOWN, EdgeKind::Supports),
        Err(GraphError::UnknownNode(UNKNOWN))
    );
    assert_eq!(
        graph.add_edge(UNKNOWN, a, EdgeKind::Supports),
        Err(GraphError::UnknownNode(UNKNOWN))
    );
}

#[test]
fn add_edge_rejects_an_edge_from_a_node_to_itself() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    for kind in [
        EdgeKind::Supports,
        EdgeKind::Contradicts,
        EdgeKind::DependsOn,
        EdgeKind::Supersedes,
    ] {
        assert_eq!(graph.add_edge(a, a, kind), Err(GraphError::SelfEdge(a)));
    }
}

#[test]
fn the_same_edge_is_added_only_one_time() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");

    graph.add_edge(a, b, EdgeKind::Supports).unwrap();
    graph.add_edge(a, b, EdgeKind::Supports).unwrap();
    assert_eq!(graph.edges_of(a).unwrap().len(), 1);
    assert_eq!(graph.edges_of(b).unwrap().len(), 1);

    graph.add_edge(a, b, EdgeKind::Contradicts).unwrap();
    assert_eq!(graph.edges_of(a).unwrap().len(), 2);
    assert_eq!(graph.edges_of(b).unwrap().len(), 2);
}

#[test]
fn has_edge_knows_direction_and_kind() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");
    graph.add_edge(a, b, EdgeKind::Supports).unwrap();

    assert!(graph.has_edge(a, b, EdgeKind::Supports));
    assert!(!graph.has_edge(b, a, EdgeKind::Supports));
    assert!(!graph.has_edge(a, b, EdgeKind::Contradicts));
    assert!(!graph.has_edge(a, UNKNOWN, EdgeKind::Supports));
}

#[test]
fn edges_are_sorted_and_do_not_depend_on_the_insertion_order() {
    let mut forward = EvidenceGraph::new();
    let a = fact(&mut forward, "a");
    let b = fact(&mut forward, "b");
    forward.add_edge(a, b, EdgeKind::Supports).unwrap();
    forward.add_edge(b, a, EdgeKind::Contradicts).unwrap();

    let mut backward = EvidenceGraph::new();
    fact(&mut backward, "b");
    fact(&mut backward, "a");
    backward.add_edge(b, a, EdgeKind::Contradicts).unwrap();
    backward.add_edge(a, b, EdgeKind::Supports).unwrap();

    assert_eq!(forward.edges(), backward.edges());
    assert_eq!(
        forward.edges(),
        BTreeSet::from([(a, b, EdgeKind::Supports), (b, a, EdgeKind::Contradicts)])
    );
}

#[test]
fn depends_on_must_start_at_a_derived_memory() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");
    let rule = graph.insert_rule("r", 10).unwrap();

    assert_eq!(
        graph.add_edge(a, b, EdgeKind::DependsOn),
        Err(GraphError::NotDerived(a))
    );
    assert_eq!(
        graph.add_edge(rule, a, EdgeKind::DependsOn),
        Err(GraphError::NotDerived(rule))
    );
    assert!(graph.edges().is_empty());
}

#[test]
fn a_direct_depends_on_cycle_is_rejected() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let d1 = derived(&mut graph, "d1", &[a]);
    let d2 = derived(&mut graph, "d2", &[d1]);

    assert_eq!(
        graph.add_edge(d1, d2, EdgeKind::DependsOn),
        Err(GraphError::Cycle {
            kind: EdgeKind::DependsOn,
            from: d1,
            to: d2
        })
    );
    assert!(!graph.has_edge(d1, d2, EdgeKind::DependsOn));
    assert!(is_acyclic(&graph, EdgeKind::DependsOn));
}

#[test]
fn a_long_depends_on_cycle_is_rejected_and_changes_nothing() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let d1 = derived(&mut graph, "d1", &[a]);
    let d2 = derived(&mut graph, "d2", &[d1]);
    let d3 = derived(&mut graph, "d3", &[d2]);
    let edges_before = graph.edges();

    assert_eq!(
        graph.add_edge(d1, d3, EdgeKind::DependsOn),
        Err(GraphError::Cycle {
            kind: EdgeKind::DependsOn,
            from: d1,
            to: d3
        })
    );
    assert_eq!(graph.edges(), edges_before);
    assert!(graph.dirty().is_empty());
    assert!(is_acyclic(&graph, EdgeKind::DependsOn));
}

#[test]
fn a_second_path_to_the_same_dependency_is_not_a_cycle() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let d1 = derived(&mut graph, "d1", &[a]);
    let d2 = derived(&mut graph, "d2", &[d1]);

    assert_eq!(graph.add_edge(d2, a, EdgeKind::DependsOn), Ok(vec![]));
    assert_eq!(graph.manifest(d2), Ok(sorted(vec![a, d1])));
    assert!(is_acyclic(&graph, EdgeKind::DependsOn));
}

#[test]
fn a_direct_supersedes_cycle_is_rejected() {
    let mut graph = EvidenceGraph::new();
    let alice = fact(&mut graph, "CEO is Alice");
    let bob = fact(&mut graph, "CEO is Bob");
    supersede(&mut graph, bob, alice);

    assert_eq!(
        graph.add_edge(alice, bob, EdgeKind::Supersedes),
        Err(GraphError::Cycle {
            kind: EdgeKind::Supersedes,
            from: alice,
            to: bob
        })
    );
    assert!(!graph.has_edge(alice, bob, EdgeKind::Supersedes));
    assert!(is_acyclic(&graph, EdgeKind::Supersedes));
}

#[test]
fn a_long_supersedes_cycle_is_rejected_and_changes_nothing() {
    let mut graph = EvidenceGraph::new();
    let v1 = fact(&mut graph, "v1");
    let v2 = fact(&mut graph, "v2");
    let v3 = fact(&mut graph, "v3");
    let d = derived(&mut graph, "d", &[v3]);
    supersede(&mut graph, v2, v1);
    supersede(&mut graph, v3, v2);
    let edges_before = graph.edges();

    assert_eq!(
        graph.add_edge(v1, v3, EdgeKind::Supersedes),
        Err(GraphError::Cycle {
            kind: EdgeKind::Supersedes,
            from: v1,
            to: v3
        })
    );
    assert_eq!(graph.edges(), edges_before);
    assert!(!is_dirty(&graph, d));
    assert!(is_acyclic(&graph, EdgeKind::Supersedes));
}

#[test]
fn a_fact_that_becomes_true_again_supersedes_without_a_cycle() {
    let mut graph = EvidenceGraph::new();
    let alice = graph.insert_fact("CEO is Alice", "hr", 1, 1.0).unwrap();
    let bob = graph.insert_fact("CEO is Bob", "hr", 2, 1.0).unwrap();
    let alice_again = graph.insert_fact("CEO is Alice", "hr", 3, 1.0).unwrap();

    supersede(&mut graph, bob, alice);
    supersede(&mut graph, alice_again, bob);

    assert_eq!(graph.len(), 3);
    assert!(is_acyclic(&graph, EdgeKind::Supersedes));
}

#[test]
fn supports_and_contradicts_can_make_cycles() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");

    assert!(graph.add_edge(a, b, EdgeKind::Supports).is_ok());
    assert!(graph.add_edge(b, a, EdgeKind::Supports).is_ok());
    assert!(graph.add_edge(a, b, EdgeKind::Contradicts).is_ok());
    assert!(graph.add_edge(b, a, EdgeKind::Contradicts).is_ok());
}

#[test]
fn a_cycle_of_mixed_kinds_is_not_a_cycle() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let d1 = derived(&mut graph, "d1", &[a]);
    let d2 = derived(&mut graph, "d2", &[d1]);

    assert!(graph.add_edge(d1, d2, EdgeKind::Supersedes).is_ok());
    assert!(is_acyclic(&graph, EdgeKind::DependsOn));
    assert!(is_acyclic(&graph, EdgeKind::Supersedes));
}

#[test]
fn edges_of_gives_the_edges_that_start_or_end_at_the_node() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");
    let c = fact(&mut graph, "c");
    let d = derived(&mut graph, "d", &[a]);
    graph.add_edge(b, a, EdgeKind::Supersedes).unwrap();
    graph.add_edge(c, b, EdgeKind::Contradicts).unwrap();

    let of_a: BTreeSet<_> = graph.edges_of(a).unwrap().into_iter().collect();
    let expected: BTreeSet<_> = [(d, a, EdgeKind::DependsOn), (b, a, EdgeKind::Supersedes)]
        .into_iter()
        .collect();
    assert_eq!(of_a, expected);
    assert!(graph.edges_of(c).unwrap() == vec![(c, b, EdgeKind::Contradicts)]);

    // The edges of all nodes together are all edges of the graph.
    let all: BTreeSet<_> = [a, b, c, d]
        .into_iter()
        .flat_map(|id| graph.edges_of(id).unwrap())
        .collect();
    assert_eq!(all, graph.edges());
    let unknown = NodeId::from_bytes([9; 32]);
    assert_eq!(
        graph.edges_of(unknown),
        Err(GraphError::UnknownNode(unknown))
    );
}

#[test]
fn replace_manifest_keeps_the_other_edges_of_the_graph() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");
    let c = fact(&mut graph, "c");
    let first = derived(&mut graph, "first", &[a, b]);
    let second = derived(&mut graph, "second", &[a, b, c]);
    graph.add_edge(c, a, EdgeKind::Supports).unwrap();
    graph
        .add_edge(first, second, EdgeKind::Contradicts)
        .unwrap();

    graph.replace_manifest(first, &[c]).unwrap();

    assert_eq!(graph.manifest(first), Ok(vec![c]));
    assert_eq!(graph.manifest(second), Ok(sorted(vec![a, b, c])));
    assert!(graph.has_edge(c, a, EdgeKind::Supports));
    // An edge of a different kind that starts at the node stays.
    assert!(graph.has_edge(first, second, EdgeKind::Contradicts));
    assert_eq!(graph.edges().len(), 6);
}

#[test]
fn citations_are_the_manifest_until_the_node_cites_a_part_of_it() {
    let mut graph = EvidenceGraph::new();
    let facts: Vec<NodeId> = (0..6).map(|i| fact(&mut graph, &i.to_string())).collect();
    // The list of the large node does not fit into its page.
    for count in [2, 6] {
        let all = sorted(facts[..count].to_vec());
        let d = derived(&mut graph, &format!("d{count}"), &all);
        let before = graph.snapshot();
        assert_eq!(graph.citations(d), Ok(all.clone()));

        graph.cite(d, &[all[1]]).unwrap();
        assert_eq!(graph.citations(d), Ok(vec![all[1]]));
        assert_eq!(graph.manifest(d), Ok(all.clone()));
        assert!(graph.has_edge(d, all[1], EdgeKind::Cites));

        graph.cite(d, &[all[0]]).unwrap();
        assert_eq!(graph.citations(d), Ok(vec![all[0]]));
        assert!(
            !graph
                .edges_of(all[1])
                .unwrap()
                .iter()
                .any(|e| e.2 == EdgeKind::Cites)
        );

        // A graph with no partial citation has the same bytes as before.
        graph.cite(d, &all).unwrap();
        assert_eq!(graph.snapshot(), before);

        graph.cite(d, &[all[0]]).unwrap();
        graph.replace_manifest(d, &all).unwrap();
        assert_eq!(graph.snapshot(), before);
    }
}

#[test]
fn a_citation_must_be_in_the_manifest() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");
    let d = derived(&mut graph, "d", &[a]);
    let before = graph.snapshot();

    let error = GraphError::NotInManifest { node: d, cited: b };
    assert_eq!(graph.cite(d, &[a, b]), Err(error));
    assert_eq!(graph.add_edge(d, b, EdgeKind::Cites), Err(error));
    assert_eq!(graph.cite(d, &[]), Err(GraphError::EmptyManifest));
    assert_eq!(graph.cite(a, &[b]), Err(GraphError::NotDerived(a)));
    assert_eq!(graph.snapshot(), before);
}

#[test]
fn a_dependency_with_no_citation_makes_the_node_dirty() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");
    let d = derived(&mut graph, "d", &[a, b]);
    graph.cite(d, &[a]).unwrap();
    let new = fact(&mut graph, "new b");

    assert_eq!(supersede(&mut graph, new, b), vec![d]);
}
