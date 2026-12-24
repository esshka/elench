use std::cmp::Ordering;

use elench_core::{EdgeKind, EvidenceGraph, NodeId, NodeKind};

use super::{Engine, EngineConfig, EngineError, edge_kind};
use crate::oracle::{EdgeClass, EdgeClassification, System1Oracle, System2Oracle};
use crate::retrieval::CandidateRetriever;

/// One fact for `ingest_batch`. `timestamp` is the event time of the fact.
#[derive(Clone, Debug, PartialEq)]
pub struct NewFact {
    pub text: String,
    pub source: String,
    pub timestamp: i64,
    pub trust: f64,
    /// `false` adds the fact with no edge to an older node: the retriever and the
    /// oracle are not called for it. A later fact can still get an edge to it.
    pub relate: bool,
}

/// What the ingest of one fact did to the graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IngestedFact {
    pub id: NodeId,
    /// The new edges as `(from, to, kind)`, in the order of the candidate ids.
    pub edges: Vec<(NodeId, NodeId, EdgeKind)>,
    /// The derived memories that became dirty, sorted.
    pub dirtied: Vec<NodeId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IngestReport {
    pub id: NodeId,
    pub generation: u64,
    /// The new edges as `(from, to, kind)`, in the order of the candidate ids.
    pub edges: Vec<(NodeId, NodeId, EdgeKind)>,
    /// The derived memories that became dirty, sorted.
    pub dirtied: Vec<NodeId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IngestBatchReport {
    /// `None` for a batch with no fact: then nothing is written.
    pub generation: Option<u64>,
    /// One entry for each fact, in the order of the batch.
    pub facts: Vec<IngestedFact>,
}

impl<S1, S2, R> Engine<S1, S2, R>
where
    S1: System1Oracle,
    S2: System2Oracle,
    R: CandidateRetriever,
{
    /// Adds a fact, relates it to the most relevant nodes, and writes a new generation.
    /// `timestamp` is the event time of the fact. `now` is the time of the generation.
    pub async fn ingest_fact(
        &mut self,
        text: &str,
        source: &str,
        timestamp: i64,
        trust: f64,
        now: i64,
    ) -> Result<IngestReport, EngineError> {
        let fact = NewFact {
            text: text.into(),
            source: source.into(),
            timestamp,
            trust,
            relate: true,
        };
        let mut next = self.graph.clone();
        let ingested = self.relate(&mut next, &fact).await?;
        let generation = self.commit(next, now)?;
        Ok(IngestReport {
            id: ingested.id,
            generation,
            edges: ingested.edges,
            dirtied: ingested.dirtied,
        })
    }

    /// Adds the facts in their order and writes one generation for all of them. The
    /// graph is the same as after one `ingest_fact` call for each fact: a fact of the
    /// batch is a candidate for each later fact of the batch. If one fact gives an
    /// error, no fact of the batch is added.
    pub async fn ingest_batch(
        &mut self,
        facts: &[NewFact],
        now: i64,
    ) -> Result<IngestBatchReport, EngineError> {
        let mut next = self.graph.clone();
        let mut ingested = Vec::with_capacity(facts.len());
        for fact in facts {
            ingested.push(self.relate(&mut next, fact).await?);
        }
        let generation = if facts.is_empty() {
            None
        } else {
            Some(self.commit(next, now)?)
        };
        Ok(IngestBatchReport {
            generation,
            facts: ingested,
        })
    }

    /// Adds one fact to `graph` and relates it to the most relevant nodes of `graph`.
    async fn relate(
        &self,
        graph: &mut EvidenceGraph,
        fact: &NewFact,
    ) -> Result<IngestedFact, EngineError> {
        // The candidates come from the graph before the new fact is in it. If not, the
        // fact is a candidate for itself.
        let top_k = if fact.relate {
            self.config.ingest_top_k
        } else {
            0
        };
        let mut candidates: Vec<NodeId> = self
            .retriever
            .top_k(graph, &fact.text, top_k)
            .await?
            .into_iter()
            .map(|scored| scored.id)
            .collect();
        candidates.sort_unstable();
        let id = graph.insert_fact(
            fact.text.as_str(),
            fact.source.as_str(),
            fact.timestamp,
            fact.trust,
        )?;
        let texts: Vec<String> = candidates
            .iter()
            .map(|candidate| {
                let node = graph.get(*candidate).expect("a retrieved node");
                node.text.clone()
            })
            .collect();
        let classifications = self.system1.classify_edges(&fact.text, &texts).await?;

        let mut edges = Vec::new();
        let mut dirtied = Vec::new();
        for (&candidate, classification) in candidates.iter().zip(classifications) {
            // The time of a derived memory is its build time, not an event time.
            let order = match graph.get(candidate).map(|node| &node.kind) {
                Some(&NodeKind::SourceFact {
                    timestamp, trust, ..
                }) => Some(standing(fact, timestamp, trust)),
                _ => None,
            };
            let Some(kind) = edge_for(&self.config, &classification, order) else {
                continue;
            };
            // A fact can come late, or from a source with less trust. Then the candidate
            // supersedes the new fact.
            let candidate_wins = order == Some(Ordering::Less);
            let (from, to) = if kind == EdgeKind::Supersedes && candidate_wins {
                (candidate, id)
            } else {
                (id, candidate)
            };
            dirtied.extend(graph.add_edge(from, to, kind)?);
            edges.push((from, to, kind));
        }
        dirtied.sort_unstable();
        dirtied.dedup();
        Ok(IngestedFact { id, edges, dirtied })
    }
}

/// Compares `fact` with an older entry: more trust wins, then the later event time. Two
/// facts with the same event time are equal, because no one is the update of the other.
fn standing(fact: &NewFact, timestamp: i64, trust: f64) -> Ordering {
    match fact.timestamp.cmp(&timestamp) {
        Ordering::Equal => Ordering::Equal,
        by_time => fact.trust.total_cmp(&trust).then(by_time),
    }
}

/// The edge that one answer of the oracle gives, or no edge. `order` is the `standing` of
/// the new fact and the candidate. It is `None` for a candidate that is not a fact.
fn edge_for(
    config: &EngineConfig,
    answer: &EdgeClassification,
    order: Option<Ordering>,
) -> Option<EdgeKind> {
    // The oracle gets no dates, so it divides a true update between `Supersedes` and
    // `Contradicts`. The engine knows which fact is newer, so the sum is the evidence.
    let conflict = answer.supersedes + answer.contradicts;
    if conflict >= config.conflict_threshold && answer.supersedes >= config.supersedes_min {
        // Two facts with the same event time have no order, so no one is the update of
        // the other. No edge is the safe answer: a superseded node is never selected.
        // A derived memory has no event time. It goes out of date through its
        // dependencies, and then a rebuild replaces it. A direct edge would remove it
        // with no rebuild.
        let has_order = matches!(order, Some(Ordering::Less | Ordering::Greater));
        return has_order.then_some(EdgeKind::Supersedes);
    }
    let (class, probability) = answer.best();
    let threshold = match class {
        EdgeClass::Supports => config.edge_threshold,
        EdgeClass::Contradicts => config.contradicts_threshold,
        EdgeClass::Supersedes | EdgeClass::Unrelated => return None,
    };
    if probability >= threshold {
        edge_kind(class)
    } else {
        None
    }
}
