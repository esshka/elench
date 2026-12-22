use std::sync::Arc;

use elench_core::EdgeKind;
use elench_store::Store;

use super::*;
use crate::cache::Cached;
use crate::mock::MockEmbedder;

const OFFICE: &str = "The office is in Paris.";
const HQ: &str = "Our headquarters moved to Berlin.";
const CAT: &str = "A cat sleeps on a sofa.";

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

/// The office and the headquarters are near, and the cat is far from the two.
fn embedder() -> MockEmbedder {
    MockEmbedder::default()
        .vector(OFFICE, &[1.0, 0.0])
        .vector(HQ, &[0.9, 0.1])
        .vector(CAT, &[0.0, 1.0])
}

/// Gives each text the same vector, and keeps the texts of each call.
#[derive(Default)]
struct Recorder(Mutex<Vec<Vec<String>>>);

impl EmbeddingOracle for Recorder {
    fn version(&self) -> &'static str {
        "recorder"
    }

    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, OracleError> {
        self.0.lock().unwrap().push(texts.to_vec());
        Ok(vec![vec![1.0]; texts.len()])
    }
}

#[tokio::test]
async fn a_paraphrase_with_no_shared_word_is_found() {
    let (graph, nodes) = graph_with(&[OFFICE, CAT]);
    assert!(Bm25Retriever::default().rank(&graph, HQ, 5).is_empty());

    let found = HybridRetriever::new(embedder())
        .top_k(&graph, HQ, 5)
        .await
        .unwrap();

    // The cosine of the cat is 0.11, below the limit of 0.25.
    assert_eq!(ids(&found), vec![nodes[0]]);
    assert!((found[0].score - 1.0 / 61.0).abs() < 1e-12);
}

#[tokio::test]
async fn an_exact_lexical_match_stays_first_when_the_semantic_scores_are_close() {
    let query = "Where is the office in Paris?";
    let near = "Headquarters: French capital.";
    let (graph, nodes) = graph_with(&[OFFICE, near]);
    // The node with no word of the query is a little nearer to the query: 0.82 and 0.80.
    let embedder = MockEmbedder::default()
        .vector(query, &[1.0, 0.0])
        .vector(OFFICE, &[0.8, 0.6])
        .vector(near, &[0.82, 0.5724]);

    let found = HybridRetriever::new(embedder)
        .top_k(&graph, query, 5)
        .await
        .unwrap();

    // Each one is first in a list. The office is in the two lists, so it comes first.
    assert_eq!(ids(&found), nodes);
    assert!((found[0].score - 1.0 / 61.0).abs() < 1e-12);
    assert!((found[1].score - 1.0 / 61.0).abs() < 1e-12);
}

#[tokio::test]
async fn a_paraphrase_is_not_behind_the_nodes_that_share_common_words() {
    let query = "The user has a new home base: Portland.";
    let old = "Seattle is where I live.";
    let texts: Vec<String> = (0..20)
        .map(|n| format!("The user has a cat {n}."))
        .collect();
    let mut all: Vec<&str> = texts.iter().map(String::as_str).collect();
    all.push(old);
    let (graph, nodes) = graph_with(&all);
    let mut embedder = MockEmbedder::default()
        .vector(query, &[1.0, 0.0])
        .vector(old, &[0.9, 0.436]);
    for text in &texts {
        embedder = embedder.vector(text, &[0.5, 0.866]);
    }

    let found = HybridRetriever::new(embedder)
        .top_k(&graph, query, 2)
        .await
        .unwrap();

    assert!(ids(&found).contains(&nodes[20]));
}

#[tokio::test]
async fn a_node_below_the_cosine_limit_is_not_returned() {
    let query = "Where do we work?";
    let (graph, nodes) = graph_with(&[OFFICE, CAT, "A text with no vector."]);
    let embedder = MockEmbedder::default()
        .vector(query, &[1.0, 0.0])
        .vector(OFFICE, &[0.3, 0.954])
        .vector(CAT, &[0.2, 0.98]);
    let mut retriever = HybridRetriever::new(embedder);

    // 0.30 is at or above the limit of 0.25. 0.20 and the vector of zeros are below it.
    let found = retriever.top_k(&graph, query, 5).await.unwrap();
    assert_eq!(ids(&found), vec![nodes[0]]);

    retriever.min_cosine = 0.5;
    assert!(retriever.top_k(&graph, query, 5).await.unwrap().is_empty());
    // The limit is for the vector list only: a node with a word of the query stays.
    let lexical = retriever.top_k(&graph, "cat", 5).await.unwrap();
    assert_eq!(ids(&lexical), vec![nodes[1]]);
}

