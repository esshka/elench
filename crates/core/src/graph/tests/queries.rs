use super::*;

#[test]
fn nodes_are_sorted_by_id() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");
    let d = derived(&mut graph, "d", &[a, b]);

    let ids: Vec<NodeId> = graph.nodes().map(|(id, _)| id).collect();
    assert_eq!(ids, sorted(vec![a, b, d]));
    assert!(graph.nodes().all(|(id, node)| node.id() == id));
}

#[test]
fn is_superseded_is_true_only_for_the_old_node() {
    let mut graph = EvidenceGraph::new();
    let old = fact(&mut graph, "old");
    let new = fact(&mut graph, "new");
    supersede(&mut graph, new, old);

    assert_eq!(graph.is_superseded(old), Ok(true));
    assert_eq!(graph.is_superseded(new), Ok(false));
    assert_eq!(
        graph.is_superseded(UNKNOWN),
        Err(GraphError::UnknownNode(UNKNOWN))
    );
}

#[test]
fn latest_of_a_current_node_is_the_node() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");

    assert_eq!(graph.latest(a), Ok(vec![a]));
    assert_eq!(graph.latest(UNKNOWN), Err(GraphError::UnknownNode(UNKNOWN)));
}

#[test]
fn latest_goes_through_all_levels() {
    let mut graph = EvidenceGraph::new();
    let v1 = fact(&mut graph, "v1");
    let v2 = fact(&mut graph, "v2");
    let v3 = fact(&mut graph, "v3");
    supersede(&mut graph, v2, v1);
    supersede(&mut graph, v3, v2);

    assert_eq!(graph.latest(v1), Ok(vec![v3]));
    assert_eq!(graph.latest(v2), Ok(vec![v3]));
    assert_eq!(graph.latest(v3), Ok(vec![v3]));
}

#[test]
fn latest_gives_all_nodes_that_replace_one_node() {
    let mut graph = EvidenceGraph::new();
    let old = fact(&mut graph, "old");
    let left = fact(&mut graph, "left");
    let right = fact(&mut graph, "right");
    supersede(&mut graph, left, old);
    supersede(&mut graph, right, old);

    assert_eq!(graph.latest(old), Ok(sorted(vec![left, right])));
}

#[test]
fn recompute_order_is_empty_for_a_clean_graph() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    derived(&mut graph, "d", &[a]);

    assert!(graph.recompute_order().is_empty());
}

#[test]
fn recompute_order_puts_a_dependency_before_its_dependents() {
    let mut graph = EvidenceGraph::new();
    let old = fact(&mut graph, "old");
    // Many chains, so the id order cannot agree with each chain by accident.
    let chains: Vec<[NodeId; 3]> = (0..8)
        .map(|i| {
            let d1 = derived(&mut graph, &format!("first {i}"), &[old]);
            let d2 = derived(&mut graph, &format!("second {i}"), &[d1]);
            let d3 = derived(&mut graph, &format!("third {i}"), &[d2]);
            [d1, d2, d3]
        })
        .collect();
    let new = fact(&mut graph, "new");
    supersede(&mut graph, new, old);

    let order = graph.recompute_order();
    let position = |id: NodeId| order.iter().position(|&other| other == id).unwrap();
    assert_eq!(order.len(), 24);
    for [d1, d2, d3] in chains {
        assert!(position(d1) < position(d2));
        assert!(position(d2) < position(d3));
    }
}

#[test]
fn recompute_order_sorts_one_level_by_id() {
    let mut graph = EvidenceGraph::new();
    let old = fact(&mut graph, "old");
    let siblings: Vec<NodeId> = (0..6)
        .map(|i| derived(&mut graph, &format!("d{i}"), &[old]))
        .collect();
    let new = fact(&mut graph, "new");
    supersede(&mut graph, new, old);

    assert_eq!(graph.recompute_order(), sorted(siblings));
}

#[test]
fn recompute_order_has_no_superseded_node() {
    let mut graph = EvidenceGraph::new();
    let old = fact(&mut graph, "old");
    let d_old = derived(&mut graph, "d old", &[old]);
    let child = derived(&mut graph, "child", &[d_old]);
    let new = fact(&mut graph, "new");
    supersede(&mut graph, new, old);
    let d_new = derived(&mut graph, "d new", &[new]);
    supersede(&mut graph, d_new, d_old);

    assert!(is_dirty(&graph, d_old));
    assert_eq!(graph.recompute_order(), vec![child]);
}

#[test]
fn recompute_order_puts_a_dirty_replacement_before_the_dependents_of_the_old_node() {
    let mut graph = EvidenceGraph::new();
    let base = fact(&mut graph, "base");
    let stale_base = fact(&mut graph, "stale base");
    let d_old = derived(&mut graph, "d old", &[base]);
    let children: Vec<NodeId> = (0..8)
        .map(|i| derived(&mut graph, &format!("child {i}"), &[d_old]))
        .collect();
    let newer = fact(&mut graph, "newer");
    supersede(&mut graph, newer, stale_base);
    // The replacement depends on a superseded fact, so it is dirty from the start.
    let d_new = derived(&mut graph, "d new", &[stale_base]);
    supersede(&mut graph, d_new, d_old);

    let order = graph.recompute_order();
    assert_eq!(order[0], d_new);
    assert_eq!(sorted(order[1..].to_vec()), sorted(children));
}

