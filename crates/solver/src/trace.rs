//! Optional evidence from the production solver. Never change the first model.
use super::{
    Candidate, ContextLock, EdgeKind, EvidenceGraph, NodeId, NodeKind, SolveError, TokenBudget,
    backend, quantize, solve_inner,
};
use rustsat::{
    solvers::{Solve as _, SolveIncremental as _, SolverResult},
    types::{Clause, Lit},
};
use rustsat_cadical::CaDiCaL;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Disposition {
    Selected,
    Dirty,
    Retired,
    Superseded,
    MissingDependency,
    NotSelectedBySolver,
    Unused,
    BudgetRemoved,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StageEvent {
    Unused(NodeId),
    Removed(NodeId),
    TooLarge(NodeId),
    Restored(NodeId, Vec<NodeId>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeightedCandidate {
    pub id: NodeId,
    pub weight_bits: u64,
    pub units: usize,
    pub cost: Option<usize>,
    pub disposition: Disposition,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct DecisionTrace {
    pub policy: String,
    pub candidates: Vec<WeightedCandidate>,
    pub edges: Vec<(NodeId, NodeId, EdgeKind)>,
    pub max_tokens: Option<usize>,
    pub optimum: Vec<NodeId>,
    pub optimum_weight: u64,
    /// Another optimal set of positive-weight nodes exists before budget fitting.
    pub tied: bool,
    pub events: Vec<StageEvent>,
    pub final_cost: Option<usize>,
    pub lock: ContextLock,
}

const POLICY: &str = "maxres-v1/rustsat-cadical-0.7.5/first-model/10000/greedy-id-v1";

pub fn solve_traced(
    graph: &EvidenceGraph,
    generation: u64,
    weights: &BTreeMap<NodeId, f64>,
    budget: Option<TokenBudget<'_>>,
) -> Result<DecisionTrace, SolveError> {
    let mut trace = DecisionTrace {
        policy: POLICY.into(),
        max_tokens: budget.map(|b| b.max_tokens),
        final_cost: budget.map(|_| 0),
        ..DecisionTrace::default()
    };
    trace.lock = solve_inner(graph, generation, weights, budget, Some(&mut trace))?;
    Ok(trace)
}

impl DecisionTrace {
    pub(super) fn finish(
        &mut self,
        graph: &EvidenceGraph,
        weights: &BTreeMap<NodeId, f64>,
        budget: Option<TokenBudget<'_>>,
        active: &BTreeSet<NodeId>,
        edges: BTreeSet<(NodeId, NodeId, EdgeKind)>,
    ) {
        use Disposition::{
            BudgetRemoved, Dirty, MissingDependency, NotSelectedBySolver, Retired, Selected,
            Superseded, Unused,
        };
        let needs = super::Needs::new(&edges);
        let mut reasons = BTreeMap::new();
        for &(a, b, kind) in &edges {
            match kind {
                EdgeKind::Supersedes => {
                    reasons.insert(b, Superseded);
                }
                _ if needs.has(a, kind) && !weights.contains_key(&b) => {
                    reasons.entry(a).or_insert(MissingDependency);
                }
                _ => (),
            }
        }
        for event in &self.events {
            match event {
                StageEvent::Removed(id) => {
                    reasons.insert(*id, BudgetRemoved);
                }
                StageEvent::Unused(id) => {
                    reasons.insert(*id, Unused);
                }
                _ => (),
            }
        }
        self.edges = edges.into_iter().collect();
        self.candidates = weights
            .iter()
            .map(|(&id, &w)| {
                let disposition = if active.contains(&id) {
                    Selected
                } else if let Some(reason) = reasons.get(&id) {
                    *reason
                } else {
                    match graph.get(id).map(|n| &n.kind) {
                        Some(NodeKind::DerivedMemory { dirty: true, .. }) => Dirty,
                        Some(NodeKind::Rule { retired: true, .. }) => Retired,
                        _ => NotSelectedBySolver,
                    }
                };
                WeightedCandidate {
                    id,
                    weight_bits: w.to_bits(),
                    units: quantize(w),
                    cost: budget.map(|b| b.costs[&id]),
                    disposition,
                }
            })
            .collect();
        self.final_cost = budget.map(|b| active.iter().map(|id| b.costs[id]).sum());
    }

    /// Start at the frozen solver input. Compare the complete trace with the result.
    pub fn resolve(&self, graph: &EvidenceGraph) -> Result<Self, SolveError> {
        let weights = self
            .candidates
            .iter()
            .map(|c| (c.id, f64::from_bits(c.weight_bits)))
            .collect();
        let costs = self
            .candidates
            .iter()
            .filter_map(|c| Some((c.id, c.cost?)))
            .collect();
        solve_traced(
            graph,
            self.lock.generation,
            &weights,
            self.max_tokens.map(|max_tokens| TokenBudget {
                max_tokens,
                costs: &costs,
            }),
        )
    }
}

// The final MaxRes assumptions specify the optimum. Block the positive
// assignment only after extracting the production result. Optional
// zero-weight extras are immaterial after pruning.
pub(super) fn has_alternative(
    solver: &mut CaDiCaL<'_, '_>,
    lits: &BTreeMap<NodeId, Lit>,
    active: &BTreeSet<NodeId>,
    candidates: &BTreeMap<NodeId, Candidate>,
    assumptions: &[Lit],
) -> Result<bool, SolveError> {
    if candidates
        .iter()
        .all(|(id, c)| c.weight == 0 || active.contains(id))
    {
        return Ok(false);
    }
    let block: Clause = candidates
        .iter()
        .filter(|(_, c)| c.weight > 0)
        .map(|(id, _)| {
            if active.contains(id) {
                !lits[id]
            } else {
                lits[id]
            }
        })
        .collect();
    backend(solver.add_clause(block))?;
    match backend(solver.solve_assumps(assumptions))? {
        SolverResult::Sat => Ok(true),
        SolverResult::Unsat => Ok(false),
        SolverResult::Interrupted => Err(SolveError::Backend("tie check interrupted".into())),
    }
}

impl DecisionTrace {
    /// Verify feasibility and replay pruning and the greedy budget pass.
    /// Only resolve checks optimality and the choice between tied sets.
    pub fn consistent(&self, graph: &EvidenceGraph) -> Result<bool, SolveError> {
        let weights: BTreeMap<_, _> = self
            .candidates
            .iter()
            .map(|c| (c.id, f64::from_bits(c.weight_bits)))
            .collect();
        let costs: BTreeMap<_, _> = self
            .candidates
            .iter()
            .filter_map(|c| Some((c.id, c.cost?)))
            .collect();
        if self.policy != POLICY || self.max_tokens.is_some() && costs.len() != weights.len() {
            return Ok(false);
        }
        let candidates = super::candidates(graph, &weights)?;
        let edges = super::incident(graph, &candidates)?;
        let mut active: BTreeSet<_> = self.optimum.iter().copied().collect();
        if self.optimum.iter().copied().ne(active.iter().copied())
            || active
                .iter()
                .any(|id| candidates.get(id).is_none_or(|c| c.excluded))
            || self.optimum_weight
                != active
                    .iter()
                    .map(|id| candidates[id].weight as u64)
                    .sum::<u64>()
        {
            return Ok(false);
        }
        let needs = super::Needs::new(&edges);
        let mut deps = vec![];
        for &(a, b, kind) in &edges {
            match kind {
                EdgeKind::Supersedes if active.contains(&b) => return Ok(false),
                EdgeKind::Contradicts if active.contains(&a) && active.contains(&b) => {
                    return Ok(false);
                }
                _ if needs.has(a, kind) && candidates.contains_key(&a) => {
                    if active.contains(&a) && !active.contains(&b) {
                        return Ok(false);
                    }
                    deps.push((a, b));
                }
                _ => (),
            }
        }
        let budget = self.max_tokens.map(|max_tokens| TokenBudget {
            max_tokens,
            costs: &costs,
        });
        super::prune_unused(&mut active, &candidates, &deps);
        let mut replay = Self::default();
        replay.events.extend(
            self.optimum
                .iter()
                .filter(|id| !active.contains(id))
                .copied()
                .map(StageEvent::Unused),
        );
        if let Some(b) = budget {
            super::budget::fit(&mut active, &candidates, &deps, b, Some(&mut replay.events));
        }
        let conflicts = edges
            .iter()
            .filter(|(a, b, k)| {
                *k == EdgeKind::Contradicts
                    && candidates.contains_key(a)
                    && candidates.contains_key(b)
            })
            .filter_map(
                |&(a, b, _)| match (active.contains(&a), active.contains(&b)) {
                    (true, false) => Some((a, b)),
                    (false, true) => Some((b, a)),
                    _ => None,
                },
            )
            .collect::<BTreeSet<_>>();
        replay.finish(graph, &weights, budget, &active, edges);
        Ok(self.lock.active_nodes == active
            && self.lock.dropped_conflicts == conflicts
            && self.events == replay.events
            && self.final_cost == replay.final_cost
            && self.edges == replay.edges
            && self.candidates == replay.candidates)
    }
}
