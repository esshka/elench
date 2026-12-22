//! BM25 and embeddings together: a node has the place of its better list.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use elench_core::{EvidenceGraph, NodeId};

use super::{Bm25Retriever, CandidateRetriever, EmbeddingOracle, Scored, candidates, to_f64};
use crate::http::invalid;
use crate::oracle::OracleError;

/// Finds a node that has the meaning of the query and none of its words: BM25 alone
/// cannot find it. The score of a node is `1 / (rrf_k + rank)` in the list where its rank
/// is better, and the best node of a list has rank 1. With the sum of the two lists, a
/// paraphrase is behind each node that is not bad in both: its BM25 rank is very low.
///
/// ponytail: compares the query with the vector of each node on each call. Use an index
/// for an approximate search when the graph is large.
pub struct HybridRetriever<E> {
    pub bm25: Bm25Retriever,
    /// A higher value makes the difference between two ranks smaller.
    pub rrf_k: f64,
    /// A node with a lower cosine similarity to the query is not in the vector list, so
    /// a node on a different subject does not become a candidate. The range of the
    /// similarity is different for each embedding model: calibrate the value.
    pub min_cosine: f64,
    embedder: E,
    // An id is a hash of the text of its node, so the vector of an id does not change.
    vectors: Mutex<BTreeMap<NodeId, Vec<f32>>>,
}

impl<E> HybridRetriever<E> {
    pub fn new(embedder: E) -> Self {
        Self {
            bm25: Bm25Retriever::default(),
            rrf_k: 60.0,
            min_cosine: 0.25,
            embedder,
            vectors: Mutex::default(),
        }
    }

    pub fn embedder(&self) -> &E {
        &self.embedder
    }

    fn vectors(&self) -> std::sync::MutexGuard<'_, BTreeMap<NodeId, Vec<f32>>> {
        // A panic of a different thread leaves a map that is still correct.
        self.vectors.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<E: EmbeddingOracle> HybridRetriever<E> {
    /// Stores the vector of each node that has none, and gives the vector of the query.
    /// The embedder gets one call: the texts of the nodes in id order, then the query.
    async fn embed_new(
        &self,
        nodes: &[(NodeId, &str)],
        query: &str,
    ) -> Result<Vec<f32>, OracleError> {
        let new: Vec<(NodeId, &str)> = {
            let vectors = self.vectors();
            let has_none = |(id, _): &(NodeId, &str)| !vectors.contains_key(id);
            nodes.iter().copied().filter(has_none).collect()
        };
        let mut texts: Vec<String> = new.iter().map(|(_, text)| (*text).to_string()).collect();
        texts.push(query.to_string());
        let mut fresh = self.embedder.embed(&texts).await?;
        if fresh.len() != texts.len() {
            return Err(invalid(format!(
                "{} vectors for {} texts",
                fresh.len(),
                texts.len()
            )));
        }
        let of_query = fresh.pop().unwrap_or_default();
        let mut vectors = self.vectors();
        for ((id, _), vector) in new.into_iter().zip(fresh) {
            vectors.insert(id, vector);
        }
        Ok(of_query)
    }

    /// The nodes with a cosine similarity to the query of `min_cosine` or more, best
    /// first.
    fn semantic(
        &self,
        nodes: &[(NodeId, &str)],
        of_query: &[f32],
    ) -> Result<Vec<Scored>, OracleError> {
        let vectors = self.vectors();
        let mut found = Vec::new();
        for (id, _) in nodes {
            let of_node = vectors.get(id).map_or(&[][..], Vec::as_slice);
            let score = cosine(of_query, of_node)?;
            if score >= self.min_cosine {
                found.push(Scored { id: *id, score });
            }
        }
        found.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.id.cmp(&b.id)));
        Ok(found)
    }
}

impl<E: EmbeddingOracle> CandidateRetriever for HybridRetriever<E> {
    async fn top_k(
        &self,
        graph: &EvidenceGraph,
        query: &str,
        k: usize,
    ) -> Result<Vec<Scored>, OracleError> {
        let nodes: Vec<(NodeId, &str)> = candidates(graph)
            .map(|(id, node)| (id, node.text.as_str()))
            .collect();
        // No call to the embedder for a result that is empty, as with BM25 alone.
        if k == 0 || nodes.is_empty() || query.trim().is_empty() {
            return Ok(Vec::new());
        }
        let of_query = self.embed_new(&nodes, query).await?;
        let lexical = self.bm25.rank(graph, query, usize::MAX);
        let semantic = self.semantic(&nodes, &of_query)?;

        // The better score, and the sum for two nodes with an equal better score.
        let mut fused: BTreeMap<NodeId, (f64, f64)> = BTreeMap::new();
        for list in [lexical, semantic] {
            for (position, scored) in list.iter().enumerate() {
                let score = 1.0 / (self.rrf_k + to_f64(position + 1));
                let (best, sum) = fused.entry(scored.id).or_default();
                *best = best.max(score);
                *sum += score;
            }
        }
        let mut found: Vec<(NodeId, (f64, f64))> = fused.into_iter().collect();
        found.sort_by(|(a, (best_a, sum_a)), (b, (best_b, sum_b))| {
            best_b
                .total_cmp(best_a)
                .then(sum_b.total_cmp(sum_a))
                .then(a.cmp(b))
        });
        found.truncate(k);
        Ok(found
            .into_iter()
            .map(|(id, (score, _))| Scored { id, score })
            .collect())
    }
}

/// 0 for a vector of zeros, so that such a vector is similar to no text.
fn cosine(a: &[f32], b: &[f32]) -> Result<f64, OracleError> {
    if a.len() != b.len() {
        return Err(invalid(format!(
            "a vector of {} numbers and a vector of {} numbers cannot be compared",
            a.len(),
            b.len()
        )));
    }
    let dot = |a: &[f32], b: &[f32]| -> f64 {
        a.iter()
            .zip(b)
            .map(|(a, b)| f64::from(*a) * f64::from(*b))
            .sum()
    };
    let lengths = (dot(a, a) * dot(b, b)).sqrt();
    Ok(if lengths > 0.0 {
        dot(a, b) / lengths
    } else {
        0.0
    })
}

#[cfg(test)]
mod tests;
