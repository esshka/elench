//! Times for a history of 900 facts, the size of one question of the large file of
//! `LongMemEval`. Run it with:
//! `cargo test --release -p elench-runtime -- --ignored --nocapture measure`

use std::time::Instant;

use super::*;
use crate::oracle::{EdgeClassification, OracleError};

/// Each candidate supports the new fact, so the graph gets many edges.
struct AlwaysSupports(&'static str);

impl System1Oracle for AlwaysSupports {
    fn version(&self) -> &str {
        self.0
    }

    async fn classify_edges(
        &self,
        _new_fact: &str,
        candidates: &[String],
    ) -> Result<Vec<EdgeClassification>, OracleError> {
        Ok(vec![
            EdgeClassification::certain(EdgeClass::Supports);
            candidates.len()
        ])
    }

    async fn semantic_equivalent(&self, _old: &str, _new: &str) -> Result<f64, OracleError> {
        Ok(1.0)
    }

    async fn route_rules(&self, _state: &str, rules: &[String]) -> Result<Vec<f64>, OracleError> {
        Ok(vec![1.0; rules.len()])
    }

    async fn score_steps(&self, _goal: &str, steps: &[String]) -> Result<Vec<f64>, OracleError> {
        Ok(vec![0.5; steps.len()])
    }
}

fn history() -> Vec<Vec<NewFact>> {
    const TOPICS: [&str; 13] = [
        "bike", "garden", "recipe", "meeting", "flight", "book", "class", "budget", "project",
        "doctor", "concert", "language", "camera",
    ];
    (0..50)
        .map(|session| {
            (0..18)
                .map(|number| {
                    let at = session * 18 + number;
                    NewFact {
                        text: format!(
                            "In session {session}, the user talked about the {} and the {} for item {at}.",
                            TOPICS[at % 13],
                            TOPICS[(at / 13) % 13]
                        ),
                        source: format!("session-{session}"),
                        timestamp: i64::try_from(session).unwrap(),
                        trust: 1.0,
                        relate: true,
                    }
                })
                .collect()
        })
        .collect()
}

#[tokio::test]
#[ignore = "a measurement, not a check"]
async fn measure_a_history_of_910_facts() {
    for ingest_top_k in [0, 8] {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(dir.path().join("elench.redb")).unwrap());
        let config = EngineConfig {
            ingest_top_k,
            context_top_k: 10,
            ..EngineConfig::default()
        };
        let mut engine = Engine::open(
            store,
            AlwaysSupports("always-supports"),
            MockSystem2::default(),
            Bm25Retriever::default(),
            config,
        )
        .unwrap();

        let started = Instant::now();
        for (now, session) in history().iter().enumerate() {
            engine
                .ingest_batch(session, i64::try_from(now).unwrap())
                .await
                .unwrap();
        }
        let ingest = started.elapsed();

        let started = Instant::now();
        let edges = engine.graph().edges().len();
        let all_edges = started.elapsed();
        let started = Instant::now();
        let snapshot = engine.graph().snapshot();
        let snapshot_time = started.elapsed();
        let started = Instant::now();
        let lock = engine
            .build_context_lock("state", "the bike and the garden", None, 100)
            .await
            .unwrap();
        let lock_time = started.elapsed();
        let started = Instant::now();
        engine
            .build_context_lock("state", "the bike and the garden", None, 100)
            .await
            .unwrap();
        let second_lock = started.elapsed();

        println!(
            "ingest_top_k {ingest_top_k}: {} facts, {edges} edges | ingest {ingest:.2?} | \
             edges() {all_edges:.2?} | snapshot() {snapshot_time:.2?} | lock {lock_time:.2?}, again {second_lock:.2?} \
             ({} nodes)",
            snapshot.nodes.len(),
            lock.active_nodes.len()
        );
    }
}
