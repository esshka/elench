use super::*;

mod brute_force;
mod long_cores;
mod measure;

const GENERATION: u64 = 7;

fn fact(graph: &mut EvidenceGraph, text: &str) -> NodeId {
    graph.insert_fact(text, "test", 0, 1.0).unwrap()
}

fn derived(graph: &mut EvidenceGraph, text: &str, manifest: &[NodeId]) -> NodeId {
    graph.insert_derived(text, 0, manifest).unwrap()
}

fn link(graph: &mut EvidenceGraph, from: NodeId, to: NodeId, kind: EdgeKind) {
    graph.add_edge(from, to, kind).unwrap();
}

fn set<T: Ord + Copy>(items: &[T]) -> BTreeSet<T> {
    items.iter().copied().collect()
}

fn active(graph: &EvidenceGraph, weights: &[(NodeId, f64)]) -> BTreeSet<NodeId> {
    lock(graph, weights).active_nodes
}

fn lock(graph: &EvidenceGraph, weights: &[(NodeId, f64)]) -> ContextLock {
    solve(graph, GENERATION, &weights.iter().copied().collect(), None).unwrap()
}

fn with_budget(
    graph: &EvidenceGraph,
    max_tokens: usize,
    candidates: &[(NodeId, f64, usize)],
) -> Result<ContextLock, SolveError> {
    let weights = candidates.iter().map(|&(id, w, _)| (id, w)).collect();
    let costs = candidates.iter().map(|&(id, _, cost)| (id, cost)).collect();
    let budget = TokenBudget {
        max_tokens,
        costs: &costs,
    };
    solve(graph, GENERATION, &weights, Some(budget))
}

#[test]
fn no_candidates_give_an_empty_lock() {
    let graph = EvidenceGraph::new();
    let lock = lock(&graph, &[]);

    assert_eq!(lock.generation, GENERATION);
    assert!(lock.active_nodes.is_empty());
    assert!(lock.dropped_conflicts.is_empty());
}

#[test]
fn candidates_without_edges_are_all_selected() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");
    let c = fact(&mut graph, "c");

    let lock = lock(&graph, &[(a, 0.9), (b, 0.0001), (c, 1.0)]);
    assert_eq!(lock.active_nodes, set(&[a, b, c]));
    assert_eq!(lock.generation, GENERATION);
}

#[test]
fn one_contradiction_does_not_remove_the_free_candidates() {
    let mut graph = EvidenceGraph::new();
    let free: Vec<NodeId> = (0..20)
        .map(|i| fact(&mut graph, &format!("free {i}")))
        .collect();
    let strong = fact(&mut graph, "strong");
    let weak = fact(&mut graph, "weak");
    link(&mut graph, strong, weak, EdgeKind::Contradicts);

    let mut weights: Vec<(NodeId, f64)> = free.iter().map(|&id| (id, 0.3)).collect();
    weights.extend([(strong, 0.8), (weak, 0.2)]);

    let mut expected = set(&free);
    expected.insert(strong);
    assert_eq!(active(&graph, &weights), expected);
}

#[test]
fn a_node_that_is_not_a_candidate_is_not_selected() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    fact(&mut graph, "not a candidate");

    assert_eq!(active(&graph, &[(a, 0.5)]), set(&[a]));
}

#[test]
fn a_contradiction_keeps_the_node_with_the_higher_weight() {
    let mut graph = EvidenceGraph::new();
    let strong = fact(&mut graph, "strong");
    let weak = fact(&mut graph, "weak");
    link(&mut graph, weak, strong, EdgeKind::Contradicts);

    let lock = lock(&graph, &[(strong, 0.8), (weak, 0.3)]);
    assert_eq!(lock.active_nodes, set(&[strong]));
    assert_eq!(lock.dropped_conflicts, set(&[(strong, weak)]));
}

#[test]
fn the_direction_of_a_contradiction_does_not_change_the_result() {
    let mut graph = EvidenceGraph::new();
    let strong = fact(&mut graph, "strong");
    let weak = fact(&mut graph, "weak");
    link(&mut graph, strong, weak, EdgeKind::Contradicts);

    let lock = lock(&graph, &[(strong, 0.8), (weak, 0.3)]);
    assert_eq!(lock.active_nodes, set(&[strong]));
    assert_eq!(lock.dropped_conflicts, set(&[(strong, weak)]));
}

#[test]
fn a_contradiction_of_equal_weights_keeps_exactly_one_node() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");
    link(&mut graph, a, b, EdgeKind::Contradicts);

    let lock = lock(&graph, &[(a, 0.5), (b, 0.5)]);
    assert_eq!(lock.active_nodes.len(), 1);
    assert_eq!(lock.dropped_conflicts.len(), 1);
}

