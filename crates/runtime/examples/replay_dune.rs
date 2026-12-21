//! E07. The synthetic writer knows the labeled text only for invalidated outputs.
use elench_core::{EdgeKind, EvidenceGraph};
use elench_runtime::{
    RecomputeReceipt,
    mock::{MockSystem1, MockSystem2},
};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::BufRead,
};

#[derive(Deserialize)]
struct Derived {
    text: String,
    depends_on: Vec<String>,
}
#[derive(Deserialize)]
struct Update {
    text: String,
    derived: Vec<String>,
}
#[derive(Deserialize)]
struct Case {
    id: String,
    kind: String,
    facts: Vec<String>,
    derived: Vec<Derived>,
    updates: Vec<Update>,
    changes: String,
}
type Edges = Vec<Vec<String>>;

async fn run(case: &Case, arm: &str, edges: &Edges) {
    let mut graph = EvidenceGraph::new();
    let mut ids = BTreeMap::new();
    for (i, text) in case.facts.iter().enumerate() {
        ids.insert(
            format!("f{i}"),
            graph.insert_fact(text, "fixture", 1, 1.).unwrap(),
        );
    }
    let mut hits = 0;
    let mut gold = 0;
    let mut declared = 0;
    let mut outputs = vec![];
    for (i, (value, chosen)) in case.derived.iter().zip(edges).enumerate() {
        let names: BTreeSet<_> = chosen.iter().collect();
        hits += value
            .depends_on
            .iter()
            .filter(|k| names.contains(k))
            .count();
        declared += names.len();
        gold += value.depends_on.len();
        let deps: Vec<_> = names.iter().map(|k| ids[*k]).collect();
        let id = graph.insert_derived(&value.text, 1, &deps).unwrap();
        outputs.push(id);
        ids.insert(format!("d{i}"), id);
    }
    assert_eq!(outputs.len(), case.derived.len());
    let mut changed = ids[&case.changes];
    let dir = tempfile::tempdir().unwrap();
    for (index, update) in case.updates.iter().enumerate() {
        let now = i64::try_from(index).unwrap() + 2;
        let new = graph.insert_fact(&update.text, "update", now, 1.).unwrap();
        graph.add_edge(new, changed, EdgeKind::Supersedes).unwrap();
        changed = new;
        let path = dir.path().join(index.to_string());
        let dirty = graph.recompute_order().len();
        let id = {
            let mut model = MockSystem2::default();
            for (node, correct) in outputs.iter().zip(&update.derived) {
                let old = graph.latest(*node).unwrap()[0];
                model = model.rewrite(&graph.get(old).unwrap().text, correct);
            }
            let trace =
                RecomputeReceipt::capture(&graph, &MockSystem1::default(), &model, 0.85, now)
                    .await
                    .unwrap();
            trace.save(&path).unwrap()
        };
        drop(graph);
        let trace = RecomputeReceipt::open(&path, &id).unwrap();
        graph = trace.replay().await.unwrap();
        // Historical versions can stay dirty. Count only the visible heads.
        let known_stale = graph
            .dirty()
            .into_iter()
            .filter(|id| !graph.is_superseded(*id).unwrap())
            .count();
        assert_eq!(known_stale, 0);
        let mut correct = vec![];
        for (node, label) in outputs.iter().zip(&update.derived) {
            let current = graph.latest(*node).unwrap();
            assert_eq!(current.len(), 1);
            assert!(
                graph
                    .manifest(current[0])
                    .unwrap()
                    .iter()
                    .all(|id| !graph.is_superseded(*id).unwrap())
            );
            correct.push(graph.get(current[0]).unwrap().text == *label);
        }
        println!(
            "{}",
            json!({"id":case.id,"kind":case.kind,"arm":arm,"step":index,
        "last":index+1==case.updates.len(),"hits":hits,"gold":gold,"declared":declared,
        "dirty":dirty,"known_stale":known_stale,"external_stale":correct.iter().filter(|v|!**v).count(),
        "correct":correct.last(),"receipt":id,"calls":trace.observations().events().len()})
        );
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<_> = std::env::args().collect();
    let agent: BTreeMap<String, Edges> =
        serde_json::from_reader(std::fs::File::open(&args[1]).unwrap()).unwrap();
    for line in std::io::stdin().lock().lines() {
        let case: Case = serde_json::from_str(&line.unwrap()).unwrap();
        let full: Edges = case.derived.iter().map(|d| d.depends_on.clone()).collect();
        let mut missing = full.clone();
        if case.kind.contains("update") {
            for deps in &mut missing {
                deps.retain(|name| *name != case.changes);
            }
        }
        run(&case, "full", &full).await;
        run(&case, "agent", &agent[&case.id]).await;
        run(&case, "missing", &missing).await;
    }
}
