//! Deterministic oracles that answer from tables. They serve the tests and offline runs:
//! they make no network call.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use elench_core::NodeId;

use crate::oracle::{
    Decoding, Dependency, EdgeClass, EdgeClassification, OracleError, RecomputedDerived,
    RejectedEdits, RuleEdit, RuleView, System1Oracle, System2Oracle, TaskResult,
};
use crate::retrieval::EmbeddingOracle;

/// Counts the calls and gives an error from call number `fail_from` on.
#[derive(Default)]
struct Calls {
    counts: Mutex<BTreeMap<&'static str, usize>>,
    fail_from: Mutex<Option<usize>>,
}

impl Calls {
    fn record(&self, method: &'static str) -> Result<(), OracleError> {
        let mut counts = self.counts.lock().unwrap();
        let total: usize = counts.values().sum();
        if self
            .fail_from
            .lock()
            .unwrap()
            .is_some_and(|from| total >= from)
        {
            return Err(OracleError::Http("mock failure".into()));
        }
        *counts.entry(method).or_default() += 1;
        Ok(())
    }

    fn of(&self, method: &str) -> usize {
        self.counts
            .lock()
            .unwrap()
            .get(method)
            .copied()
            .unwrap_or(0)
    }

    fn total(&self) -> usize {
        self.counts.lock().unwrap().values().sum()
    }
}

/// System 1 from tables. A pair that is not in a table gets the default answer.
pub struct MockSystem1 {
    pub version: String,
    /// `(new_fact, candidate)` to the classification. Default: `Unrelated`.
    pub edges: BTreeMap<(String, String), EdgeClassification>,
    /// `(old_text, new_text)` to the probability. Default: 1 for equal texts, else 0.
    pub equivalence: BTreeMap<(String, String), f64>,
    /// Rule text to the probability. Default: 1.
    pub routes: BTreeMap<String, f64>,
    /// Step text to the score. Default: 0.5.
    pub scores: BTreeMap<String, f64>,
    calls: Calls,
}

impl Default for MockSystem1 {
    fn default() -> Self {
        Self {
            version: "mock-s1".into(),
            edges: BTreeMap::new(),
            equivalence: BTreeMap::new(),
            routes: BTreeMap::new(),
            scores: BTreeMap::new(),
            calls: Calls::default(),
        }
    }
}

impl MockSystem1 {
    #[must_use]
    pub fn versioned(mut self, version: &str) -> Self {
        self.version = version.into();
        self
    }

    #[must_use]
    pub fn edge(self, new_fact: &str, candidate: &str, class: EdgeClass) -> Self {
        self.edge_with(new_fact, candidate, EdgeClassification::certain(class))
    }

    #[must_use]
    pub fn edge_with(
        mut self,
        new_fact: &str,
        candidate: &str,
        classification: EdgeClassification,
    ) -> Self {
        self.edges
            .insert((new_fact.into(), candidate.into()), classification);
        self
    }

    #[must_use]
    pub fn equivalent(mut self, old_text: &str, new_text: &str, probability: f64) -> Self {
        self.equivalence
            .insert((old_text.into(), new_text.into()), probability);
        self
    }

    #[must_use]
    pub fn route(mut self, rule_text: &str, probability: f64) -> Self {
        self.routes.insert(rule_text.into(), probability);
        self
    }

    #[must_use]
    pub fn score(mut self, step_text: &str, score: f64) -> Self {
        self.scores.insert(step_text.into(), score);
        self
    }

    pub fn calls(&self, method: &str) -> usize {
        self.calls.of(method)
    }

    pub fn total_calls(&self) -> usize {
        self.calls.total()
    }

    /// Each call after the first `count` calls gives an error.
    pub fn fail_after(&self, count: usize) {
        *self.calls.fail_from.lock().unwrap() = Some(count);
    }
}

impl System1Oracle for MockSystem1 {
    fn version(&self) -> &str {
        &self.version
    }

    // The batch calls count one call for each item, under the name of the item call.
    async fn classify_edges(
        &self,
        new_fact: &str,
        candidates: &[String],
    ) -> Result<Vec<EdgeClassification>, OracleError> {
        candidates
            .iter()
            .map(|candidate| {
                self.calls.record("classify_edge")?;
                Ok(self
                    .edges
                    .get(&(new_fact.to_string(), candidate.clone()))
                    .copied()
                    .unwrap_or(EdgeClassification::certain(EdgeClass::Unrelated)))
            })
            .collect()
    }