#[test]
fn two_light_nodes_win_against_one_heavy_node() {
    let mut graph = EvidenceGraph::new();
    let heavy = fact(&mut graph, "heavy");
    let left = fact(&mut graph, "left");
    let right = fact(&mut graph, "right");
    link(&mut graph, heavy, left, EdgeKind::Contradicts);
    link(&mut graph, heavy, right, EdgeKind::Contradicts);

    let lock = lock(&graph, &[(heavy, 0.5), (left, 0.3), (right, 0.3)]);
    assert_eq!(lock.active_nodes, set(&[left, right]));
    assert_eq!(
        lock.dropped_conflicts,
        set(&[(left, heavy), (right, heavy)])
    );
}

#[test]
fn a_contradiction_with_a_node_that_is_not_a_candidate_has_no_effect() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let outside = fact(&mut graph, "outside");
    link(&mut graph, a, outside, EdgeKind::Contradicts);

    let lock = lock(&graph, &[(a, 0.1)]);
    assert_eq!(lock.active_nodes, set(&[a]));
    assert!(lock.dropped_conflicts.is_empty());
}

#[test]
fn supports_has_no_effect() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");
    link(&mut graph, a, b, EdgeKind::Supports);

    assert_eq!(active(&graph, &[(a, 0.5), (b, 0.5)]), set(&[a, b]));
}

#[test]
fn a_superseded_node_is_never_selected() {
    let mut graph = EvidenceGraph::new();
    let old = fact(&mut graph, "old");
    let new = fact(&mut graph, "new");
    link(&mut graph, new, old, EdgeKind::Supersedes);

    assert_eq!(active(&graph, &[(old, 1.0), (new, 0.1)]), set(&[new]));
}

#[test]
fn a_superseded_node_is_not_selected_when_the_new_node_is_not_a_candidate() {
    let mut graph = EvidenceGraph::new();
    let old = fact(&mut graph, "old");
    let new = fact(&mut graph, "new");
    link(&mut graph, new, old, EdgeKind::Supersedes);

    assert!(active(&graph, &[(old, 1.0)]).is_empty());
}

#[test]
fn a_dirty_derived_memory_is_not_selected() {
    let mut graph = EvidenceGraph::new();
    let old = fact(&mut graph, "old");
    let fresh = fact(&mut graph, "fresh");
    let dirty = derived(&mut graph, "dirty", &[old]);
    let clean = derived(&mut graph, "clean", &[fresh]);
    let new = fact(&mut graph, "new");
    link(&mut graph, new, old, EdgeKind::Supersedes);

    let weights = [
        (old, 1.0),
        (new, 0.5),
        (fresh, 0.5),
        (dirty, 1.0),
        (clean, 0.5),
    ];
    assert_eq!(active(&graph, &weights), set(&[new, fresh, clean]));
}

#[test]
fn a_retired_rule_is_not_selected() {
    let mut graph = EvidenceGraph::new();
    let kept = graph.insert_rule("kept", 1).unwrap();
    let retired = graph.insert_rule("retired", 1).unwrap();
    graph.retire_rule(retired).unwrap();

    let weights = [(kept, 0.2), (retired, 1.0)];
    assert_eq!(active(&graph, &weights), set(&[kept]));
    let budget = with_budget(&graph, 10, &[(kept, 0.2, 1), (retired, 1.0, 1)]).unwrap();
    assert_eq!(budget.active_nodes, set(&[kept]));
}

#[test]
fn a_dirty_node_removes_the_nodes_that_depend_on_it() {
    let mut graph = EvidenceGraph::new();
    let old = fact(&mut graph, "old");
    let d1 = derived(&mut graph, "d1", &[old]);
    let d2 = derived(&mut graph, "d2", &[d1]);
    let new = fact(&mut graph, "new");
    link(&mut graph, new, old, EdgeKind::Supersedes);
    graph.replace_manifest(d1, &[new]).unwrap();
    graph.clear_dirty(d1).unwrap();
    graph.clear_dirty(d2).unwrap();
    let newer = fact(&mut graph, "newer");
    link(&mut graph, newer, new, EdgeKind::Supersedes);

    let weights = [(newer, 0.5), (new, 1.0), (d1, 1.0), (d2, 1.0)];
    assert_eq!(active(&graph, &weights), set(&[newer]));
}