#[test]
fn recompute_order_ends_when_the_two_edge_kinds_make_a_loop() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let old = derived(&mut graph, "old", &[a]);
    let user = derived(&mut graph, "user", &[old]);
    // `replacement` depends on `user`, and `user` will depend on `replacement`.
    let replacement = derived(&mut graph, "replacement", &[user]);
    supersede(&mut graph, replacement, old);
    let newer = fact(&mut graph, "newer");
    supersede(&mut graph, newer, a);

    assert_eq!(graph.recompute_order(), sorted(vec![user, replacement]));
}

#[test]
fn replaces_gives_the_replaced_nodes_to_the_given_depth() {
    let mut graph = EvidenceGraph::new();
    let v1 = fact(&mut graph, "v1");
    let v2 = fact(&mut graph, "v2");
    let v3 = fact(&mut graph, "v3");
    let other = fact(&mut graph, "other");
    supersede(&mut graph, v2, v1);
    supersede(&mut graph, v3, v2);
    graph.add_edge(v3, other, EdgeKind::Contradicts).unwrap();

    assert_eq!(graph.replaces(v3, 0), Ok(vec![]));
    assert_eq!(graph.replaces(v3, 1), Ok(vec![v2]));
    assert_eq!(graph.replaces(v3, 2), Ok(sorted(vec![v1, v2])));
    assert_eq!(graph.replaces(v3, 9), Ok(sorted(vec![v1, v2])));
    // The walk stops when no level is left: the largest depth is not a long loop.
    assert_eq!(graph.replaces(v3, usize::MAX), Ok(sorted(vec![v1, v2])));
    assert_eq!(graph.replaces(v1, 1), Ok(vec![]));
    assert_eq!(
        graph.replaces(UNKNOWN, 1),
        Err(GraphError::UnknownNode(UNKNOWN))
    );
}

#[test]
fn shared_split_replacements_preserve_sorted_levels_after_restore() {
    let mut graph = EvidenceGraph::new();
    let source = fact(&mut graph, "source");
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");
    let left = derived(&mut graph, "left", &[source]);
    let right = derived(&mut graph, "right", &[source]);
    let users: Vec<_> = (0..64)
        .map(|i| derived(&mut graph, &format!("user {i}"), &[a, b]))
        .collect();
    let end = derived(&mut graph, "end", &users);
    supersede(&mut graph, left, a);
    supersede(&mut graph, right, a);
    supersede(&mut graph, right, b);
    let new = fact(&mut graph, "changed");
    supersede(&mut graph, new, source);
    let mut expected = sorted(vec![left, right]);
    expected.extend(sorted(users));
    expected.push(end);
    assert_eq!(graph.recompute_order(), expected);
    let restored = EvidenceGraph::restore(&graph.snapshot()).unwrap();
    assert_eq!(restored.recompute_order(), expected);
    assert_eq!(restored.latest(a).unwrap(), sorted(vec![left, right]));
}

#[test]
fn a_long_dirty_chain_is_emitted_in_dependency_order() {
    let mut graph = EvidenceGraph::new();
    let old = fact(&mut graph, "start");
    let mut parent = old;
    let mut expected = Vec::new();
    for i in 0..4096 {
        parent = derived(&mut graph, &i.to_string(), &[parent]);
        expected.push(parent);
    }
    let new = fact(&mut graph, "new");
    supersede(&mut graph, new, old);
    assert_eq!(graph.recompute_order(), expected);
}

#[test]
fn recompute_batch_checks_positions_and_revalidates_each_input() {
    let mut graph = EvidenceGraph::new();
    let old = fact(&mut graph, "old");
    let price = derived(&mut graph, "price", &[old]);
    let bill = derived(&mut graph, "bill", &[price]);
    let new = fact(&mut graph, "new");
    supersede(&mut graph, new, old);
    let plan = graph.recompute_batch();
    assert_eq!(
        plan.iter().map(|p| p.id()).collect::<Vec<_>>(),
        [price, bill]
    );
    let mut other = EvidenceGraph::new();
    assert!(matches!(
        other.prepare_recompute(plan[0]),
        Err(GraphError::UnknownNode(_))
    ));
    fact(&mut other, "unrelated");
    fact(&mut other, "also unrelated");
    assert!(matches!(
        other.prepare_recompute(plan[0]),
        Err(GraphError::UnknownNode(_))
    ));
    assert!(graph.prepare_recompute(plan[0]).unwrap().1);
    assert!(graph.clean_output_input(plan[1]).is_none());
    graph.replace_manifest(price, &[new]).unwrap();
    graph.clear_dirty(price).unwrap();
    assert_eq!(graph.clean_output_input(plan[1]).unwrap().0, price);
    assert!(!graph.prepare_recompute(plan[1]).unwrap().1);
    assert!(graph.recompute_order().is_empty());
}

#[test]
fn dependents_go_through_all_levels() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");
    let first = derived(&mut graph, "first", &[a]);
    let second = derived(&mut graph, "second", &[first, b]);

    assert_eq!(graph.dependents(a), Ok([first, second].into()));
    assert_eq!(graph.dependents(second), Ok([].into()));
    assert_eq!(
        graph.dependents(UNKNOWN),
        Err(GraphError::UnknownNode(UNKNOWN))
    );
}
