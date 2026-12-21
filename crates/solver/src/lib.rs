//! Assembly of `context.lock`: the consistent set of candidate nodes with the highest
//! total weight. Pure: no I/O, no async, no clock, no randomness.

mod budget;
mod search;
mod trace;
pub use trace::{DecisionTrace, Disposition, StageEvent, WeightedCandidate, solve_traced};

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;

use elench_core::{ContextLock, EdgeKind, EvidenceGraph, NodeId, NodeKind};
use rustsat::instances::BasicVarManager;
use rustsat::solvers::Solve as _;
use rustsat::types::{Lit, TernaryVal, Var};
use rustsat_cadical::CaDiCaL;
use thiserror::Error;

// A change to this value changes the solved contexts: it needs a changelog entry.
const WEIGHT_STEPS: f64 = 10_000.0;

/// A hard limit on the sum of the token costs of the selected nodes.
#[derive(Clone, Copy, Debug)]
pub struct TokenBudget<'a> {
    pub max_tokens: usize,
    /// Must have an entry for each candidate.
    pub costs: &'a BTreeMap<NodeId, usize>,
}

#[derive(Clone, Debug, PartialEq, Error)]
pub enum SolveError {
    #[error("candidate {0} is not in the graph")]
    UnknownNode(NodeId),
    #[error("weight {weight} of candidate {node} is not a number")]
    InvalidWeight { node: NodeId, weight: f64 },
    #[error("candidate {0} has no token cost")]
    MissingTokenCost(NodeId),
    #[error("too many candidates for the SAT solver")]
    TooManyCandidates,
    #[error("SAT solver error: {0}")]
    Backend(String),
}

/// A source that the context must take with a candidate: `(derived, dependency)`.
type Dependency = (NodeId, NodeId);

struct Candidate {
    weight: usize,
    /// A dirty derived memory or a retired rule: never selected.
    excluded: bool,
}

/// Selects the candidates (the keys of `weights`) for one context.
///
/// A weight is clamped to `[0, 1]`. A node that is not a candidate is never selected, so
/// a derived memory is selected only if the dependencies that it cites are candidates too.
///
/// Without a budget, the result has the maximum total weight. With a budget, the result
/// obeys the limit, but its weight is not always the maximum (see `budget.rs`).
pub fn solve(
    graph: &EvidenceGraph,
    generation: u64,
    weights: &BTreeMap<NodeId, f64>,
    budget: Option<TokenBudget<'_>>,
) -> Result<ContextLock, SolveError> {
    solve_inner(graph, generation, weights, budget, None)
}

fn incident(
    graph: &EvidenceGraph,
    candidates: &BTreeMap<NodeId, Candidate>,
) -> Result<BTreeSet<(NodeId, NodeId, EdgeKind)>, SolveError> {
    // Only the edges of the candidates: the cost of a solve must not grow with the graph.
    let mut edges = BTreeSet::new();
    for &id in candidates.keys() {
        edges.extend(
            graph
                .edges_of(id)
                .map_err(|_| SolveError::UnknownNode(id))?,
        );
    }

    Ok(edges)
}

/// The edges of `edges` that bind a selection. A node with `Cites` edges needs only the
/// dependencies that it cites. Each other node needs its full manifest.
struct Needs(BTreeSet<NodeId>);

impl Needs {
    fn new(edges: &BTreeSet<(NodeId, NodeId, EdgeKind)>) -> Self {
        let citing = edges.iter().filter(|(_, _, kind)| *kind == EdgeKind::Cites);
        Self(citing.map(|&(from, _, _)| from).collect())
    }

    fn has(&self, from: NodeId, kind: EdgeKind) -> bool {
        match kind {
            EdgeKind::Cites => true,
            EdgeKind::DependsOn => !self.0.contains(&from),
            _ => false,
        }
    }
}

