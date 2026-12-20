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
    #[serde(default)]
    representations: bool,
    #[serde(default)]
    diagnostics: bool,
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
    Multi,
    Sparse,
    Roles,
    RoleWalk,
    WordWalk,
    Query,
}

impl Method {
    fn linear(self) -> bool {
        matches!(
            self,
            Self::Linear | Self::IndexedLinear | Self::Sparse | Self::Roles
        )
    }

    fn indexed_outputs(self) -> bool {
        matches!(self, Self::IndexedLinear | Self::Sparse | Self::Roles)
    }

    fn indexed_sources(self) -> bool {
        matches!(
            self,
            Self::Postings | Self::Multi | Self::Query | Self::RoleWalk | Self::WordWalk
        )
    }

    fn roles(self) -> bool {
        matches!(self, Self::Roles | Self::RoleWalk)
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

const REPRESENTATIONS: [(Method, &str); 7] = [
    (Method::Postings, "postings"),
    (Method::Multi, "multi"),
    (Method::Sparse, "sparse"),
    (Method::Roles, "roles"),
    (Method::Query, "query"),
    (Method::RoleWalk, "role-walk"),
    (Method::WordWalk, "word-walk"),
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

type Frequencies = BTreeMap<[u8; 3], u32>;

// The initial document frequencies stay fixed so an edit affects only its dependents.
fn frequencies(case: &Case) -> Frequencies {
    let mut counts = Frequencies::new();
    for (text, deps) in &case.nodes {
        if deps.is_empty() {
            for (term, _) in encode(text) {
                *counts.entry(term).or_default() += 1;
            }
        }
    }
    counts
}

fn prune(v: &mut Vector, df: &Frequencies) {
    if v.len() > 16 {
        let priority = |(term, weight): &([u8; 3], f64)| {
            weight / f64::from(*df.get(term).unwrap_or(&1)).sqrt()
        };
        v.sort_unstable_by(|a, b| priority(b).total_cmp(&priority(a)).then(a.0.cmp(&b.0)));
        v.truncate(16);
        v.sort_unstable_by_key(|item| item.0);
    }
}

fn compose(
    label: &Vector,
    inputs: &[usize],
    vectors: &[Vector],
    method: Method,
    df: &Frequencies,
) -> Vector {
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
        if method == Method::Sparse {
            prune(&mut result, df);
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

// A role is explicit only in a two-word fact of the form "role: value".
// Use a separate coordinate for each pair. ASCII trigrams cannot start with 255.
#[derive(Default)]
struct Roles(BTreeMap<String, [u8; 3]>);

fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
}

impl Roles {
    fn source(&mut self, text: &str) -> Vector {
        let mut v = encode(text);
        if let Some((role, value)) = text.split_once(':') {
            let fields: Vec<_> = words(role).chain(words(value)).collect();
            if fields.len() == 2 {
                let [a, b] = u16::try_from(self.0.len())
                    .expect("too many role pairs")
                    .to_be_bytes();
                v.push((*self.0.entry(fields.join(" ")).or_insert([255, a, b]), 1.0));
            }
        }
        v
    }

    fn query(&self, text: &str, parse_fields: bool) -> Vector {
        let mut v = encode(text);
        let mut terms = BTreeSet::new();
        if parse_fields {
            for field in text.split(',') {
                let tokens: Vec<_> = words(field).collect();
                let key = match tokens.as_slice() {
                    [.., value, link, role] if link == "as" => format!("{role} {value}"),
                    [.., role, value] => format!("{role} {value}"),
                    _ => continue,
                };
                if let Some(term) = self.0.get(&key) {
                    terms.insert(term);
                }
            }
        } else {
            let tokens: Vec<_> = words(text).collect();
            terms.extend(
                tokens
                    .windows(2)
                    .filter_map(|pair| self.0.get(&pair.join(" "))),
            );
        }
        v.extend(terms.into_iter().map(|&term| (term, 1.0)));
        v
    }
}

// Source slots are stable. A multi-vector result keeps a reference to each distinct source.
fn source_sets(case: &Case) -> Vec<Vec<usize>> {
    let mut sets: Vec<Vec<usize>> = Vec::new();
    for (i, (_, deps)) in case.nodes.iter().enumerate() {
        if deps.is_empty() {
            sets.push(vec![i]);
        } else {
            let parents: BTreeSet<_> = deps.iter().flat_map(|&d| sets[d].iter().copied()).collect();
            sets.push(parents.into_iter().collect());
        }
    }
    sets
}

fn lookup(postings: &Postings, q: &Vector, scores: &mut [f64]) {
    for (term, weight) in q {
        if let Some(posting) = postings.get(term) {
            for (&slot, &value) in posting {
                scores[slot] += value * weight;
            }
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
    roles: Roles,
    df: Frequencies,
    sources: Vec<Vec<usize>>,
}

impl<'a> Index<'a> {
    fn new(case: &'a Case, method: Method) -> Self {
        assert!(case.outputs.is_sorted());
        let mut graph = EvidenceGraph::new();
        let mut ids = Vec::new();
        let mut labels = Vec::new();
        let mut postings = Postings::new();
        let mut vectors = Vec::new();
        let mut roles = Roles::default();
        let df = if method == Method::Sparse {
            frequencies(case)
        } else {
            Frequencies::new()
        };
        let sources = if method == Method::Multi {
            source_sets(case)
        } else {
            vec![]
        };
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
            } else if method.roles() {
                roles.source(text)
            } else {
                encode(text)
            };
            if method.indexed_sources() && inputs.is_empty() {
                add_terms(&mut postings, i, &label);
            }
            let vector = match method {
                _ if method.indexed_sources()
                    || matches!(method, Method::Mean | Method::Max | Method::Bm25) =>
                {
                    vec![]
                }
                _ if inputs.is_empty() => std::mem::take(&mut label),
                _ => compose(&label, inputs, &vectors, method, &df),
            };
            labels.push(label);
            vectors.push(vector);
        }
        if method.indexed_outputs() {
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
            roles,
            df,
            sources,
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
            if !matches!(self.method, Method::Bm25 | Method::Frozen) {
                let next = if self.method.roles() {
                    self.roles.source(text)
                } else {
                    encode(text)
                };
                if self.method.indexed_sources() {
                    remove_terms(&mut self.postings, *i, &self.labels[*i]);
                    add_terms(&mut self.postings, *i, &next);
                }
                if self.method.reactive() {
                    self.vectors[*i] = next;
                } else {
                    self.labels[*i] = next;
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
                let v = compose(
                    &self.labels[i],
                    inputs,
                    &self.vectors,
                    self.method,
                    &self.df,
                );
                if self.method.indexed_outputs() && self.case.outputs.binary_search(&i).is_ok() {
                    remove_terms(&mut self.postings, i, &self.vectors[i]);
                    add_terms(&mut self.postings, i, &v);
                }
                self.vectors[i] = v;
            }
        }
        dirty.len()
    }

    fn multi_scores(&self, query: &str) -> Vec<f64> {
        let mut scores = vec![0.0; self.ids.len()];
        let mut hits = vec![0.0; self.ids.len()];
        let mut count = 0.0;
        for word in words(query).filter(|w| w.len() >= 3) {
            hits.fill(0.0);
            lookup(&self.postings, &encode(&word), &mut hits);
            if self.method == Method::WordWalk {
                for (i, (_, inputs)) in self.case.nodes.iter().enumerate() {
                    if !inputs.is_empty() {
                        hits[i] = inputs.iter().map(|&j| hits[j]).fold(0.0, f64::max);
                    }
                }
                for &i in &self.case.outputs {
                    scores[i] += hits[i];
                }
            } else {
                for &i in &self.case.outputs {
                    scores[i] += self.sources[i].iter().map(|&j| hits[j]).fold(0.0, f64::max);
                }
            }
            count += 1.0;
        }
        if count > 0.0 {
            for &i in &self.case.outputs {
                scores[i] /= count;
            }
        }
        scores
    }

    fn scores(&self, query: &str) -> Vec<f64> {
        let mut scores = vec![0.0_f64; self.ids.len()];
        let bm25 = self.method == Method::Bm25;
        if bm25 {
            for hit in Bm25Retriever::default().rank(&self.graph, query, self.ids.len()) {
                scores[self.slots[&hit.id]] = hit.score;
            }
        }
        let q = if bm25 {
            vec![]
        } else if self.method.roles() {
            self.roles.query(query, self.case.diagnostics)
        } else {
            encode(query)
        };
        if self.method.indexed_sources() || self.method.indexed_outputs() {
            lookup(&self.postings, &q, &mut scores);
        }
        if self.method.indexed_outputs() {
            return scores;
        }
        for (i, (_, inputs)) in self.case.nodes.iter().enumerate() {
            if inputs.is_empty() {
                if !bm25 && !self.method.indexed_sources() {
                    scores[i] = dot(&self.labels[i], &q);
                }
            } else if self.method == Method::Query {
                let total: f64 = inputs.iter().map(|&j| scores[j]).sum();
                if total > 0.0 {
                    scores[i] = inputs.iter().map(|&j| scores[j] * scores[j]).sum::<f64>() / total;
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
        let walk = match self.method {
            Method::Linear | Method::Mix | Method::Frozen => None,
            Method::Multi | Method::WordWalk => Some(self.multi_scores(query)),
            _ => Some(self.scores(query)),
        };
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
        let mut roles = Roles(self.roles.0.clone());
        for (i, (_, inputs)) in self.case.nodes.iter().enumerate() {
            let id = self.ids[i];
            let actual: BTreeSet<_> = self.graph.manifest(id).unwrap().into_iter().collect();
            assert_eq!(actual, inputs.iter().map(|&j| self.ids[j]).collect());
            if self.method.reactive() {
                let text = &self.graph.get(id).unwrap().text;
                let v = if inputs.is_empty() && self.method.roles() {
                    roles.source(text)
                } else if inputs.is_empty() {
                    encode(text)
                } else {
                    compose(&encode(text), inputs, &full, self.method, &self.df)
                };
                assert_eq!(v, self.vectors[i]);
                full.push(v);
            }
        }
    }
}

fn run(case: &Case) -> Value {
    let mut result = BTreeMap::new();
    let methods = if case.diagnostics {
        &REPRESENTATIONS[..]
    } else if case.representations {
        &REPRESENTATIONS[..6]
    } else if case.scale {
        &METHODS[..4]
    } else {
        &METHODS[..]
    };
    let mut reference = Vec::new();
    let mut roles = Vec::new();
    let mut multi = Vec::new();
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
                        Method::Multi => multi.push((ranked.clone(), kept.clone())),
                        Method::WordWalk => {
                            assert_eq!(ranked, multi[i].0);
                            assert_eq!(kept, multi[i].1);
                        }
                        Method::Roles => roles.push((ranked.clone(), kept.clone())),
                        Method::RoleWalk => {
                            assert_eq!(ranked, roles[i].0);
                            assert_eq!(kept, roles[i].1);
                        }
                        Method::Postings if case.representations || case.diagnostics => (),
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
            representations: false,
            diagnostics: false,
        }
    }

    #[test]
    fn a_shared_change_updates_only_its_three_dependents() {
        let case = diamond();
        for method in [
            Method::Mix,
            Method::Linear,
            Method::IndexedLinear,
            Method::Sparse,
            Method::Roles,
        ] {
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
    fn sparse_vectors_keep_rare_terms_and_stay_sorted() {
        let mut v: Vector = (0..20).map(|i| ([i, 0, 0], 1.0)).collect();
        let df = Frequencies::from([([0, 0, 0], 9)]);
        prune(&mut v, &df);
        assert_eq!(v.len(), 16);
        assert!(v.is_sorted());
        assert_eq!(v[0], ([1, 0, 0], 1.0));
        assert_eq!(v[15], ([16, 0, 0], 1.0));
    }

    #[test]
    fn field_parser_does_not_match_across_commas() {
        let mut roles = Roles::default();
        for fact in ["from: Oslo", "to: Prague", "from: Prague"] {
            roles.source(fact);
        }
        let matches = |text, parse| {
            roles
                .query(text, parse)
                .into_iter()
                .filter(|(key, _)| key[0] == 255)
                .collect::<Vector>()
        };
        let reverse = "Oslo as from, Prague as to";
        assert_eq!(matches(reverse, false), vec![(roles.0["from prague"], 1.0)]);
        assert_eq!(matches(reverse, true).len(), 2);
        assert_eq!(
            matches(reverse, true),
            matches("from Oslo, to Prague", true)
        );
    }

    #[test]
    fn both_controls_match_after_a_shared_role_changes() {
        let mut case = diamond();
        case.nodes[0].0 = "from: East".into();
        case.nodes[1].0 = "from: North".into();
        case.edits[0].1 = "from: West".into();
        case.queries = vec!["West as from".into(), "East".into(), "North".into()];
        case.representations = true;
        case.diagnostics = true;
        assert_eq!(source_sets(&case)[4], vec![0, 1]);
        let result = run(&case);
        for (method, name) in REPRESENTATIONS {
            assert_eq!(result[name]["top"][0], 4);
            let mut index = Index::new(&case, method);
            assert_eq!(index.rank("East"), vec![4]);
            index.update(&case.edits, 1);
            assert!(index.rank("East").is_empty());
            assert_eq!(index.rank("West"), vec![4]);
        }
    }

    #[test]
    fn query_weights_ignore_zero_scores() {
        let case = diamond();
        let index = Index::new(&case, Method::Query);
        let scores = index.scores("North");
        assert!(scores[1] > 0.0);
        assert!(scores[2].abs() < f64::EPSILON);
        assert!((scores[4] - scores[1]).abs() < 1e-10);
        assert!(index.rank("XYZ").is_empty());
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
