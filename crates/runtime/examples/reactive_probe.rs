//! Offline retrieval experiment. See benchmarks/reactive.py for the input and score.
//! Each line is a new graph. Only current facts and dependency links go into a query.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufRead};
use std::time::Instant;

use elench_core::{EdgeKind, EvidenceGraph, NodeId};
use elench_runtime::Bm25Retriever;
use elench_solver::{TokenBudget, solve};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct Case {
    // Inputs precede their users. The index of a node is stable across fact versions.
    nodes: Vec<(String, Vec<usize>)>,
    outputs: Vec<usize>,
    edits: Vec<(usize, String)>,
    queries: Vec<String>,
    repeats: usize,
    scale: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Method {
    Mean,
    Postings,
    Max,
    Bm25,
    Frozen,
    Mix,
    Linear,
    IndexedLinear,
}

impl Method {
    fn linear(self) -> bool {
        matches!(self, Self::Linear | Self::IndexedLinear)
    }

    fn reactive(self) -> bool {
        self.linear() || self == Self::Mix
    }
}

const METHODS: [(Method, &str); 8] = [
    (Method::Mean, "walk"),
    (Method::Linear, "linear"),
    (Method::Postings, "postings"),
    (Method::IndexedLinear, "indexed-linear"),
    (Method::Max, "max"),
    (Method::Bm25, "bm25"),
    (Method::Frozen, "frozen"),
    (Method::Mix, "mix"),
];

// Sorted sparse vectors. The two inputs of the generator are ASCII text and codes.
type Vector = Vec<([u8; 3], f64)>;

fn unit(mut v: Vector) -> Vector {
    let norm = v.iter().map(|(_, x)| x * x).sum::<f64>().sqrt();
    if norm > 0.0 {
        for (_, value) in &mut v {
            *value /= norm;
        }
    }
    v
}

fn encode(text: &str) -> Vector {
    assert!(text.is_ascii());
    let mut counts = BTreeMap::new();
    for triple in text.to_ascii_lowercase().as_bytes().windows(3) {
        let key: [u8; 3] = triple.try_into().unwrap();
        *counts.entry(key).or_default() += 1.0;
    }
    unit(counts.into_iter().collect())
}

fn dot(a: &Vector, b: &Vector) -> f64 {
    let mut right = b.iter().peekable();
    let mut score = 0.0;
    for (key, x) in a {
        while right.peek().is_some_and(|(other, _)| other < key) {
            right.next();
        }
        if let Some((_, y)) = right.next_if(|(other, _)| other == key) {
            score += x * y;
        }
    }
    score
}

fn compose(label: &Vector, inputs: &[usize], vectors: &[Vector], method: Method) -> Vector {
    let mut sum = BTreeMap::new();
    if !method.linear() {
        for &(key, x) in label {
            sum.insert(key, 2.0 * x);
        }
    }
    for &dep in inputs {
        for &(key, x) in &vectors[dep] {
            *sum.entry(key).or_default() += x;
        }
    }
    let mut result: Vector = sum.into_iter().collect();
    if method.linear() {
        // The dot product of a mean is the mean of the dot products.
        let n = f64::from(u32::try_from(inputs.len()).unwrap());
        for (_, x) in &mut result {
            *x /= n;
        }
        result
    } else {
        unit(result)
    }
}

type Postings = BTreeMap<[u8; 3], BTreeMap<usize, f64>>;

fn add_terms(postings: &mut Postings, slot: usize, v: &Vector) {
    for &(term, weight) in v {
        postings.entry(term).or_default().insert(slot, weight);
    }
}

fn remove_terms(postings: &mut Postings, slot: usize, v: &Vector) {
    for (term, _) in v {
        let list = postings.get_mut(term).unwrap();
        list.remove(&slot);
        if list.is_empty() {
            postings.remove(term);
        }
    }
}

struct Index<'a> {
    case: &'a Case,
    method: Method,
    graph: EvidenceGraph,
    ids: Vec<NodeId>,
    slots: BTreeMap<NodeId, usize>,
    labels: Vec<Vector>,
    vectors: Vec<Vector>,
    postings: Postings,
}

