//! Apply the local parser's predictions to Elench. Each input line is a new history.
//! Only the scorer has expected edges, current facts and dirty notes.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufRead};

use elench_core::{EdgeKind, EvidenceGraph, NodeId, NodeKind};
use elench_solver::solve;
use elench_store::Store;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct Revision {
    time: i64,
    // The key identifies the first occurrence of a line in one source.
    facts: Vec<(String, String, String)>,
    notes: Vec<(String, String, Vec<String>)>,
    links: Vec<(String, String, EdgeKind)>,
    removed: Vec<String>,
}

#[derive(Default)]
struct History {
    graph: EvidenceGraph,
    ids: BTreeMap<String, NodeId>,
    markers: BTreeSet<NodeId>,
}

impl History {
    fn apply(&mut self, revision: Revision) {
        let time = revision.time;
        for (key, source, text) in revision.facts {
            let id = self.graph.insert_fact(text, source, time, 1.0).unwrap();
            assert!(self.ids.insert(key, id).is_none());
        }
        for (key, text, inputs) in revision.notes {
            let deps: Vec<_> = inputs.iter().map(|k| self.ids[k]).collect();
            let id = self.graph.insert_derived(text, time, &deps).unwrap();
            assert!(self.ids.insert(key, id).is_none());
        }
        for (from, to, kind) in revision.links {
            self.graph
                .add_edge(self.ids[&from], self.ids[&to], kind)
                .unwrap();
        }
        // The graph has no delete operation. A marker invalidates dependents
        // through the normal path. It is never a candidate for a context.
        for key in revision.removed {
            let source = format!("retraction/{key}");
            let marker = self.graph.insert_fact("", source, time, 0.0).unwrap();
            self.graph
                .add_edge(marker, self.ids[&key], EdgeKind::Supersedes)
                .unwrap();
            self.markers.insert(marker);
        }
    }

    fn report(&self, active: &BTreeSet<NodeId>) -> Value {
        let names: BTreeMap<_, _> = self.ids.iter().map(|(key, &id)| (id, key)).collect();
        let mut edges = BTreeSet::new();
        for (from, to, kind) in self.graph.edges() {
            if self.markers.contains(&from) {
                edges.insert(("Retract".to_owned(), "", names[&to].as_str()));
            } else {
                edges.insert((
                    format!("{kind:?}"),
                    names[&from].as_str(),
                    names[&to].as_str(),
                ));
            }
        }
        let facts: BTreeSet<_> = self
            .graph
            .nodes()
            .filter(|(id, node)| {
                matches!(node.kind, NodeKind::SourceFact { .. })
                    && !self.markers.contains(id)
                    && !self.graph.is_superseded(*id).unwrap()
            })
            .map(|(id, _)| names[&id])
            .collect();
        let dirty: BTreeSet<_> = self.graph.dirty().iter().map(|id| names[id]).collect();
        let kept: BTreeSet<_> = active.iter().map(|id| names[id]).collect();
        json!({"edges":edges, "facts":facts, "dirty":dirty, "kept":kept})
    }
}

fn replay(revisions: Vec<Revision>) -> Vec<Value> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("local.redb");
    let mut history = History::default();
    let mut reports = vec![];
    for revision in revisions {
        let time = revision.time;
        history.apply(revision);
        let weights = history.ids.values().map(|&id| (id, 1.0)).collect();
        let generation = u64::try_from(reports.len()).unwrap() + 1;
        let lock = solve(&history.graph, generation, &weights, None).unwrap();
        let store = Store::open(&path).unwrap();
        let id = store
            .commit_generation(&history.graph, Some(&lock), time)
            .unwrap();
        assert_eq!(id, generation);
        drop(store);

        let store = Store::open(&path).unwrap();
        assert_eq!(store.head_generation().unwrap(), Some(id));
        let saved = store.generation(id).unwrap();
        assert_eq!(saved.graph.snapshot(), history.graph.snapshot());
        assert_eq!(saved.lock.as_ref(), Some(&lock));
        history.graph = saved.graph;
        reports.push(history.report(&lock.active_nodes));
    }
    reports
}

fn main() {
    for line in io::stdin().lock().lines() {
        let revisions = serde_json::from_str(&line.unwrap()).unwrap();
        println!("{}", json!(replay(revisions)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removal_invalidates_the_chain_after_reopen() {
        let history = json!([
            {"time":1, "facts":[["a","one","A"],["b","one","B"]],
             "notes":[["c","C",["a"]],["d","D",["c"]]], "links":[], "removed":[]},
            {"time":2, "facts":[], "notes":[], "links":[], "removed":["a"]}
        ]);
        let rows = replay(serde_json::from_value(history).unwrap());
        assert_eq!(rows[0]["kept"], json!(["a", "b", "c", "d"]));
        assert_eq!(rows[1]["dirty"], json!(["c", "d"]));
        assert_eq!(rows[1]["kept"], json!(["b"]));
        assert_eq!(rows[1]["facts"], json!(["b"]));
    }
}
