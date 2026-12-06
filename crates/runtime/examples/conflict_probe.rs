//! Lists the `Contradicts` and `Supersedes` edges of engine stores, with the stored Jev
//! answer of each edge, and solves the context of a query with the retriever and the
//! solver of the engine. It makes no paid request and changes no store.
//!
//! ```bash
//! cargo run --release -p elench-runtime --example conflict_probe -- inputs.json
//! ```
//!
//! `inputs.json` is a list of `{"store": "<engine>.redb", "cache": "<api cache>.redb",
//! "query": "...", "top_k": 10}`. The output has one JSON line for each input.

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use elench_core::{EdgeKind, EvidenceGraph, NodeId, NodeKind};
use elench_runtime::mock::{MockSystem1, MockSystem2};
use elench_runtime::{
    Bm25Retriever, Cached, Engine, EngineConfig, JevConfig, System1Oracle, TypeSafeJevClient,
};
use elench_store::Store;
use serde_json::{Value, json};

type Jev = Cached<TypeSafeJevClient>;

fn node(graph: &EvidenceGraph, id: NodeId) -> Value {
    let node = graph.get(id).expect("a node of the graph");
    let (kind, time) = match node.kind {
        NodeKind::SourceFact { timestamp, .. } => ("fact", Some(timestamp)),
        NodeKind::DerivedMemory { timestamp, .. } => ("derived", Some(timestamp)),
        NodeKind::Rule { .. } => ("rule", None),
    };
    json!({ "id": id.to_string(), "kind": kind, "time": time, "text": node.text })
}

/// The stored answer for the edge. The new statement of the request is the start of the
/// edge, but for a fact that came late it is the end.
async fn stored_answer(jev: &Jev, graph: &EvidenceGraph, from: NodeId, to: NodeId) -> Value {
    let text = |id| graph.get(id).expect("a node of the graph").text.clone();
    for (new, old) in [(from, to), (to, from)] {
        if let Ok(answers) = jev.classify_edges(&text(new), &[text(old)]).await {
            return json!({ "new": new.to_string(), "probabilities": answers[0] });
        }
    }
    Value::Null
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .ok_or("give the path of the inputs file")?;
    let inputs: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path)?)?;

    let mut caches: BTreeMap<String, Jev> = BTreeMap::new();
    for input in inputs {
        let field = |name: &str| input[name].as_str().unwrap_or_default().to_string();
        let (store, cache, query) = (field("store"), field("cache"), field("query"));
        let top_k = usize::try_from(input["top_k"].as_u64().unwrap_or(10))?;
        if !caches.contains_key(&cache) {
            // A cache miss goes to this address, where no server is: an error, not a
            // paid request.
            let mut config = JevConfig::new("no key");
            config.base_url = "http://127.0.0.1:9".into();
            config.max_retries = 0;
            config.requests_per_second = NonZeroU32::MAX;
            config.timeout = Duration::from_secs(2);
            let client = TypeSafeJevClient::new(config)?;
            caches.insert(
                cache.clone(),
                Cached::new(client, Arc::new(Store::open(&cache)?)),
            );
        }

        let config = EngineConfig {
            context_top_k: top_k,
            ..EngineConfig::default()
        };
        let engine = Engine::open(
            Arc::new(Store::open(&store)?),
            MockSystem1::default(),
            MockSystem2::default(),
            Bm25Retriever::default(),
            config,
        )?;
        let graph = engine.graph();

        let mut edges = Vec::new();
        for (from, to, kind) in graph.edges() {
            if !matches!(kind, EdgeKind::Contradicts | EdgeKind::Supersedes) {
                continue;
            }
            edges.push(json!({
                "kind": if kind == EdgeKind::Contradicts { "contradicts" } else { "supersedes" },
                "from": node(graph, from),
                "to": node(graph, to),
                "answer": stored_answer(&caches[&cache], graph, from, to).await,
            }));
        }

        // The relevance of a candidate: its weight before trust and recency.
        let found = Bm25Retriever::default().rank(graph, &query, top_k);
        let best = found.first().map_or(1.0, |best| best.score);
        let relevance: BTreeMap<String, f64> = found
            .iter()
            .map(|scored| (scored.id.to_string(), scored.score / best))
            .collect();
        let lock = engine.build_context_lock(&query, &query, None, 0).await?;
        let dropped: Vec<Value> = lock
            .dropped_conflicts
            .iter()
            .map(|(kept, dropped)| json!({ "kept": kept.to_string(), "dropped": dropped.to_string() }))
            .collect();
        let active: Vec<String> = lock.active_nodes.iter().map(ToString::to_string).collect();

        println!(
            "{}",
            json!({
                "store": store,
                "query": query,
                "edges": edges,
                "relevance": relevance,
                "active": active,
                "dropped": dropped,
            })
        );
    }
    Ok(())
}