#[test]
fn a_derived_memory_is_not_selected_without_its_dependency_as_a_candidate() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");
    let d = derived(&mut graph, "d", &[a, b]);

    assert_eq!(active(&graph, &[(a, 0.5), (d, 1.0)]), set(&[a]));
}

#[test]
fn a_dropped_fact_removes_the_full_chain_that_depends_on_it() {
    let mut graph = EvidenceGraph::new();
    let base = fact(&mut graph, "base");
    let rival = fact(&mut graph, "rival");
    let d1 = derived(&mut graph, "d1", &[base]);
    let d2 = derived(&mut graph, "d2", &[d1]);
    let d3 = derived(&mut graph, "d3", &[d2]);
    link(&mut graph, rival, base, EdgeKind::Contradicts);

    let weights = [(rival, 1.0), (base, 0.2), (d1, 0.2), (d2, 0.2), (d3, 0.2)];
    let lock = lock(&graph, &weights);
    assert_eq!(lock.active_nodes, set(&[rival]));
    assert_eq!(lock.dropped_conflicts, set(&[(rival, base)]));
}

#[test]
fn the_weight_of_the_dependents_counts_for_a_fact() {
    let mut graph = EvidenceGraph::new();
    let base = fact(&mut graph, "base");
    let rival = fact(&mut graph, "rival");
    let d1 = derived(&mut graph, "d1", &[base]);
    let d2 = derived(&mut graph, "d2", &[d1]);
    link(&mut graph, rival, base, EdgeKind::Contradicts);

    let weights = [(rival, 0.5), (base, 0.2), (d1, 0.2), (d2, 0.2)];
    assert_eq!(active(&graph, &weights), set(&[base, d1, d2]));
}

#[test]
fn a_node_of_weight_zero_is_selected_only_if_a_selected_node_depends_on_it() {
    let mut graph = EvidenceGraph::new();
    let used = fact(&mut graph, "used");
    let unused = fact(&mut graph, "unused");
    let d = derived(&mut graph, "d", &[used]);
    let unused_chain = derived(&mut graph, "unused chain", &[unused]);

    let weights = [(used, 0.0), (unused, 0.0), (d, 0.5), (unused_chain, 0.0)];
    assert_eq!(active(&graph, &weights), set(&[used, d]));
}

#[test]
fn a_weight_is_clamped_to_the_unit_interval() {
    let mut graph = EvidenceGraph::new();
    let huge = fact(&mut graph, "huge");
    let full = fact(&mut graph, "full");
    let extra = fact(&mut graph, "extra");
    let negative = fact(&mut graph, "negative");
    link(&mut graph, huge, full, EdgeKind::Contradicts);
    link(&mut graph, huge, extra, EdgeKind::Contradicts);

    // After the clamp, `huge` has weight 1.0 and loses against 1.0 + 0.1.
    let weights = [(huge, 50.0), (full, 1.0), (extra, 0.1), (negative, -3.0)];
    assert_eq!(active(&graph, &weights), set(&[full, extra]));
}

#[test]
fn a_weight_that_is_not_a_number_is_an_error() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");

    let result = solve(&graph, GENERATION, &BTreeMap::from([(a, f64::NAN)]), None);
    assert!(matches!(
        result,
        Err(SolveError::InvalidWeight { node, .. }) if node == a
    ));
}

#[test]
fn a_candidate_that_is_not_in_the_graph_is_an_error() {
    let graph = EvidenceGraph::new();
    let unknown = NodeId::from_bytes([7; 32]);

    assert_eq!(
        solve(&graph, GENERATION, &BTreeMap::from([(unknown, 0.5)]), None),
        Err(SolveError::UnknownNode(unknown))
    );
}

#[test]
fn a_budget_that_all_candidates_fit_in_changes_nothing() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");

    let lock = with_budget(&graph, 20, &[(a, 0.5, 10), (b, 0.5, 10)]).unwrap();
    assert_eq!(lock.active_nodes, set(&[a, b]));
}

#[test]
fn a_budget_keeps_the_nodes_with_the_highest_weight() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");
    let c = fact(&mut graph, "c");

    let lock = with_budget(&graph, 25, &[(a, 0.9, 10), (b, 0.5, 10), (c, 0.4, 10)]).unwrap();
    assert_eq!(lock.active_nodes, set(&[a, b]));
}

#[test]
fn a_budget_prefers_two_small_nodes_to_one_large_node() {
    let mut graph = EvidenceGraph::new();
    let large = fact(&mut graph, "large");
    let left = fact(&mut graph, "left");
    let right = fact(&mut graph, "right");

    let candidates = [(large, 0.6, 20), (left, 0.4, 10), (right, 0.4, 10)];
    let lock = with_budget(&graph, 20, &candidates).unwrap();
    assert_eq!(lock.active_nodes, set(&[left, right]));
}

