use std::collections::BTreeSet;

use elench_core::ContextLock;

use super::*;
use crate::cache::Cached;
use crate::mock::MockEmbedder;
use crate::retrieval::{EmbeddingOracle, HybridRetriever};

// No word of this text is a word of `PARIS` or of `SEATS`.
const HQ: &str = "Our headquarters moved to Berlin.";
const SEATS: &str = "Reserve seats for a trip.";
const NEW_OFFICE: &str = "The office is in Berlin.";
const QUESTION: &str = "Where is the office in Paris?";

type HybridEngine<E> = Engine<MockSystem1, MockSystem2, HybridRetriever<E>>;

fn hybrid_engine<E: EmbeddingOracle>(
    system1: MockSystem1,
    embedder: impl FnOnce(&Arc<Store>) -> E,
) -> (TempDir, HybridEngine<E>) {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path().join("elench.redb")).unwrap());
    let retriever = HybridRetriever::new(embedder(&store));
    let config = EngineConfig::default();
    let engine = Engine::open(store, system1, MockSystem2::default(), retriever, config).unwrap();
    (dir, engine)
}

/// The office in Paris and the headquarters in Berlin have near vectors.
fn near() -> MockEmbedder {
    MockEmbedder::default()
        .vector(PARIS, &[1.0, 0.0])
        .vector(HQ, &[0.9, 0.1])
}

fn update() -> MockSystem1 {
    MockSystem1::default().edge(HQ, PARIS, EdgeClass::Supersedes)
}

#[tokio::test]
async fn a_paraphrase_supersedes_the_old_fact_and_makes_its_plan_dirty() {
    // With BM25 alone, the new fact has no candidate, so the oracle is not asked.
    let (_dir, mut lexical) = engine(update(), MockSystem2::default());
    lexical.ingest_fact(PARIS, "user", 1, 1.0, 1).await.unwrap();
    let missed = lexical.ingest_fact(HQ, "user", 3, 1.0, 3).await.unwrap();
    assert!(missed.edges.is_empty());
    assert_eq!(lexical.system1.calls("classify_edge"), 0);

    let (_dir, mut engine) = hybrid_engine(update(), |_| near());
    let paris = engine
        .ingest_fact(PARIS, "user", 1, 1.0, 1)
        .await
        .unwrap()
        .id;
    let (plan, _) = engine.add_derived(SEATS, &[paris], 2, 2).unwrap();

    let report = engine.ingest_fact(HQ, "user", 3, 1.0, 3).await.unwrap();

    assert_eq!(report.edges, vec![(report.id, paris, EdgeKind::Supersedes)]);
    assert_eq!(report.dirtied, vec![plan]);
    assert_eq!(engine.graph().dirty(), vec![plan]);
    assert_eq!(engine.graph().is_superseded(paris), Ok(true));
    // The plan has no vector in the table, so only the old fact was a candidate.
    assert_eq!(engine.system1.calls("classify_edge"), 1);
    let stored = engine.store().generation(report.generation).unwrap();
    assert_eq!(stored.graph.snapshot(), engine.graph().snapshot());
}

#[tokio::test]
async fn a_batch_finds_the_paraphrase_of_an_earlier_fact_of_the_batch() {
    let (_dir, mut engine) = hybrid_engine(update(), |_| near());
    let fact = |text: &str, timestamp, relate| NewFact {
        text: text.into(),
        source: "user".into(),
        timestamp,
        trust: 1.0,
        relate,
    };

    let facts = [
        fact(PARIS, 1, true),
        fact(SEATS, 2, false),
        fact(HQ, 3, true),
    ];
    let report = engine.ingest_batch(&facts, 4).await.unwrap();

    let [paris, _, hq] = &report.facts[..] else {
        panic!("three facts");
    };
    assert_eq!(hq.edges, vec![(hq.id, paris.id, EdgeKind::Supersedes)]);
    assert_eq!(report.generation, Some(1));
    // The first fact has no older node, and a fact with `relate = false` asks for no
    // vector. The third fact asks for the two older nodes and for its own text.
    assert_eq!(engine.retriever.embedder().calls(), 3);
}

#[tokio::test]
async fn an_error_of_the_embedder_changes_nothing() {
    let (_dir, mut engine) = hybrid_engine(update(), |_| near());
    engine.ingest_fact(PARIS, "user", 1, 1.0, 1).await.unwrap();
    engine.retriever.embedder().fail_after(0);

    let result = engine.ingest_fact(HQ, "user", 3, 1.0, 3).await;

    assert!(matches!(result, Err(EngineError::Oracle(_))));
    assert_eq!(engine.graph().len(), 1);
    assert_eq!(engine.store().head_generation().unwrap(), Some(1));
}

