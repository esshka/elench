//! The frozen input to one context decision and the exact application boundary.
use crate::retrieval::{Bm25Retriever, Scored};
use elench_core::{GraphSnapshot, NodeId};
use elench_solver::DecisionTrace;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuleBound {
    Lower,
    Upper,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub compact_state: String,
    pub query: String,
    pub now: i64,
    pub max_tokens: Option<usize>,
    pub bound: RuleBound,
    pub without: Vec<NodeId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Policy {
    pub context_top_k: usize,
    pub recency_half_life: Option<i64>,
    pub ucb_beta: f64,
    pub rule_routing_threshold: f64,
    pub conflict_recency_margin: f64,
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Ranking {
    pub rules: Vec<NodeId>,
    pub routes: Vec<f64>,
    pub hits: Vec<Scored>,
    pub trust_and_recency: Vec<(NodeId, f64, f64)>,
    pub total_trials: u32,
    pub preferences: Vec<(NodeId, NodeId)>,
    pub expanded: Vec<NodeId>,
    pub before_preference: Vec<(NodeId, u64)>,
    pub costs: Vec<(NodeId, usize)>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelSelection {
    pub request: Request,
    pub policy: Policy,
    pub router: String,
    pub bm25: Option<Bm25Retriever>,
    pub ranking: Ranking,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub enum Source {
    Local { generation: Option<u64> },
    Model(Box<ModelSelection>),
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Section {
    Rule,
    Fact,
    Conclusion,
    Local,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub section: Section,
    pub id: NodeId,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Render {
    pub renderer: String,
    pub spans: Vec<Span>,
    pub bytes: Vec<u8>,
}

/// A prepared context. This does not assert that an application used the bytes.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Selection {
    pub graph: GraphSnapshot,
    pub source: Source,
    pub decision: DecisionTrace,
    pub render: Render,
}

use crate::local::{LocalError, render_selection};
use elench_core::EvidenceGraph;
use elench_solver::{TokenBudget, solve_traced};
use std::collections::BTreeMap;

mod wire;
pub(crate) use wire::save_local;
pub use wire::{Bundle, SelectionArchive, open};

type Result<T> = std::result::Result<T, LocalError>;
const INVALID: LocalError = LocalError::Invalid("invalid selection package");
const MISMATCH: LocalError = LocalError::Invalid("selection mismatch");

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    Decision,
    Full,
}

type Inputs = (BTreeMap<NodeId, f64>, BTreeMap<NodeId, usize>);

impl Selection {
    fn inputs(&self, graph: &EvidenceGraph, full: bool) -> Result<Inputs> {
        match &self.source {
            Source::Model(model) => {
                if self.decision.max_tokens != model.request.max_tokens {
                    return Err(INVALID);
                }
                model.rerank(graph, full)
            }
            Source::Local { generation } => {
                if self.decision.lock.generation != generation.unwrap_or_default()
                    || self.decision.max_tokens.is_some()
                {
                    return Err(INVALID);
                }
                let mut weights = BTreeMap::new();
                for (id, _) in graph.nodes() {
                    if graph.current_position(id)?.is_some() {
                        weights.insert(id, 1.0);
                    }
                }
                Ok((weights, BTreeMap::new()))
            }
        }
    }

    fn show(&self, graph: &EvidenceGraph, lock: &elench_core::ContextLock) -> Result<Render> {
        match self.source {
            Source::Local { generation } => render_selection(graph, lock, generation),
            Source::Model(_) => Ok(crate::engine::render_model(graph, lock)),
        }
    }

    fn validate(&self) -> Result<EvidenceGraph> {
        let graph = EvidenceGraph::restore(&self.graph)?;
        if graph.snapshot() != self.graph || !self.decision.consistent(&graph)? {
            return Err(INVALID);
        }
        let (weights, costs) = self.inputs(&graph, false)?;
        if weights.len() != self.decision.candidates.len()
            || self.decision.candidates.iter().any(|c| {
                weights.get(&c.id).map(|w| w.to_bits()) != Some(c.weight_bits)
                    || self.decision.max_tokens.is_some() && costs.get(&c.id) != c.cost.as_ref()
            })
        {
            return Err(INVALID);
        }
        if self.show(&graph, &self.decision.lock)? != self.render {
            return Err(LocalError::Invalid("renderer mismatch"));
        }
        Ok(graph)
    }

    /// Repeat selection from frozen weights or from the whole graph.
    /// The model path uses recorded routing. No oracle runs here.
    pub fn reselect(&self, scope: Scope) -> Result<Render> {
        let graph = EvidenceGraph::restore(&self.graph)?;
        let fresh = match scope {
            Scope::Decision => self.decision.resolve(&graph)?,
            Scope::Full => {
                let (weights, costs) = self.inputs(&graph, true)?;
                let budget = self.decision.max_tokens.map(|max_tokens| TokenBudget {
                    max_tokens,
                    costs: &costs,
                });
                solve_traced(&graph, self.decision.lock.generation, &weights, budget)?
            }
        };
        if fresh != self.decision {
            return Err(MISMATCH);
        }
        let render = self.show(&graph, &fresh.lock)?;
        if render != self.render {
            return Err(LocalError::Invalid("renderer mismatch"));
        }
        Ok(render)
    }
}

impl Bundle {
    /// Compare evidence, policy and rendering separately from the selected IDs.
    #[must_use]
    pub fn diff(&self, other: &Self) -> serde_json::Value {
        let a = self.selection();
        let b = other.selection();
        let rules = |s: &Selection| {
            s.graph
                .nodes
                .iter()
                .filter(|n| matches!(n.kind, elench_core::NodeKind::Rule { .. }))
                .cloned()
                .collect::<Vec<_>>()
        };
        serde_json::json!({
            "before": self.id(), "after":other.id(),
            "scope_changed":self.decision_only()!=other.decision_only(),
            "graph_changed":a.graph!=b.graph,"rules_changed":rules(a)!=rules(b),
            "source_changed":a.source!=b.source,"decision_changed":a.decision!=b.decision,
            "selection_changed":a.decision.lock.active_nodes!=b.decision.lock.active_nodes,
            "render_changed":a.render!=b.render
        })
    }

    #[must_use]
    pub fn redact(&self) -> serde_json::Value {
        let s = self.selection();
        crate::local::portable::inspection::metadata(
            "selection",
            s.graph.nodes.len(),
            s.decision.lock.active_nodes.len(),
        )
    }
}