#[test]
fn a_budget_counts_the_dependencies_of_a_derived_memory() {
    let mut graph = EvidenceGraph::new();
    let evidence = fact(&mut graph, "evidence");
    let d = derived(&mut graph, "d", &[evidence]);
    let small = fact(&mut graph, "small");

    let candidates = [(evidence, 0.0, 20), (d, 0.9, 5), (small, 0.1, 5)];
    let lock = with_budget(&graph, 20, &candidates).unwrap();
    assert_eq!(lock.active_nodes, set(&[small]));
}

#[test]
fn a_budget_of_zero_selects_only_nodes_without_cost() {
    let mut graph = EvidenceGraph::new();
    let free = fact(&mut graph, "free");
    let paid = fact(&mut graph, "paid");

    let lock = with_budget(&graph, 0, &[(free, 0.5, 0), (paid, 1.0, 1)]).unwrap();
    assert_eq!(lock.active_nodes, set(&[free]));
}

#[test]
fn a_budget_without_the_cost_of_a_candidate_is_an_error() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let costs = BTreeMap::new();
    let budget = TokenBudget {
        max_tokens: 10,
        costs: &costs,
    };

    assert_eq!(
        solve(
            &graph,
            GENERATION,
            &BTreeMap::from([(a, 0.5)]),
            Some(budget)
        ),
        Err(SolveError::MissingTokenCost(a))
    );
}

/// A graph with contradictions, a supersession, dependencies and equal weights.
fn mixed(flipped: bool) -> (EvidenceGraph, Vec<(NodeId, f64)>) {
    let mut graph = EvidenceGraph::new();
    let mut texts = ["f0", "f1", "f2", "f3", "f4", "f5", "f6", "f7"];
    if flipped {
        texts.reverse();
    }
    let mut facts: Vec<NodeId> = texts.iter().map(|text| fact(&mut graph, text)).collect();
    if flipped {
        facts.reverse();
    }
    let d1 = derived(&mut graph, "d1", &[facts[0], facts[1]]);
    let d2 = derived(&mut graph, "d2", &[d1, facts[2]]);

    let mut links = vec![
        (facts[0], facts[3], EdgeKind::Contradicts),
        (facts[4], facts[5], EdgeKind::Contradicts),
        (facts[5], facts[6], EdgeKind::Contradicts),
        (facts[6], facts[4], EdgeKind::Contradicts),
        (facts[7], facts[2], EdgeKind::Contradicts),
        (facts[1], facts[7], EdgeKind::Supports),
    ];
    if flipped {
        links.reverse();
    }
    for (from, to, kind) in links {
        link(&mut graph, from, to, kind);
    }

    let mut weights: Vec<(NodeId, f64)> = facts.iter().map(|&id| (id, 0.5)).collect();
    weights.extend([(d1, 0.5), (d2, 0.5)]);
    (graph, weights)
}

#[test]
fn the_same_input_gives_the_same_lock() {
    let (graph, weights) = mixed(false);
    let first = lock(&graph, &weights);

    for _ in 0..5 {
        assert_eq!(lock(&graph, &weights), first);
    }
}

#[test]
fn the_insertion_order_of_the_graph_does_not_change_the_lock() {
    let (plain, plain_weights) = mixed(false);
    let (flipped, flipped_weights) = mixed(true);

    let lock = lock(&plain, &plain_weights);
    assert_eq!(lock, super::tests::lock(&flipped, &flipped_weights));
    assert!(!lock.active_nodes.is_empty());
    assert!(!lock.dropped_conflicts.is_empty());
}

/// A small generator of repeatable pseudo-random numbers for test instances.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap() % limit
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len())]
    }
}

#[test]
fn a_budget_that_drops_a_fact_drops_all_that_depends_on_it() {
    let mut graph = EvidenceGraph::new();
    let base = fact(&mut graph, "base");
    let d1 = derived(&mut graph, "d1", &[base]);
    let d2 = derived(&mut graph, "d2", &[d1]);
    let other = fact(&mut graph, "other");

    // `base` is larger than the budget, so its full chain must go.
    let candidates = [(base, 0.9, 50), (d1, 0.9, 1), (d2, 0.9, 1), (other, 0.1, 5)];
    let lock = with_budget(&graph, 10, &candidates).unwrap();
    assert_eq!(lock.active_nodes, set(&[other]));
}

