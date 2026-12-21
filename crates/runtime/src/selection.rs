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