    async fn semantic_equivalent(
        &self,
        old_text: &str,
        new_text: &str,
    ) -> Result<f64, OracleError> {
        self.calls.record("semantic_equivalent")?;
        let same = if old_text == new_text { 1.0 } else { 0.0 };
        Ok(self
            .equivalence
            .get(&(old_text.to_string(), new_text.to_string()))
            .copied()
            .unwrap_or(same))
    }

    async fn route_rules(
        &self,
        _compact_state: &str,
        rule_texts: &[String],
    ) -> Result<Vec<f64>, OracleError> {
        rule_texts
            .iter()
            .map(|rule| {
                self.calls.record("route_rule")?;
                Ok(self.routes.get(rule).copied().unwrap_or(1.0))
            })
            .collect()
    }

    async fn score_steps(&self, _goal: &str, steps: &[String]) -> Result<Vec<f64>, OracleError> {
        steps
            .iter()
            .map(|step| {
                self.calls.record("score_step")?;
                Ok(self.scores.get(step).copied().unwrap_or(0.5))
            })
            .collect()
    }
}

/// Embeddings from a table. A text that is not in the table gets a vector of zeros, so
/// it is similar to no text.
pub struct MockEmbedder {
    pub version: String,
    /// Text to its vector. All vectors must have the same length.
    pub vectors: BTreeMap<String, Vec<f32>>,
    calls: Calls,
}

impl Default for MockEmbedder {
    fn default() -> Self {
        Self {
            version: "mock-embed".into(),
            vectors: BTreeMap::new(),
            calls: Calls::default(),
        }
    }
}

impl MockEmbedder {
    #[must_use]
    pub fn vector(mut self, text: &str, vector: &[f32]) -> Self {
        self.vectors.insert(text.into(), vector.to_vec());
        self
    }

    /// The number of texts that the mock got.
    pub fn calls(&self) -> usize {
        self.calls.of("embed")
    }

    /// Each text after the first `count` texts gives an error.
    pub fn fail_after(&self, count: usize) {
        *self.calls.fail_from.lock().unwrap() = Some(count);
    }
}

impl EmbeddingOracle for MockEmbedder {
    fn version(&self) -> &str {
        &self.version
    }

    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, OracleError> {
        let length = self.vectors.values().next().map_or(0, Vec::len);
        texts
            .iter()
            .map(|text| {
                self.calls.record("embed")?;
                let vector = self.vectors.get(text).cloned();
                Ok(vector.unwrap_or_else(|| vec![0.0; length]))
            })
            .collect()
    }
}

/// `(context_prompt, query, decoding)` to the result of a task run.
pub type TaskFn = Box<dyn Fn(&str, &str, Decoding) -> TaskResult + Send + Sync>;

/// The used and the only read dependencies of one `recompute_from_reads` call.
pub type Reads = (Vec<NodeId>, Vec<NodeId>);

/// System 2 from tables and one function for the task runs.
pub struct MockSystem2 {
    pub version: String,
    /// Old text to the new text. Default: the old text with ` (updated)` at the end.
    pub rewrites: BTreeMap<String, String>,
    /// If set, each rebuild cites these ids. Default: all given dependencies.
    pub cited: Option<Vec<NodeId>>,
    /// Old texts with a rebuild that gives no usable answer.
    pub broken: BTreeSet<String>,
    /// Default: one step, and an answer that names the decoding of the run.
    pub task: TaskFn,
    /// The edits that the first try of the curator gives for a task.
    pub edits: Vec<RuleEdit>,
    /// The edits of the second try and of the tries after it. A try with no entry
    /// gives the edits of the first try again.
    pub retries: Vec<Vec<RuleEdit>>,
    calls: Calls,
    curated: Mutex<Vec<Vec<NodeId>>>,
    reads: Mutex<Vec<Reads>>,
}