impl<'a> Index<'a> {
    fn new(case: &'a Case, method: Method) -> Self {
        assert!(case.outputs.is_sorted());
        let mut graph = EvidenceGraph::new();
        let mut ids = Vec::new();
        let mut labels = Vec::new();
        let mut postings = Postings::new();
        let mut vectors = Vec::new();
        for (i, (text, inputs)) in case.nodes.iter().enumerate() {
            let id = if inputs.is_empty() {
                graph.insert_fact(text, format!("slot-{i}"), 0, 1.0)
            } else {
                let deps: Vec<_> = inputs.iter().map(|&dep| ids[dep]).collect();
                graph.insert_derived(text, 0, &deps)
            }
            .unwrap();
            ids.push(id);
            let mut label = if method == Method::Bm25
                || (!inputs.is_empty() && !matches!(method, Method::Mix | Method::Frozen))
            {
                vec![]
            } else {
                encode(text)
            };
            if method == Method::Postings && inputs.is_empty() {
                add_terms(&mut postings, i, &label);
            }
            let vector = match method {
                Method::Mean | Method::Max | Method::Postings | Method::Bm25 => vec![],
                _ if inputs.is_empty() => std::mem::take(&mut label),
                _ => compose(&label, inputs, &vectors, method),
            };
            labels.push(label);
            vectors.push(vector);
        }
        if method == Method::IndexedLinear {
            for &i in &case.outputs {
                add_terms(&mut postings, i, &vectors[i]);
            }
        }
        let slots = ids.iter().enumerate().map(|(i, &id)| (id, i)).collect();
        Self {
            case,
            method,
            graph,
            ids,
            slots,
            labels,
            vectors,
            postings,
        }
    }

    // A derived text here is only a stable label. All values are in its sources.
    fn update(&mut self, edits: &[(usize, String)], time: i64) -> usize {
        for (i, text) in edits {
            assert!(self.case.nodes[*i].1.is_empty());
            let new = self
                .graph
                .insert_fact(text, format!("slot-{i}"), time, 1.0)
                .unwrap();
            let old = std::mem::replace(&mut self.ids[*i], new);
            self.graph.add_edge(new, old, EdgeKind::Supersedes).unwrap();
            self.slots.remove(&old);
            self.slots.insert(new, *i);
            match self.method {
                Method::Bm25 | Method::Frozen => (),
                Method::Postings => {
                    remove_terms(&mut self.postings, *i, &self.labels[*i]);
                    self.labels[*i] = encode(text);
                    add_terms(&mut self.postings, *i, &self.labels[*i]);
                }
                Method::Mean | Method::Max => self.labels[*i] = encode(text),
                Method::Mix | Method::Linear | Method::IndexedLinear => {
                    self.vectors[*i] = encode(text);
                }
            }
        }
        let dirty = self.graph.recompute_order();
        for &id in &dirty {
            let i = self.slots[&id];
            let inputs = &self.case.nodes[i].1;
            let deps: Vec<_> = inputs.iter().map(|&d| self.ids[d]).collect();
            self.graph.replace_manifest(id, &deps).unwrap();
            self.graph.clear_dirty(id).unwrap();
            if self.method.reactive() {
                let v = compose(&self.labels[i], inputs, &self.vectors, self.method);
                if self.method == Method::IndexedLinear
                    && self.case.outputs.binary_search(&i).is_ok()
                {
                    remove_terms(&mut self.postings, i, &self.vectors[i]);
                    add_terms(&mut self.postings, i, &v);
                }
                self.vectors[i] = v;
            }
        }
        dirty.len()
    }

