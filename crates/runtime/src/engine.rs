use std::collections::BTreeSet;
use std::sync::Arc;

use elench_core::{
    EdgeKind, EvidenceGraph, GraphError, NodeId, NodeKind, RewardEstimator, RuleStats,
};
use elench_solver::SolveError;
use elench_store::{Store, StoreError};
use thiserror::Error;

use crate::oracle::{EdgeClass, OracleError, System1Oracle, System2Oracle};
use crate::retrieval::CandidateRetriever;

mod context;
pub(crate) use context::stale_reason;
mod evolve;
mod ingest;
mod prune;
mod recompute;
mod run;
pub(crate) use run::render as render_model;

pub use evolve::history::{EvolutionReceipt, RuleVersions, Trial};
pub use evolve::{EditOutcome, EvalTask, Evaluator, EvolveReport, Probe};
pub use ingest::{IngestBatchReport, IngestReport, IngestedFact, NewFact};
pub use prune::PruneReport;
pub use recompute::{RecomputeReceipt, RecomputeReport};
pub use run::TaskRun;

/// The thresholds are not calibrated yet. See the open points in the README.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct EngineConfig {
    /// How many nodes a new fact is compared with.
    pub ingest_top_k: usize,
    /// A `Supports` edge is added only if the class has this probability or more.
    pub edge_threshold: f64,
    /// The same for a `Contradicts` edge. The value is higher, because such an edge
    /// takes one of its two nodes out of a context: in the benchmark runs, most
    /// answers below 0.8 were for two facts that can be true together.
    pub contradicts_threshold: f64,
    /// A new fact supersedes a fact with a different event time if `Supersedes` plus
    /// `Contradicts` has this probability or more. The oracle gets no dates, so it
    /// divides a true update between the two classes.
    pub conflict_threshold: f64,
    /// The lowest `Supersedes` probability of such an update.
    pub supersedes_min: f64,
    /// A rebuilt derived memory keeps its id if the new text has this probability or more
    /// to mean the same as the old text.
    pub early_cutoff_threshold: f64,
    /// A rule with a lower routing probability gets weight 0.
    pub rule_routing_threshold: f64,
    /// Two facts with different event times that contradict: if the weight of the older
    /// fact is higher than the weight of the newer fact by this value or less, the newer
    /// fact gets the higher weight, so the solver keeps it. Not calibrated.
    pub conflict_recency_margin: f64,
    /// How many facts and derived memories are candidates for one context.
    pub context_top_k: usize,
    /// Seconds after which the weight of a node is one half. `None`: age has no effect.
    pub recency_half_life: Option<i64>,
    /// The exploration constant of the rule bandit.
    pub ucb_beta: f64,
    pub estimator: RewardEstimator,
    /// How many sample runs of a task one evolution step makes as evidence for the
    /// curator, if the task is not solved.
    pub rollout_branches: u32,
    /// How many times one evolution step asks the curator for edits, at most. After
    /// edits that are not kept, the curator gets them with the reason. With 0, a step
    /// only values the rules.
    pub curator_tries: u32,
    /// `false` keeps each set of edits that can be applied, with no run that measures
    /// it. This is the baseline with no gate: the playbook only grows.
    pub gate_edits: bool,
    /// `false` makes no leave-out probe, so no rule gets a value. A baseline.
    pub probe_rules: bool,
    /// How many runs with deterministic decoding give one score of a playbook in an
    /// evolution step: the score is their mean. More than 1 is for a model that gives
    /// different runs for an equal request.
    pub eval_runs: u32,
    /// The gate keeps edits only if the score goes up by this value or more. With 0, a
    /// score that is higher is sufficient.
    pub min_gain: f64,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            ingest_top_k: 8,
            edge_threshold: 0.5,
            contradicts_threshold: 0.8,
            conflict_threshold: 0.9,
            supersedes_min: 0.5,
            early_cutoff_threshold: 0.85,
            rule_routing_threshold: 0.5,
            conflict_recency_margin: 0.1,
            context_top_k: 50,
            recency_half_life: None,
            ucb_beta: 1.0,
            estimator: RewardEstimator::SampleMean,
            rollout_branches: 3,
            curator_tries: 3,
            gate_edits: true,
            probe_rules: true,
            eval_runs: 1,
            min_gain: 0.0,
        }
    }
}

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("this store belongs to LocalEngine")]
    LocalStore,
    #[error(transparent)]
    Oracle(#[from] OracleError),
    #[error(transparent)]
    Graph(#[from] GraphError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Solve(#[from] SolveError),
    #[error("the rebuild of {node} cites {cited}, which is not one of its given dependencies")]
    UnknownCitation { node: NodeId, cited: NodeId },
    #[error("the rebuild of {0} cites no dependency")]
    NoCitation(NodeId),
    #[error(
        "the rebuild of {node} gives the text and the time of {existing}, which is superseded: use a different time"
    )]
    SupersededReplacement { node: NodeId, existing: NodeId },
    #[error("an evolution step must have one branch or more")]
    NoBranches,
    #[error("an evolution step must have one run or more for each score")]
    NoEvalRuns,
    #[error("the evaluator gave the score {0}, which is not in [0, 1]")]
    InvalidScore(f64),
}

