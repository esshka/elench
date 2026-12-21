use std::collections::{BTreeMap, BTreeSet};

use elench_core::NodeId;

use crate::{Candidate, Dependency, TokenBudget, prune_unused};

/// Makes the selection fit the budget. Each change keeps the selection consistent.
///
/// ponytail: greedy, so the result is not always the maximum-weight set that fits. A
/// budget as a SAT constraint was too slow (200 nodes did not finish in 120 s). Upgrade
/// path: an ILP solver for an exact result.
pub(crate) fn fit(
    active: &mut BTreeSet<NodeId>,
    candidates: &BTreeMap<NodeId, Candidate>,
    depends_on: &[Dependency],
    budget: TokenBudget<'_>,
    mut events: Option<&mut Vec<crate::StageEvent>>,
) {
    let cost = |id: &NodeId| budget.costs[id];
    let weight = |id: &NodeId| candidates[id].weight;
    let mut total: u128 = active.iter().map(|id| wide(cost(id))).sum();

    let mut removed = Vec::new();
    while total > wide(budget.max_tokens) {
        // Only a node that no selected node depends on can go.
        let used: BTreeSet<NodeId> = depends_on
            .iter()
            .filter(|(derived, _)| active.contains(derived))
            .map(|&(_, dependency)| dependency)
            .collect();
        // Lowest weight for each token first: `a/b < c/d` is `a*d < c*b`. A node without
        // cost frees no token, so it goes last. On a tie, the first id is removed.
        let worst = active
            .iter()
            .filter(|id| !used.contains(id))
            .min_by(|a, b| {
                (cost(a) == 0)
                    .cmp(&(cost(b) == 0))
                    .then_with(|| {
                        (wide(weight(a)) * wide(cost(b))).cmp(&(wide(weight(b)) * wide(cost(a))))
                    })
                    .then(weight(a).cmp(&weight(b)))
            })
            .copied();
        // The dependencies make no cycle, so a selection that is not empty has such a node.
        let Some(worst) = worst else { break };
        active.remove(&worst);
        total -= wide(cost(&worst));
        if let Some(log) = events.as_deref_mut() {
            log.push(crate::StageEvent::Removed(worst));
        }
        removed.push(worst);
    }

    let before = events.as_ref().map(|_| active.clone());
    prune_unused(active, candidates, depends_on);
    if let (Some(log), Some(prior)) = (events.as_deref_mut(), before) {
        log.extend(
            prior
                .difference(active)
                .copied()
                .map(crate::StageEvent::Unused),
        );
    }
    total = active.iter().map(|id| wide(cost(id))).sum();

    // Some removed nodes can fit again, because a larger node is gone now. A node comes
    // back together with its dependencies that are out. All of them were in the solution
    // of the solver, so they are consistent with the nodes that stayed.
    removed.sort_unstable_by(|a, b| weight(b).cmp(&weight(a)).then(a.cmp(b)));
    for id in removed {
        if weight(&id) == 0 || active.contains(&id) {
            continue;
        }
        let mut group = BTreeSet::from([id]);
        let mut pending = vec![id];
        while let Some(node) = pending.pop() {
            for &(derived, dependency) in depends_on {
                if derived == node && !active.contains(&dependency) && group.insert(dependency) {
                    pending.push(dependency);
                }
            }
        }
        let group_cost: u128 = group.iter().map(|node| wide(cost(node))).sum();
        if total + group_cost <= wide(budget.max_tokens) {
            if let Some(log) = events.as_deref_mut() {
                log.push(crate::StageEvent::Restored(
                    id,
                    group.iter().copied().collect(),
                ));
            }
            active.extend(group);
            total += group_cost;
        } else if let Some(log) = events.as_deref_mut() {
            log.push(crate::StageEvent::TooLarge(id));
        }
    }
}

// A product of a weight and a cost can be larger than `usize`.
fn wide(value: usize) -> u128 {
    value as u128
}