    fn scores(&self, query: &str) -> Vec<f64> {
        let mut scores = vec![0.0_f64; self.ids.len()];
        let bm25 = self.method == Method::Bm25;
        if bm25 {
            for hit in Bm25Retriever::default().rank(&self.graph, query, self.ids.len()) {
                scores[self.slots[&hit.id]] = hit.score;
            }
        }
        let q = if bm25 { vec![] } else { encode(query) };
        if matches!(self.method, Method::Postings | Method::IndexedLinear) {
            for (term, weight) in &q {
                if let Some(posting) = self.postings.get(term) {
                    for (&slot, &value) in posting {
                        scores[slot] += value * weight;
                    }
                }
            }
        }
        if self.method == Method::IndexedLinear {
            return scores;
        }
        for (i, (_, inputs)) in self.case.nodes.iter().enumerate() {
            if inputs.is_empty() {
                if !bm25 && self.method != Method::Postings {
                    scores[i] = dot(&self.labels[i], &q);
                }
            } else if self.method == Method::Max {
                scores[i] = inputs.iter().map(|&j| scores[j]).fold(0.0, f64::max);
            } else {
                let n = f64::from(u32::try_from(inputs.len()).unwrap());
                scores[i] = inputs.iter().map(|&j| scores[j]).sum::<f64>() / n;
            }
        }
        scores
    }

    fn rank(&self, query: &str) -> Vec<usize> {
        let walk = matches!(
            self.method,
            Method::Mean | Method::Max | Method::Bm25 | Method::Postings | Method::IndexedLinear
        )
        .then(|| self.scores(query));
        let q = if walk.is_none() {
            encode(query)
        } else {
            vec![]
        };
        let mut scores: Vec<_> = self
            .case
            .outputs
            .iter()
            .map(|&i| {
                let score = walk
                    .as_ref()
                    .map_or_else(|| dot(&self.vectors[i], &q), |s| s[i]);
                // Round before the tie break to remove differences from the order of addition.
                (i, (score * 1e10).round())
            })
            .filter(|(_, s)| *s > 0.0)
            .collect();
        scores.sort_unstable_by(|(i, a), (j, b)| {
            b.total_cmp(a).then(self.ids[*i].cmp(&self.ids[*j]))
        });
        scores.into_iter().map(|(i, _)| i).collect()
    }

    fn lock(&self, ranking: &[usize]) -> (Vec<usize>, usize) {
        let mut costs = BTreeMap::new();
        let mut weights = BTreeMap::new();
        let mut pending = vec![];
        for (rank, &slot) in ranking.iter().take(5).enumerate() {
            let id = self.ids[slot];
            weights.insert(id, 1.0 / f64::from(u32::try_from(rank + 1).unwrap()));
            pending.push(id);
        }
        while let Some(id) = pending.pop() {
            let cost = self.graph.get(id).unwrap().text.len() + 1;
            if costs.insert(id, cost).is_none() {
                weights.entry(id).or_insert(0.0);
                pending.extend(self.graph.manifest(id).unwrap());
            }
        }
        let budget = TokenBudget {
            max_tokens: 2048,
            costs: &costs,
        };
        let lock = solve(&self.graph, 1, &weights, Some(budget)).unwrap();
        let mut bytes = 0;
        let mut kept = vec![];
        for id in lock.active_nodes {
            bytes += costs[&id];
            kept.push(self.slots[&id]); // A replaced version has no slot.
        }
        assert!(bytes <= 2048);
        (kept, bytes)
    }

    fn check(&self) {
        assert!(self.graph.dirty().is_empty());
        let mut full = Vec::new();
        for (i, (_, inputs)) in self.case.nodes.iter().enumerate() {
            let id = self.ids[i];
            let actual: BTreeSet<_> = self.graph.manifest(id).unwrap().into_iter().collect();
            assert_eq!(actual, inputs.iter().map(|&j| self.ids[j]).collect());
            if self.method.reactive() {
                let label = encode(&self.graph.get(id).unwrap().text);
                let v = if inputs.is_empty() {
                    label
                } else {
                    compose(&label, inputs, &full, self.method)
                };
                assert_eq!(v, self.vectors[i]);
                full.push(v);
            }
        }
    }
}