impl Default for MockSystem2 {
    fn default() -> Self {
        Self {
            version: "mock-s2".into(),
            rewrites: BTreeMap::new(),
            cited: None,
            broken: BTreeSet::new(),
            task: Box::new(|_, query, decoding| TaskResult {
                steps: vec![format!("step for {query}")],
                answer: format!("answer {decoding:?}"),
            }),
            edits: Vec::new(),
            retries: Vec::new(),
            calls: Calls::default(),
            curated: Mutex::new(Vec::new()),
            reads: Mutex::new(Vec::new()),
        }
    }
}

impl MockSystem2 {
    #[must_use]
    pub fn task(
        mut self,
        task: impl Fn(&str, &str, Decoding) -> TaskResult + Send + Sync + 'static,
    ) -> Self {
        self.task = Box::new(task);
        self
    }

    #[must_use]
    pub fn edit(mut self, edit: RuleEdit) -> Self {
        self.edits.push(edit);
        self
    }

    /// The edits of the next try of the curator, after the tries that are set.
    #[must_use]
    pub fn retry(mut self, edits: Vec<RuleEdit>) -> Self {
        self.retries.push(edits);
        self
    }

    #[must_use]
    pub fn cite(mut self, ids: &[NodeId]) -> Self {
        self.cited = Some(ids.to_vec());
        self
    }

    #[must_use]
    pub fn rewrite(mut self, old_text: &str, new_text: &str) -> Self {
        self.rewrites.insert(old_text.into(), new_text.into());
        self
    }

    pub fn calls(&self, method: &str) -> usize {
        self.calls.of(method)
    }

    pub fn total_calls(&self) -> usize {
        self.calls.total()
    }

    /// The rule ids that each `curate_rules` call got.
    pub fn reads(&self) -> Vec<Reads> {
        self.reads.lock().unwrap().clone()
    }

    #[must_use]
    pub fn curated(&self) -> Vec<Vec<NodeId>> {
        self.curated.lock().unwrap().clone()
    }

    /// Each call after the first `count` calls gives an error.
    pub fn fail_after(&self, count: usize) {
        *self.calls.fail_from.lock().unwrap() = Some(count);
    }
}

impl System2Oracle for MockSystem2 {
    fn version(&self) -> &str {
        &self.version
    }

    async fn recompute_derived(
        &self,
        _context: &str,
        old_derived: &str,
        updated_deps: &[Dependency],
    ) -> Result<RecomputedDerived, OracleError> {
        self.calls.record("recompute_derived")?;
        if self.broken.contains(old_derived) {
            return Err(OracleError::InvalidAnswer("mock answer with no end".into()));
        }
        let text = self
            .rewrites
            .get(old_derived)
            .cloned()
            .unwrap_or_else(|| format!("{old_derived} (updated)"));
        let cited_ids = self
            .cited
            .clone()
            .unwrap_or_else(|| updated_deps.iter().map(|dep| dep.id).collect());
        Ok(RecomputedDerived { text, cited_ids })
    }

    async fn recompute_from_reads(
        &self,
        context: &str,
        old_derived: &str,
        used: &[Dependency],
        only_read: &[Dependency],
    ) -> Result<RecomputedDerived, OracleError> {
        let ids = |deps: &[Dependency]| deps.iter().map(|dep| dep.id).collect();
        self.reads.lock().unwrap().push((ids(used), ids(only_read)));
        let all = [used, only_read].concat();
        self.recompute_derived(context, old_derived, &all).await
    }

    async fn execute_task(
        &self,
        context_prompt: &str,
        query: &str,
        decoding: Decoding,
    ) -> Result<TaskResult, OracleError> {
        self.calls.record("execute_task")?;
        Ok((self.task)(context_prompt, query, decoding))
    }

    async fn curate_rules(
        &self,
        _evidence: &str,
        rules: &[RuleView],
        rejected: &[RejectedEdits],
    ) -> Result<Vec<RuleEdit>, OracleError> {
        self.calls.record("curate_rules")?;
        let ids = rules.iter().map(|rule| rule.id).collect();
        self.curated.lock().unwrap().push(ids);
        let retry = rejected
            .len()
            .checked_sub(1)
            .and_then(|at| self.retries.get(at));
        Ok(retry.unwrap_or(&self.edits).clone())
    }
}