/// The graph in memory, with its store and its oracles.
///
/// Each workflow changes a copy of the graph, writes it as a new generation, and only
/// then replaces the graph. Thus an error leaves the graph equal to the head generation.
pub struct Engine<S1, S2, R> {
    graph: EvidenceGraph,
    head: Option<u64>,
    store: Arc<Store>,
    system1: S1,
    system2: S2,
    retriever: R,
    history: Option<Box<std::sync::Mutex<evolve::history::History>>>,
    config: EngineConfig,
}

impl<S1, S2, R> Engine<S1, S2, R>
where
    S1: System1Oracle,
    S2: System2Oracle,
    R: CandidateRetriever,
{
    /// Loads the head generation of the store, or starts with an empty graph.
    pub fn open(
        store: Arc<Store>,
        system1: S1,
        system2: S2,
        retriever: R,
        config: EngineConfig,
    ) -> Result<Self, EngineError> {
        let head = store.head_generation()?;
        let graph = match head {
            Some(head) => store.generation(head)?.graph,
            None => EvidenceGraph::new(),
        };
        if graph.nodes().any(|(_, node)| {
            matches!(&node.kind,
            NodeKind::SourceFact { source, .. } if source == crate::local::SOURCE)
        }) {
            return Err(EngineError::LocalStore);
        }
        Ok(Self {
            graph,
            head,
            store,
            system1,
            system2,
            retriever,
            history: None,
            config,
        })
    }

    pub fn graph(&self) -> &EvidenceGraph {
        &self.graph
    }

    pub fn system2(&self) -> &S2 {
        &self.system2
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn config(&self) -> &EngineConfig {
        &self.config
    }

    /// Adds a derived memory that the agent made from the nodes in `manifest`.
    /// `timestamp` is the time of the memory and a part of its id. `now` is the time of
    /// the generation.
    pub fn add_derived(
        &mut self,
        text: &str,
        manifest: &[NodeId],
        timestamp: i64,
        now: i64,
    ) -> Result<(NodeId, u64), EngineError> {
        let mut next = self.graph.clone();
        let id = next.insert_derived(text, timestamp, manifest)?;
        Ok((id, self.commit(next, now)?))
    }

    /// Adds a derived memory that the agent made after it read the nodes in `read`. Its
    /// text uses the nodes in `cited`: with none, it uses all of them. A cited node that
    /// is not in `read` counts as read.
    ///
    /// The agent can read a node, and then the node that replaced it. Then the old node is
    /// not a dependency. If the agent did not read the replacement, the old node stays,
    /// and the new memory is dirty from the start.
    pub fn add_conclusion(
        &mut self,
        text: &str,
        read: &[NodeId],
        cited: &[NodeId],
        timestamp: i64,
        now: i64,
    ) -> Result<(NodeId, u64), EngineError> {
        let mut next = self.graph.clone();
        let read: BTreeSet<NodeId> = read.iter().chain(cited).copied().collect();
        // The node, or the nodes that replaced it if the agent read all of them.
        let current = |ids: &mut dyn Iterator<Item = NodeId>| {
            let mut current = BTreeSet::new();
            for id in ids {
                let latest = next.latest(id)?;
                if latest.iter().all(|newer| read.contains(newer)) {
                    current.extend(latest);
                } else {
                    current.insert(id);
                }
            }
            Ok::<Vec<NodeId>, GraphError>(current.into_iter().collect())
        };
        let manifest = current(&mut read.iter().copied())?;
        let citations = current(&mut cited.iter().copied())?;
        let id = next.insert_derived(text, timestamp, &manifest)?;
        if !citations.is_empty() {
            next.cite(id, &citations)?;
        }
        Ok((id, self.commit(next, now)?))
    }

    /// The facts and the derived memories that are most relevant to `query`, best first,
    /// `limit` at most. It changes nothing. A dirty derived memory can be in the result.
    pub async fn search(&self, query: &str, limit: usize) -> Result<Vec<NodeId>, EngineError> {
        let found = self.retriever.top_k(&self.graph, query, limit).await?;
        Ok(found.into_iter().map(|scored| scored.id).collect())
    }

    pub fn add_rule(
        &mut self,
        text: &str,
        token_cost: usize,
        now: i64,
    ) -> Result<(NodeId, u64), EngineError> {
        let mut next = self.graph.clone();
        let id = next.insert_rule(text, token_cost)?;
        Ok((id, self.commit(next, now)?))
    }

    /// Moves the head of the store to an earlier generation and loads its graph. No
    /// generation is erased.
    pub fn rollback(&mut self, target: u64) -> Result<(), EngineError> {
        let graph = self.store.generation(target)?.graph;
        self.store.rollback(target)?;
        self.graph = graph;
        self.head = Some(target);
        Ok(())
    }

    fn commit(&mut self, mut next: EvidenceGraph, now: i64) -> Result<u64, EngineError> {
        let generation = self.store.commit_tracked(&mut next, None, now)?;
        self.graph = next;
        self.head = Some(generation);
        Ok(generation)
    }
}

/// A rule that is not superseded and not retired.
struct ActiveRule {
    id: NodeId,
    text: String,
    stats: RuleStats,
    token_cost: usize,
}

/// Sorted by id. The bandit pool, the playbook and the context use these rules only.
fn active_rules(graph: &EvidenceGraph) -> Vec<ActiveRule> {
    graph
        .nodes()
        .filter(|&(id, _)| !graph.is_superseded(id).unwrap_or(true))
        .filter_map(|(id, node)| match node.kind {
            NodeKind::Rule {
                stats,
                token_cost,
                retired: false,
            } => Some(ActiveRule {
                id,
                text: node.text.clone(),
                stats,
                token_cost,
            }),
            _ => None,
        })
        .collect()
}

// ponytail: four characters for each token is an estimate. Use the tokenizer of the
// System 2 model when the budget must be exact.
fn estimate_tokens(text: &str) -> usize {
    // Characters, not bytes: a text that is not ASCII must not cost two to four times more.
    text.chars().count().div_ceil(4)
}

fn timestamp_of(graph: &EvidenceGraph, id: NodeId) -> Option<i64> {
    match graph.get(id)?.kind {
        NodeKind::SourceFact { timestamp, .. } | NodeKind::DerivedMemory { timestamp, .. } => {
            Some(timestamp)
        }
        NodeKind::Rule { .. } => None,
    }
}

fn edge_kind(class: EdgeClass) -> Option<EdgeKind> {
    match class {
        EdgeClass::Supports => Some(EdgeKind::Supports),
        EdgeClass::Contradicts => Some(EdgeKind::Contradicts),
        EdgeClass::Supersedes => Some(EdgeKind::Supersedes),
        EdgeClass::Unrelated => None,
    }
}

#[cfg(test)]
mod tests;