#[tokio::test]
async fn the_new_nodes_go_to_the_embedder_in_one_call_in_id_order() {
    let (mut graph, mut nodes) = graph_with(&["one", "two", "three"]);
    let retriever = HybridRetriever::new(Recorder::default());
    let calls =
        |retriever: &HybridRetriever<Recorder>| retriever.embedder().0.lock().unwrap().clone();

    retriever.top_k(&graph, "query", 5).await.unwrap();
    nodes.sort_unstable();
    let mut expected: Vec<String> = nodes
        .iter()
        .map(|id| graph.get(*id).unwrap().text.clone())
        .collect();
    expected.push("query".into());
    assert_eq!(calls(&retriever), vec![expected]);

    // The vectors of the nodes are kept: a second call sends the query only.
    retriever.top_k(&graph, "other", 5).await.unwrap();
    assert_eq!(calls(&retriever)[1], ["other"]);
    graph.insert_fact("four", "test", 0, 1.0).unwrap();
    retriever.top_k(&graph, "other", 5).await.unwrap();
    assert_eq!(calls(&retriever)[2], ["four", "other"]);

    // A result that is always empty makes no call.
    assert!(
        retriever
            .top_k(&graph, "query", 0)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(retriever.top_k(&graph, "  ", 5).await.unwrap().is_empty());
    let empty = EvidenceGraph::new();
    assert!(
        retriever
            .top_k(&empty, "query", 5)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(calls(&retriever).len(), 3);
}

#[tokio::test]
async fn a_cached_embedder_is_asked_one_time_for_each_text() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path().join("elench.redb")).unwrap());
    let (graph, _) = graph_with(&[OFFICE, CAT]);

    let first = HybridRetriever::new(Cached::new(embedder(), Arc::clone(&store)));
    let found = first.top_k(&graph, HQ, 5).await.unwrap();
    assert_eq!(first.embedder().inner().calls(), 3);
    assert_eq!(first.top_k(&graph, HQ, 5).await.unwrap(), found);
    assert_eq!(first.embedder().inner().calls(), 3);

    // A new retriever has no vector in memory. The inserts have a different order.
    let (reversed, _) = graph_with(&[CAT, OFFICE]);
    let second = HybridRetriever::new(Cached::new(embedder(), store));
    assert_eq!(second.top_k(&reversed, HQ, 5).await.unwrap(), found);
    assert_eq!(second.embedder().inner().calls(), 0);
}

#[tokio::test]
async fn equal_scores_are_in_id_order_and_k_limits_the_result() {
    let (graph, mut nodes) = graph_with(&["one", "two", "three"]);
    nodes.sort_unstable();
    let retriever = HybridRetriever::new(Recorder::default());

    // Each node has the cosine 1, so the id gives the rank.
    let found = retriever.top_k(&graph, "query", 5).await.unwrap();
    assert_eq!(ids(&found), nodes);
    assert!(found[0].score > found[1].score && found[1].score > found[2].score);
    let two = retriever.top_k(&graph, "query", 2).await.unwrap();
    assert_eq!(ids(&two), nodes[..2]);

    // A lower constant makes the difference between two ranks larger.
    let mut steep = HybridRetriever::new(Recorder::default());
    steep.rrf_k = 0.0;
    let found = steep.top_k(&graph, "query", 5).await.unwrap();
    assert!((found[0].score - 1.0).abs() < 1e-12 && (found[1].score - 0.5).abs() < 1e-12);
}

#[tokio::test]
async fn superseded_nodes_and_rules_are_not_found() {
    let (mut graph, nodes) = graph_with(&["office in Paris", "office in Berlin"]);
    graph
        .add_edge(nodes[1], nodes[0], EdgeKind::Supersedes)
        .unwrap();
    graph.insert_rule("office rule", 3).unwrap();
    let retriever = HybridRetriever::new(Recorder::default());

    let found = retriever.top_k(&graph, "office", 5).await.unwrap();

    assert_eq!(ids(&found), vec![nodes[1]]);
    assert_eq!(
        retriever.embedder().0.lock().unwrap()[0],
        ["office in Berlin", "office"]
    );
}

#[tokio::test]
async fn an_error_of_the_embedder_and_vectors_of_different_lengths_are_errors() {
    let (graph, _) = graph_with(&[OFFICE]);
    let failing = HybridRetriever::new(embedder());
    failing.embedder().fail_after(0);
    assert!(matches!(
        failing.top_k(&graph, HQ, 5).await,
        Err(OracleError::Http(_))
    ));

    assert!(matches!(
        cosine(&[1.0], &[1.0, 0.0]),
        Err(OracleError::InvalidAnswer(_))
    ));
    assert!(cosine(&[0.0, 0.0], &[1.0, 0.0]).unwrap().abs() < 1e-12);
    assert!(cosine(&[], &[]).unwrap().abs() < 1e-12);
    assert!((cosine(&[2.0, 0.0], &[0.5, 0.0]).unwrap() - 1.0).abs() < 1e-12);
    assert!((cosine(&[1.0, 0.0], &[-1.0, 0.0]).unwrap() + 1.0).abs() < 1e-12);
}
