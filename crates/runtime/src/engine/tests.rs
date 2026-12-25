use std::sync::Arc;

use elench_store::Store;
use tempfile::TempDir;

use super::*;
use crate::mock::{MockSystem1, MockSystem2};
use crate::retrieval::Bm25Retriever;

mod context;
mod evolve;
mod hybrid;
mod ingest;
mod measure;
mod prune;
mod recompute;
mod recompute_only;
mod selection;

const PARIS: &str = "The office is in Paris.";
const BERLIN: &str = "The office moved to Berlin.";

type TestEngine = Engine<MockSystem1, MockSystem2, Bm25Retriever>;

fn engine(system1: MockSystem1, system2: MockSystem2) -> (TempDir, TestEngine) {
    engine_with(system1, system2, EngineConfig::default())
}

fn engine_with(
    system1: MockSystem1,
    system2: MockSystem2,
    config: EngineConfig,
) -> (TempDir, TestEngine) {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path().join("elench.redb")).unwrap());
    let engine = Engine::open(store, system1, system2, Bm25Retriever::default(), config).unwrap();
    (dir, engine)
}

fn head(engine: &TestEngine) -> Option<u64> {
    engine.store().head_generation().unwrap()
}

fn sorted(mut ids: Vec<NodeId>) -> Vec<NodeId> {
    ids.sort_unstable();
    ids
}

/// The graph in memory must be equal to the head generation of the store.
fn assert_graph_is_the_head(engine: &TestEngine) {
    let stored = engine.store().generation(head(engine).unwrap()).unwrap();
    assert_eq!(stored.graph.snapshot(), engine.graph().snapshot());
}

#[test]
fn the_token_estimate_counts_characters() {
    assert_eq!(estimate_tokens(""), 0);
    assert_eq!(estimate_tokens("abcde"), 2);
    // Seven characters of two bytes each.
    assert_eq!(estimate_tokens("ééééééé"), 2);
}