#[tokio::test]
async fn the_vectors_are_in_the_cache_and_stay_after_a_rollback() {
    let (_dir, mut engine) =
        hybrid_engine(update(), |store| Cached::new(near(), Arc::clone(store)));
    engine.ingest_fact(PARIS, "user", 1, 1.0, 1).await.unwrap();
    engine.ingest_fact(HQ, "user", 3, 1.0, 3).await.unwrap();
    let calls =
        |engine: &HybridEngine<Cached<MockEmbedder>>| engine.retriever.embedder().inner().calls();
    assert_eq!(calls(&engine), 2);
    let before = engine.store().generation(2).unwrap().graph.snapshot();

    engine.rollback(1).unwrap();
    let again = engine.ingest_fact(HQ, "user", 3, 1.0, 4).await.unwrap();

    // The second ingest reads the vector of its text from the cache.
    assert_eq!(calls(&engine), 2);
    assert_eq!(again.edges.len(), 1);
    assert_eq!(again.generation, 3);
    assert_eq!(
        engine.store().generation(2).unwrap().graph.snapshot(),
        before
    );
}

#[tokio::test]
async fn a_context_has_the_fact_with_the_meaning_of_the_query() {
    let query = "Where do we work?";
    let embedder = near().vector(query, &[1.0, 0.0]);
    let (_dir, mut engine) = hybrid_engine(MockSystem1::default(), |_| embedder);
    let paris = engine
        .ingest_fact(PARIS, "user", 1, 1.0, 1)
        .await
        .unwrap()
        .id;
    engine
        .ingest_fact("A cat sleeps on a sofa.", "user", 2, 1.0, 2)
        .await
        .unwrap();

    let lock = engine
        .build_context_lock(query, query, None, 10)
        .await
        .unwrap();

    assert_eq!(lock.active_nodes, BTreeSet::from([paris]));
}

/// Paris, then Berlin, which contradicts Paris. Paris is first in the two lists for the
/// question. `new_vector` is the vector of the Berlin fact.
async fn conflict(new_vector: Option<&[f32]>, rrf_k: f64) -> (NodeId, NodeId, ContextLock) {
    let system1 = MockSystem1::default().edge(NEW_OFFICE, PARIS, EdgeClass::Contradicts);
    let mut embedder = MockEmbedder::default()
        .vector(QUESTION, &[1.0, 0.0])
        .vector(PARIS, &[1.0, 0.0]);
    if let Some(vector) = new_vector {
        embedder = embedder.vector(NEW_OFFICE, vector);
    }
    let (_dir, mut engine) = hybrid_engine(system1, |_| embedder);
    engine.retriever.rrf_k = rrf_k;
    let old = engine
        .ingest_fact(PARIS, "user", 1, 1.0, 1)
        .await
        .unwrap()
        .id;
    let new = engine
        .ingest_fact(NEW_OFFICE, "user", 2, 1.0, 2)
        .await
        .unwrap();
    assert_eq!(new.edges, vec![(new.id, old, EdgeKind::Contradicts)]);
    let lock = engine
        .build_context_lock(QUESTION, QUESTION, None, 10)
        .await
        .unwrap();
    (old, new.id, lock)
}

// The score of the hybrid retriever is `1 / (60 + rank)`, so the scores of two nodes with
// near ranks are near too. The weight is the score divided by the best score.
#[tokio::test]
async fn the_newer_fact_wins_a_conflict_when_the_ranks_are_near() {
    // Rank 2 in the two lists: the weight is 61 / 62 = 0.98, inside the margin of 0.1.
    let (old, new, lock) = conflict(Some(&[0.9, 0.436]), 60.0).await;

    assert_eq!(lock.active_nodes, BTreeSet::from([new]));
    assert_eq!(lock.dropped_conflicts, BTreeSet::from([(new, old)]));
}

#[tokio::test]
async fn the_more_relevant_fact_wins_a_conflict_when_the_weights_are_far() {
    // Rank 2 with a constant of 0: the weight is 0.5, outside the margin.
    let (old, new, lock) = conflict(None, 0.0).await;

    assert_eq!(lock.active_nodes, BTreeSet::from([old]));
    assert_eq!(lock.dropped_conflicts, BTreeSet::from([(old, new)]));
}
