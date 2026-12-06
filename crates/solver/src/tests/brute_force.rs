//! Compares the solver with a search of all subsets on small random instances.

use super::*;
use crate::quantize;

struct Instance {
    graph: EvidenceGraph,
    edges: BTreeSet<(NodeId, NodeId, EdgeKind)>,
    dirty: BTreeSet<NodeId>,
    weights: BTreeMap<NodeId, f64>,
    costs: BTreeMap<NodeId, usize>,
}

/// 10 to 12 candidates with equal weights, zero weights, a contradiction cycle of three
/// nodes, dependency chains, one superseded node and the dirty nodes that it causes.
fn instance(seed: u64) -> Instance {
    let mut random = Random(seed);
    let mut graph = EvidenceGraph::new();

    let facts: Vec<NodeId> = (0..7)
        .map(|i| fact(&mut graph, &format!("fact {i}")))
        .collect();
    let mut nodes = facts.clone();
    for i in 0..3 + random.below(3) {
        let first = random.pick(&nodes);
        let second = random.pick(&nodes);
        nodes.push(derived(
            &mut graph,
            &format!("derived {i}"),
            &[first, second],
        ));
    }

    link(&mut graph, facts[0], facts[1], EdgeKind::Contradicts);
    link(&mut graph, facts[1], facts[2], EdgeKind::Contradicts);
    link(&mut graph, facts[2], facts[0], EdgeKind::Contradicts);
    for _ in 0..random.below(5) {
        let (a, b) = (random.pick(&nodes), random.pick(&nodes));
        if a != b {
            link(&mut graph, a, b, EdgeKind::Contradicts);
        }
    }
    // The dependents of the superseded fact become dirty.
    let newer = fact(&mut graph, "newer");
    link(
        &mut graph,
        newer,
        random.pick(&facts[3..]),
        EdgeKind::Supersedes,
    );
    nodes.push(newer);

    let outside = random.pick(&nodes);
    let mut weights = BTreeMap::new();
    let mut costs = BTreeMap::new();
    for &id in &nodes {
        // In one instance of three, one node is not a candidate.
        if id == outside && seed % 3 == 0 {
            continue;
        }
        weights.insert(id, random.pick(&[0.0, 0.0, 0.25, 0.5, 0.5, 0.5, 0.75, 1.0]));
        costs.insert(id, random.below(10));
    }
    Instance {
        edges: graph.edges(),
        dirty: graph.dirty().into_iter().collect(),
        graph,
        weights,
        costs,
    }
}

fn weight(instance: &Instance, selection: &BTreeSet<NodeId>) -> usize {
    selection
        .iter()
        .map(|id| quantize(instance.weights[id]))
        .sum()
}

fn cost(instance: &Instance, selection: &BTreeSet<NodeId>) -> usize {
    selection.iter().map(|id| instance.costs[id]).sum()
}

fn obeys_hard_rules(instance: &Instance, selection: &BTreeSet<NodeId>) -> bool {
    let no_dirty_node = selection.is_disjoint(&instance.dirty);
    let edges_hold = instance.edges.iter().all(|(from, to, kind)| match kind {
        EdgeKind::Supports => true,
        EdgeKind::Contradicts => !(selection.contains(from) && selection.contains(to)),
        EdgeKind::Supersedes => !selection.contains(to),
        EdgeKind::DependsOn => !selection.contains(from) || selection.contains(to),
    });
    no_dirty_node && edges_hold
}

/// The highest weight of a selection that obeys the hard rules and the token limit.
fn best_weight(instance: &Instance, max_tokens: Option<usize>) -> usize {
    let candidates: Vec<NodeId> = instance.weights.keys().copied().collect();
    (0..1_u32 << candidates.len())
        .map(|mask| {
            candidates
                .iter()
                .enumerate()
                .filter(|(bit, _)| mask >> bit & 1 == 1)
                .map(|(_, &id)| id)
                .collect::<BTreeSet<NodeId>>()
        })
        .filter(|selection| obeys_hard_rules(instance, selection))
        .filter(|selection| max_tokens.is_none_or(|max| cost(instance, selection) <= max))
        .map(|selection| weight(instance, &selection))
        .max()
        .unwrap()
}

#[test]
fn the_lock_has_the_maximum_weight() {
    for seed in 0..150 {
        let instance = instance(seed);
        let lock = solve(&instance.graph, GENERATION, &instance.weights, None).unwrap();

        assert!(
            obeys_hard_rules(&instance, &lock.active_nodes),
            "seed {seed}"
        );
        assert_eq!(
            weight(&instance, &lock.active_nodes),
            best_weight(&instance, None),
            "seed {seed}"
        );
    }
}

#[test]
fn a_selected_node_of_weight_zero_has_a_selected_dependent() {
    for seed in 0..150 {
        let instance = instance(seed);
        let lock = solve(&instance.graph, GENERATION, &instance.weights, None).unwrap();

        for id in &lock.active_nodes {
            let used = instance.edges.iter().any(|(from, to, kind)| {
                *kind == EdgeKind::DependsOn && to == id && lock.active_nodes.contains(from)
            });
            assert!(instance.weights[id] > 0.0 || used, "seed {seed}");
        }
    }
}

#[test]
fn the_lock_with_a_budget_obeys_all_hard_rules_and_the_limit() {
    let mut exact = 0;
    for seed in 0..150 {
        let instance = instance(seed);
        let total: usize = instance.costs.values().sum();
        let max_tokens = total * usize::try_from(seed % 5).unwrap() / 4;
        let budget = TokenBudget {
            max_tokens,
            costs: &instance.costs,
        };
        let lock = solve(&instance.graph, GENERATION, &instance.weights, Some(budget)).unwrap();

        assert!(
            obeys_hard_rules(&instance, &lock.active_nodes),
            "seed {seed}"
        );
        assert!(
            cost(&instance, &lock.active_nodes) <= max_tokens,
            "seed {seed}"
        );
        let best = best_weight(&instance, Some(max_tokens));
        assert!(weight(&instance, &lock.active_nodes) <= best, "seed {seed}");
        exact += usize::from(weight(&instance, &lock.active_nodes) == best);
    }
    println!("the greedy budget gave the maximum weight in {exact} of 150 instances");
}