#[test]
fn the_backfill_does_not_add_a_derived_memory_without_its_dependency() {
    let mut graph = EvidenceGraph::new();
    let evidence = fact(&mut graph, "evidence");
    let d = derived(&mut graph, "d", &[evidence]);
    let filler = fact(&mut graph, "filler");

    // After `filler` is back, one token is free. `d` costs one token, but `evidence` is out.
    let candidates = [(evidence, 0.1, 10), (d, 0.9, 1), (filler, 0.5, 5)];
    let lock = with_budget(&graph, 6, &candidates).unwrap();
    assert_eq!(lock.active_nodes, set(&[filler]));
}

#[test]
fn the_backfill_does_not_add_the_loser_of_a_contradiction() {
    let mut graph = EvidenceGraph::new();
    let winner = fact(&mut graph, "winner");
    let loser = fact(&mut graph, "loser");
    let large = fact(&mut graph, "large");
    link(&mut graph, winner, loser, EdgeKind::Contradicts);

    // `loser` fits in the tokens that `large` leaves free, but it contradicts `winner`.
    let candidates = [(winner, 0.6, 4), (loser, 0.5, 4), (large, 0.9, 10)];
    let lock = with_budget(&graph, 8, &candidates).unwrap();
    assert_eq!(lock.active_nodes, set(&[winner]));
    assert_eq!(lock.dropped_conflicts, set(&[(winner, loser)]));
}

#[test]
fn the_backfill_adds_a_derived_memory_together_with_its_dependency() {
    // The dependency has weight 0 (the engine gives this to a node that is only a
    // dependency), or a weight below the weight of the derived memory.
    for evidence_weight in [0.0, 0.0005] {
        let mut graph = EvidenceGraph::new();
        let evidence = fact(&mut graph, "evidence");
        let d = derived(&mut graph, "d", &[evidence]);
        let large = fact(&mut graph, "large");

        // `d` has the lowest weight for each token, so it goes first, then `evidence`.
        // Only then `large` goes, and it frees more than the two cost.
        let candidates = [
            (evidence, evidence_weight, 10),
            (d, 0.001, 2),
            (large, 0.9, 1000),
        ];
        let lock = with_budget(&graph, 500, &candidates).unwrap();
        assert_eq!(lock.active_nodes, set(&[d, evidence]));
    }
}

#[test]
fn a_derived_memory_without_cost_does_not_keep_a_fact_that_is_too_large() {
    let mut graph = EvidenceGraph::new();
    let evidence = fact(&mut graph, "evidence");
    let d = derived(&mut graph, "d", &[evidence]);
    let small = fact(&mut graph, "small");

    let candidates = [(evidence, 0.0, 100), (d, 0.9, 0), (small, 0.1, 10)];
    let lock = with_budget(&graph, 50, &candidates).unwrap();
    assert_eq!(lock.active_nodes, set(&[small]));
}

#[test]
fn a_very_large_cost_does_not_overflow() {
    let mut graph = EvidenceGraph::new();
    let huge = fact(&mut graph, "huge");
    let small = fact(&mut graph, "small");

    let candidates = [(huge, 1.0, usize::MAX / 2), (small, 1.0, usize::MAX / 4)];
    let lock = with_budget(&graph, 10, &candidates).unwrap();
    assert!(lock.active_nodes.is_empty());
}

#[test]
fn a_source_with_no_citation_is_not_necessary_in_the_context() {
    let mut graph = EvidenceGraph::new();
    let used = fact(&mut graph, "used");
    let read = fact(&mut graph, "read");
    let plan = derived(&mut graph, "plan", &[used, read]);
    let candidates = [(plan, 1.0, 5), (used, 0.0, 5), (read, 0.0, 100)];

    let full = with_budget(&graph, 10, &candidates).unwrap();
    assert!(full.active_nodes.is_empty());

    graph.cite(plan, &[used]).unwrap();
    let cited = with_budget(&graph, 10, &candidates).unwrap();
    assert_eq!(cited.active_nodes, set(&[plan, used]));
    // The source does not have to be a candidate.
    assert_eq!(
        active(&graph, &[(plan, 1.0), (used, 0.0)]),
        set(&[plan, used])
    );
    // The cited source does.
    assert!(active(&graph, &[(plan, 1.0), (read, 0.0)]).is_empty());

    let weights = BTreeMap::from([(plan, 1.0), (read, 0.0)]);
    let trace = solve_traced(&graph, GENERATION, &weights, None).unwrap();
    assert!(trace.consistent(&graph).unwrap());
}
