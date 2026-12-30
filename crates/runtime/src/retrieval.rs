use std::collections::BTreeSet;
use std::future::Future;

use elench_core::{EvidenceGraph, Node, NodeId, NodeKind};

use crate::cache::Cached;
use crate::mock::MockEmbedder;
use crate::oracle::OracleError;

mod embedding;
mod hybrid;

pub use embedding::{EmbedConfig, EmbeddingOracle, OpenAiEmbeddingClient};
pub use hybrid::HybridRetriever;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Scored {
    pub id: NodeId,
    /// Higher is more relevant. Always more than 0.
    pub score: f64,
}

/// Selects the nodes that are most relevant to a text.
pub trait CandidateRetriever: Send + Sync {
    /// Return the exact lexical policy only when BM25 alone produced the hits.
    fn bm25_policy(&self) -> Option<Bm25Retriever> {
        None
    }

    /// At most `k` facts and derived memories that are not superseded, best first. A
    /// retriever that calls a model can give an error.
    fn top_k(
        &self,
        graph: &EvidenceGraph,
        query: &str,
        k: usize,
    ) -> impl Future<Output = Result<Vec<Scored>, OracleError>> + Send;
}

/// The nodes that a retriever can select: no rule and no superseded node, in id order.
fn candidates(graph: &EvidenceGraph) -> impl Iterator<Item = (NodeId, &Node)> {
    graph
        .nodes()
        .filter(|(_, node)| !matches!(node.kind, NodeKind::Rule { .. }))
        .filter(|&(id, _)| !graph.is_superseded(id).unwrap_or(true))
}

/// Lexical retrieval with the BM25 formula.
///
/// ponytail: reads all node texts on each call. Keep an inverted index, or use
/// embeddings, when the graph is large.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Bm25Retriever {
    pub k1: f64,
    pub b: f64,
}

impl Default for Bm25Retriever {
    fn default() -> Self {
        Self { k1: 1.2, b: 0.75 }
    }
}

impl CandidateRetriever for Bm25Retriever {
    fn bm25_policy(&self) -> Option<Bm25Retriever> {
        Some(*self)
    }
    async fn top_k(
        &self,
        graph: &EvidenceGraph,
        query: &str,
        k: usize,
    ) -> Result<Vec<Scored>, OracleError> {
        Ok(self.rank(graph, query, k))
    }
}

impl Bm25Retriever {
    /// The result of `top_k`. This retriever calls no model, so the function is not
    /// async and gives no error.
    #[must_use]
    pub fn rank(&self, graph: &EvidenceGraph, query: &str, k: usize) -> Vec<Scored> {
        let terms = terms(query);
        let documents: Vec<(NodeId, Counts)> = candidates(graph)
            .map(|(id, node)| {
                let mut counts = Counts::new(&terms);
                each_token(&node.text, |word| counts.add(&terms, word));
                (id, counts)
            })
            .collect();
        let ranked = self.rank_counts(&documents, k);
        let scored = ranked
            .into_iter()
            .map(|(id, score)| Scored { id: *id, score });
        scored.collect()
    }

    /// The best `k` documents with a word of the query. All counts are for the same terms.
    pub(crate) fn rank_counts<'a, T: Ord>(
        &self,
        documents: &'a [(T, Counts)],
        k: usize,
    ) -> Vec<(&'a T, f64)> {
        let Some((_, first)) = documents.first().filter(|_| k > 0) else {
            return Vec::new();
        };

        let count = to_f64(documents.len());
        let mean_length = to_f64(documents.iter().map(|(_, counts)| counts.length).sum()) / count;
        let rarities: Vec<f64> = (0..first.of_terms.len())
            .map(|term| {
                let with_term = documents
                    .iter()
                    .filter(|(_, counts)| counts.of_terms[term] > 0)
                    .count();
                let with_term = to_f64(with_term);
                ((count - with_term + 0.5) / (with_term + 0.5) + 1.0).ln()
            })
            .collect();

        let mut scored: Vec<(&T, f64)> = documents
            .iter()
            .map(|(id, counts)| {
                let length = to_f64(counts.length);
                let score = rarities
                    .iter()
                    .zip(&counts.of_terms)
                    .map(|(rarity, frequency)| {
                        let frequency = to_f64(*frequency);
                        let saturation = frequency * (self.k1 + 1.0)
                            / (frequency
                                + self.k1 * (1.0 - self.b + self.b * length / mean_length));
                        rarity * saturation
                    })
                    .sum();
                (id, score)
            })
            .filter(|(_, score)| *score > 0.0)
            .collect();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(b.0)));
        scored.truncate(k);
        scored
    }
}

/// The different words of a query, in order.
pub(crate) fn terms(query: &str) -> Vec<String> {
    let words: BTreeSet<String> = tokens(query).into_iter().collect();
    words.into_iter().collect()
}

/// The number of the words of a document, and how frequently it has each term of a query.
pub(crate) struct Counts {
    length: usize,
    of_terms: Vec<usize>,
}

impl Counts {
    pub(crate) fn new(terms: &[String]) -> Self {
        Self {
            length: 0,
            of_terms: vec![0; terms.len()],
        }
    }

    pub(crate) fn add(&mut self, terms: &[String], word: &str) {
        self.length += 1;
        if let Some(term) = terms.iter().position(|term| term == word) {
            self.of_terms[term] += 1;
        }
    }
}

/// The retriever of a configuration: BM25 alone, or BM25 with the embeddings of a
/// server or of a table.
#[allow(
    clippy::large_enum_variant,
    reason = "an engine has one value of this type"
)]
pub enum AnyRetriever {
    Bm25(Bm25Retriever),
    Hybrid(HybridRetriever<Cached<OpenAiEmbeddingClient>>),
    Mock(HybridRetriever<MockEmbedder>),
}