fn run(case: &Case) -> Value {
    let mut result = BTreeMap::new();
    let methods = if case.scale {
        &METHODS[..4]
    } else {
        &METHODS[..]
    };
    let mut reference = Vec::new();
    // Start each method at a different position in successive rounds. Round 0 warms up.
    for round in 0..=case.repeats {
        for offset in 0..methods.len() {
            let (method, name) = methods[(round + offset) % methods.len()];
            let start = Instant::now();
            let mut index = Index::new(case, method);
            let build = start.elapsed().as_nanos();
            let start = Instant::now();
            let changed = index.update(&case.edits, 1);
            let write = start.elapsed().as_nanos();
            let mut reads = vec![];
            for (i, q) in case.queries.iter().enumerate() {
                let start = Instant::now();
                let ranked = index.rank(q);
                let search = start.elapsed().as_nanos();
                let (kept, bytes) = index.lock(&ranked);
                let total = start.elapsed().as_nanos();
                if round == 0 {
                    match method {
                        Method::Mean => reference.push((ranked.clone(), kept.clone())),
                        Method::Postings | Method::Linear | Method::IndexedLinear => {
                            assert_eq!(ranked, reference[i].0);
                            assert_eq!(kept, reference[i].1);
                        }
                        _ => (),
                    }
                }
                if i == 0 {
                    let entry = result.entry(name).or_insert_with(|| {
                        json!({
                            "top": &ranked[..ranked.len().min(10)], "active":kept, "bytes":bytes,
                            "changed":changed, "rounds":[]
                        })
                    });
                    if round > 0 {
                        assert_eq!(entry["active"], json!(kept));
                    }
                }
                reads.push((search, total));
            }
            if round == 0 {
                index.check();
            } else {
                result.get_mut(name).unwrap()["rounds"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!([build, write, reads]));
            }
        }
    }
    json!(result)
}

fn main() {
    for line in io::stdin().lock().lines() {
        let case: Case = serde_json::from_str(&line.unwrap()).unwrap();
        println!("{}", run(&case));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diamond() -> Case {
        // Two paths share source 0 and join at output 4. Output 5 has no such path.
        let nodes = [
            ("Gate East", vec![]),
            ("Gate North", vec![]),
            ("Invoice", vec![0]),
            ("Route", vec![0, 1]),
            ("Dispatch", vec![2, 3]),
            ("Archive", vec![1]),
        ];
        Case {
            nodes: nodes.into_iter().map(|(t, d)| (t.into(), d)).collect(),
            outputs: vec![4, 5],
            edits: vec![(0, "Gate West".into())],
            queries: vec!["Gate West".into(), "North".into()],
            repeats: 0,
            scale: false,
        }
    }

    #[test]
    fn a_shared_change_updates_only_its_three_dependents() {
        let case = diamond();
        for method in [Method::Mix, Method::Linear, Method::IndexedLinear] {
            let mut index = Index::new(&case, method);
            let old = index.vectors.clone();
            let root = index.ids[4];
            for time in 1..=100 {
                let value = if time % 2 == 1 {
                    "Gate West"
                } else {
                    "Gate East"
                };
                assert_eq!(index.update(&[(0, value.into())], time), 3);
                index.check();
                assert_eq!(index.ids[4], root);
                assert_eq!(index.vectors[5], old[5]);
                assert_eq!(index.vectors[4] == old[4], time % 2 == 0);
            }
        }
    }

    #[test]
    fn all_walks_read_only_the_active_sources() {
        let case = diamond();
        let result = run(&case);
        for (_, name) in METHODS {
            assert_eq!(result[name]["changed"], 3);
        }
        for name in ["linear", "walk", "postings", "indexed-linear"] {
            assert_eq!(result[name]["top"][0], 4);
            assert!(
                result[name]["active"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(0))
            );
        }
    }

    #[test]
    fn a_context_cannot_contain_a_result_without_its_large_source() {
        let mut case = diamond();
        case.edits[0].1 = "West".repeat(600);
        let mut index = Index::new(&case, Method::Mean);
        index.update(&case.edits, 1);
        let (kept, _) = index.lock(&[4, 5]);
        assert!(!kept.contains(&4));
        assert!(kept.contains(&5));
    }
}
