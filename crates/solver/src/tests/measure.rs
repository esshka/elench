use std::time::Instant;

use super::*;

struct Instance {
    graph: EvidenceGraph,
    weights: BTreeMap<NodeId, f64>,
    costs: BTreeMap<NodeId, usize>,
}

/// Three quarters facts, one quarter derived memories, one contradiction for each 10 nodes.
fn instance(nodes: usize) -> Instance {
    let mut random = Random(42);
    let mut graph = EvidenceGraph::new();

    let facts: Vec<NodeId> = (0..nodes * 3 / 4)
        .map(|i| fact(&mut graph, &format!("fact {i}")))
        .collect();
    let mut all = facts.clone();
    for i in 0..nodes / 4 {
        let (a, b) = (random.pick(&all), random.pick(&all));
        all.push(derived(&mut graph, &format!("derived {i}"), &[a, b]));
    }
    for _ in 0..nodes / 10 {
        let (a, b) = (random.pick(&facts), random.pick(&facts));
        if a != b {
            link(&mut graph, a, b, EdgeKind::Contradicts);
        }
    }

    let mut weights = BTreeMap::new();
    let mut costs = BTreeMap::new();
    for &id in &all {
        weights.insert(
            id,
            f64::from(u32::try_from(random.below(10_001)).unwrap()) / 10_000.0,
        );
        costs.insert(id, 20 + random.below(80));
    }
    Instance {
        graph,
        weights,
        costs,
    }
}

/// Speed measurement, not a pass or fail test. Run it with:
/// `cargo test -p elench-solver --release -- --ignored --nocapture measure`
#[test]
#[ignore = "measurement"]
fn measure_solve_time() {
    let instances: Vec<(usize, Instance)> = [200, 500, 2000]
        .into_iter()
        .map(|nodes| (nodes, instance(nodes)))
        .collect();

    for (nodes, instance) in &instances {
        let start = Instant::now();
        let lock = solve(&instance.graph, GENERATION, &instance.weights, None).unwrap();
        println!(
            "{nodes} nodes, no budget: {:?} ({} selected)",
            start.elapsed(),
            lock.active_nodes.len()
        );
    }
    // The budget lets about one third of the nodes in.
    for (nodes, instance) in &instances {
        let budget = TokenBudget {
            max_tokens: nodes * 20,
            costs: &instance.costs,
        };
        let start = Instant::now();
        let lock = solve(&instance.graph, GENERATION, &instance.weights, Some(budget)).unwrap();
        println!(
            "{nodes} nodes, budget: {:?} ({} selected)",
            start.elapsed(),
            lock.active_nodes.len()
        );
    }
}