impl AnyRetriever {
    /// The version of the embedder, or `None` for BM25 alone.
    #[must_use]
    pub fn embedder_version(&self) -> Option<&str> {
        match self {
            Self::Bm25(_) => None,
            Self::Hybrid(retriever) => Some(retriever.embedder().version()),
            Self::Mock(retriever) => Some(retriever.embedder().version()),
        }
    }
}

impl CandidateRetriever for AnyRetriever {
    fn bm25_policy(&self) -> Option<Bm25Retriever> {
        match self {
            Self::Bm25(policy) => Some(*policy),
            _ => None,
        }
    }
    async fn top_k(
        &self,
        graph: &EvidenceGraph,
        query: &str,
        k: usize,
    ) -> Result<Vec<Scored>, OracleError> {
        match self {
            Self::Bm25(retriever) => retriever.top_k(graph, query, k).await,
            Self::Hybrid(retriever) => retriever.top_k(graph, query, k).await,
            Self::Mock(retriever) => retriever.top_k(graph, query, k).await,
        }
    }
}

pub(crate) fn tokens(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    each_token(text, |word| words.push(word.clone()));
    words
}

/// Gives each word of a text to `see`, in lowercase. All words use one buffer: a new
/// `String` for each word was the largest cost of a search.
pub(crate) fn each_token(text: &str, mut see: impl FnMut(&mut String)) {
    let mut word = String::new();
    let parts = text.split(|character: char| !character.is_alphanumeric());
    for part in parts.filter(|part| !part.is_empty()) {
        word.clear();
        if part.is_ascii() {
            word.push_str(part);
            word.make_ascii_lowercase();
        } else {
            word.push_str(&part.to_lowercase());
        }
        see(&mut word);
    }
}

#[allow(
    clippy::cast_precision_loss,
    reason = "a count of words or nodes is far below 2^52"
)]
fn to_f64(count: usize) -> f64 {
    count as f64
}

#[cfg(test)]
mod tests {
    use elench_core::EdgeKind;

    use super::*;

    fn graph_with(texts: &[&str]) -> (EvidenceGraph, Vec<NodeId>) {
        let mut graph = EvidenceGraph::new();
        let ids = texts
            .iter()
            .map(|text| graph.insert_fact(*text, "test", 0, 1.0).unwrap())
            .collect();
        (graph, ids)
    }

    fn ids(scored: &[Scored]) -> Vec<NodeId> {
        scored.iter().map(|scored| scored.id).collect()
    }

    #[test]
    fn the_node_with_the_query_words_comes_first() {
        let (graph, nodes) = graph_with(&[
            "The office is in Paris.",
            "The cat sleeps on the sofa.",
            "Paris has a new office for the sales team.",
        ]);
        let found = Bm25Retriever::default().rank(&graph, "Where is the office in Paris?", 2);

        assert_eq!(found.len(), 2);
        assert!(ids(&found).contains(&nodes[0]));
        assert!(ids(&found).contains(&nodes[2]));
        assert!(found[0].score >= found[1].score);
    }

    #[test]
    fn a_node_without_a_query_word_is_not_found() {
        let (graph, _) = graph_with(&["The cat sleeps."]);
        assert!(
            Bm25Retriever::default()
                .rank(&graph, "office", 5)
                .is_empty()
        );
    }

    #[test]
    fn an_empty_query_or_an_empty_graph_finds_nothing() {
        let (graph, _) = graph_with(&["The cat sleeps."]);
        assert!(Bm25Retriever::default().rank(&graph, "  ", 5).is_empty());
        assert!(
            Bm25Retriever::default()
                .rank(&EvidenceGraph::new(), "cat", 5)
                .is_empty()
        );
    }

    #[test]
    fn the_match_ignores_case_and_punctuation() {
        let (graph, nodes) = graph_with(&["OFFICE, in: paris!"]);
        let found = Bm25Retriever::default().rank(&graph, "paris office", 5);
        assert_eq!(ids(&found), vec![nodes[0]]);
    }

    #[test]
    fn at_most_k_nodes_are_found() {
        let texts: Vec<String> = (0..10).map(|i| format!("office number {i}")).collect();
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        let (graph, _) = graph_with(&texts);

        assert_eq!(Bm25Retriever::default().rank(&graph, "office", 3).len(), 3);
        assert!(
            Bm25Retriever::default()
                .rank(&graph, "office", 0)
                .is_empty()
        );
    }

    #[test]
    fn equal_scores_are_in_id_order() {
        let (graph, mut nodes) = graph_with(&["office a", "office b", "office c"]);
        nodes.sort_unstable();
        let found = Bm25Retriever::default().rank(&graph, "office", 3);
        assert_eq!(ids(&found), nodes);
    }

    #[test]
    fn superseded_nodes_and_rules_are_not_found() {
        let (mut graph, nodes) = graph_with(&["office in Paris", "office in Berlin"]);
        graph
            .add_edge(nodes[1], nodes[0], EdgeKind::Supersedes)
            .unwrap();
        graph.insert_rule("office rule", 3).unwrap();

        let found = Bm25Retriever::default().rank(&graph, "office", 5);
        assert_eq!(ids(&found), vec![nodes[1]]);
    }

    #[test]
    fn a_derived_memory_is_found() {
        let (mut graph, nodes) = graph_with(&["office in Paris"]);
        let derived = graph
            .insert_derived("the team travels to the Paris office", 0, &[nodes[0]])
            .unwrap();

        let found = Bm25Retriever::default().rank(&graph, "team travels", 5);
        assert_eq!(ids(&found), vec![derived]);
    }
}