fn solve_inner(
    graph: &EvidenceGraph,
    generation: u64,
    weights: &BTreeMap<NodeId, f64>,
    budget: Option<TokenBudget<'_>>,
    mut trace: Option<&mut DecisionTrace>,
) -> Result<ContextLock, SolveError> {
    let candidates = candidates(graph, weights)?;
    if let Some(budget) = budget
        && let Some(&id) = candidates.keys().find(|id| !budget.costs.contains_key(id))
    {
        return Err(SolveError::MissingTokenCost(id));
    }
    let count = u32::try_from(candidates.len()).map_err(|_| SolveError::TooManyCandidates)?;
    if count == 0 {
        return Ok(ContextLock {
            generation,
            ..ContextLock::default()
        });
    }
    let lits: BTreeMap<NodeId, Lit> = candidates.keys().copied().zip(0..).map(lit).collect();
    let edges = incident(graph, &candidates)?;
    let needs = Needs::new(&edges);
    let mut solver = CaDiCaL::default();
    // A candidate that is in no clause must have a value in the solution too.
    backend(solver.reserve(Var::new(count - 1)))?;
    for (&id, candidate) in &candidates {
        if candidate.excluded {
            backend(solver.add_unit(!lits[&id]))?;
        }
    }
    for &(from, to, kind) in &edges {
        match (kind, lits.get(&from), lits.get(&to)) {
            (EdgeKind::Contradicts, Some(&a), Some(&b)) => backend(solver.add_binary(!a, !b))?,
            (EdgeKind::Supersedes, _, Some(&old)) => backend(solver.add_unit(!old))?,
            (_, Some(&derived), Some(&dep)) if needs.has(from, kind) => {
                backend(solver.add_binary(!derived, dep))?;
            }
            (_, Some(&derived), None) if needs.has(from, kind) => {
                backend(solver.add_unit(!derived))?;
            }
            _ => {}
        }
    }

    let soft = candidates
        .iter()
        .filter(|(_, candidate)| candidate.weight > 0)
        .map(|(id, candidate)| (lits[id], candidate.weight))
        .collect();
    let mut vars = BasicVarManager::from_next_free(Var::new(count));
    let assumptions = search::maximize(&mut solver, &mut vars, soft)?;

    let mut active = BTreeSet::new();
    for (&id, &lit) in &lits {
        if backend(solver.lit_val(lit))? != TernaryVal::False {
            active.insert(id);
        }
    }
    let depends_on: Vec<Dependency> = edges
        .iter()
        .filter(|&&(from, _, kind)| needs.has(from, kind) && lits.contains_key(&from))
        .map(|&(from, to, _)| (from, to))
        .collect();
    if let Some(t) = trace.as_deref_mut() {
        t.optimum = active.iter().copied().collect();
        t.optimum_weight = active.iter().map(|id| candidates[id].weight as u64).sum();
        t.tied = trace::has_alternative(&mut solver, &lits, &active, &candidates, &assumptions)?;
    }
    prune_unused(&mut active, &candidates, &depends_on);
    if let Some(t) = trace.as_deref_mut() {
        t.events.extend(
            t.optimum
                .iter()
                .filter(|id| !active.contains(id))
                .copied()
                .map(StageEvent::Unused),
        );
    }
    if let Some(budget) = budget {
        budget::fit(
            &mut active,
            &candidates,
            &depends_on,
            budget,
            trace.as_deref_mut().map(|t| &mut t.events),
        );
    }

    let dropped_conflicts = edges
        .iter()
        .filter(|(_, _, kind)| *kind == EdgeKind::Contradicts)
        .filter(|(a, b, _)| lits.contains_key(a) && lits.contains_key(b))
        .filter_map(
            |&(a, b, _)| match (active.contains(&a), active.contains(&b)) {
                (true, false) => Some((a, b)),
                (false, true) => Some((b, a)),
                _ => None,
            },
        )
        .collect();

    if let Some(t) = trace {
        t.finish(graph, weights, budget, &active, edges);
    }
    Ok(ContextLock {
        generation,
        active_nodes: active,
        dropped_conflicts,
    })
}

fn candidates(
    graph: &EvidenceGraph,
    weights: &BTreeMap<NodeId, f64>,
) -> Result<BTreeMap<NodeId, Candidate>, SolveError> {
    weights
        .iter()
        .map(|(&node, &weight)| {
            if weight.is_nan() {
                return Err(SolveError::InvalidWeight { node, weight });
            }
            let kind = &graph.get(node).ok_or(SolveError::UnknownNode(node))?.kind;
            let candidate = Candidate {
                weight: quantize(weight),
                excluded: matches!(
                    kind,
                    NodeKind::DerivedMemory { dirty: true, .. }
                        | NodeKind::Rule { retired: true, .. }
                ),
            };
            Ok((node, candidate))
        })
        .collect()
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is in [0, 10000] after the clamp"
)]
fn quantize(weight: f64) -> usize {
    (weight.clamp(0.0, 1.0) * WEIGHT_STEPS).round() as usize
}

fn lit((id, index): (NodeId, u32)) -> (NodeId, Lit) {
    (id, Lit::positive(index))
}

/// Removes the selected nodes of weight 0 that no selected node depends on. The solver
/// has no reason to select or reject such a node, so its answer for them is arbitrary.
fn prune_unused(
    active: &mut BTreeSet<NodeId>,
    candidates: &BTreeMap<NodeId, Candidate>,
    depends_on: &[Dependency],
) {
    loop {
        let used: BTreeSet<NodeId> = depends_on
            .iter()
            .filter(|(derived, _)| active.contains(derived))
            .map(|&(_, dependency)| dependency)
            .collect();
        let before = active.len();
        active.retain(|id| candidates[id].weight > 0 || used.contains(id));
        if active.len() == before {
            return;
        }
    }
}

fn backend<T, E: Display>(result: Result<T, E>) -> Result<T, SolveError> {
    result.map_err(|error| SolveError::Backend(error.to_string()))
}

#[cfg(test)]
mod tests;
