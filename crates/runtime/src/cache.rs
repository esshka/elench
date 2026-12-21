use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::sync::Arc;

use elench_store::{CacheKey, Store, cache_key};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::oracle::{
    Decoding, Dependency, EdgeClassification, OracleError, RecomputedDerived, RejectedEdits,
    RuleEdit, RuleView, System1Oracle, System2Oracle, TaskResult,
};
use crate::retrieval::EmbeddingOracle;
use crate::runner::{RunStep, TaskRunner, Trajectory};

/// An oracle that reads each answer from the store if the same call was made before.
/// The key has the oracle version, the method name and all arguments.
pub struct Cached<O> {
    inner: O,
    store: Arc<Store>,
}

impl<O> Cached<O> {
    pub fn new(inner: O, store: Arc<Store>) -> Self {
        Self { inner, store }
    }

    pub fn inner(&self) -> &O {
        &self.inner
    }
}

// postcard writes no field names, and each payload is a tuple of the method name and the
// arguments in a fixed order. Thus the same call always gives the same key.
//
// ponytail: the store calls block the async thread (about 6 ms for a put). Move them to
// `spawn_blocking` if many calls run at the same time.
async fn cached<P, R, F>(
    store: &Store,
    version: &str,
    payload: &P,
    call: F,
) -> Result<R, OracleError>
where
    P: Serialize,
    R: Serialize + DeserializeOwned,
    F: Future<Output = Result<R, OracleError>>,
{
    let key = cache_key(version, &encode(payload)?);
    if let Some(bytes) = store.cache_lookup(&key).map_err(cache_error)? {
        return decode(&bytes);
    }
    put(store, &key, call.await?)
}

/// Stores the answer and gives the answer that is in the store after that.
fn put<R>(store: &Store, key: &CacheKey, answer: R) -> Result<R, OracleError>
where
    R: Serialize + DeserializeOwned,
{
    let entry = (*key, encode(&answer)?);
    let before = store.cache_put_many(&[entry]).map_err(cache_error)?;
    // Two equal calls can run at the same time. The store keeps the first answer, and
    // the two callers must get that same answer.
    match before.into_iter().next().flatten() {
        Some(bytes) => decode(&bytes),
        None => Ok(answer),
    }
}

/// A call with many items. Each item has its own cache entry, so a later call with some
/// of the same items asks the oracle only for the new ones.
struct Batch<R> {
    keys: Vec<CacheKey>,
    stored: Vec<Option<R>>,
}

impl<R: Clone + Serialize + DeserializeOwned> Batch<R> {
    /// Reads the stored answers. Each payload is the payload of one item.
    fn read<P: Serialize>(
        store: &Store,
        version: &str,
        payloads: impl Iterator<Item = P>,
    ) -> Result<Self, OracleError> {
        let mut batch = Self {
            keys: Vec::new(),
            stored: Vec::new(),
        };
        for payload in payloads {
            let key = cache_key(version, &encode(&payload)?);
            let bytes = store.cache_lookup(&key).map_err(cache_error)?;
            batch.stored.push(bytes.as_deref().map(decode).transpose()?);
            batch.keys.push(key);
        }
        Ok(batch)
    }

    /// The positions of the items to ask: no stored answer, and each key one time.
    fn to_ask(&self) -> Vec<usize> {
        let mut seen = BTreeSet::new();
        (0..self.keys.len())
            .filter(|&at| self.stored[at].is_none() && seen.insert(self.keys[at]))
            .collect()
    }

    /// The items that have no stored answer. Two equal items are asked one time.
    fn missing(&self, items: &[String]) -> Vec<String> {
        self.to_ask()
            .into_iter()
            .map(|at| items[at].clone())
            .collect()
    }

    /// Stores the answers for the missing items in one commit, and gives all answers in
    /// item order.
    fn fill(self, store: &Store, fresh: Vec<R>) -> Result<Vec<R>, OracleError> {
        let asked = self.to_ask();
        // Examined before the write: a short answer must not go into the cache.
        if fresh.len() != asked.len() {
            return Err(OracleError::InvalidAnswer(format!(
                "{} answers for {} items",
                fresh.len(),
                asked.len()
            )));
        }
        let entries = asked
            .iter()
            .zip(&fresh)
            .map(|(&at, answer)| Ok((self.keys[at], encode(answer)?)))
            .collect::<Result<Vec<_>, OracleError>>()?;
        let before = store.cache_put_many(&entries).map_err(cache_error)?;

        let mut answers = BTreeMap::new();
        for ((at, answer), before) in asked.into_iter().zip(fresh).zip(before) {
            // An equal call that ran at the same time can have its answer in the store.
            let answer = match before {
                Some(bytes) => decode(&bytes)?,
                None => answer,
            };
            answers.insert(self.keys[at], answer);
        }
        Ok(self
            .keys
            .iter()
            .zip(self.stored)
            .map(|(key, stored)| stored.unwrap_or_else(|| answers[key].clone()))
            .collect())
    }
}

fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, OracleError> {
    postcard::to_stdvec(value).map_err(cache_error)
}

fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, OracleError> {
    postcard::from_bytes(bytes).map_err(cache_error)
}

fn cache_error(error: impl std::fmt::Display) -> OracleError {
    OracleError::Cache(error.to_string())
}

impl<O: System1Oracle> System1Oracle for Cached<O> {
    fn version(&self) -> &str {
        self.inner.version()
    }

    async fn classify_edges(
        &self,
        new_fact: &str,
        candidates: &[String],
    ) -> Result<Vec<EdgeClassification>, OracleError> {
        let payloads = candidates
            .iter()
            .map(|candidate| ("classify_edge", new_fact, candidate.as_str()));
        let batch = Batch::read(&self.store, self.version(), payloads)?;
        let missing = batch.missing(candidates);
        let fresh = if missing.is_empty() {
            Vec::new()
        } else {
            self.inner.classify_edges(new_fact, &missing).await?
        };
        batch.fill(&self.store, fresh)
    }

    async fn semantic_equivalent(
        &self,
        old_text: &str,
        new_text: &str,
    ) -> Result<f64, OracleError> {
        let payload = ("semantic_equivalent", old_text, new_text);
        let call = self.inner.semantic_equivalent(old_text, new_text);
        cached(&self.store, self.version(), &payload, call).await
    }

    async fn route_rules(
        &self,
        compact_state: &str,
        rule_texts: &[String],
    ) -> Result<Vec<f64>, OracleError> {
        let payloads = rule_texts
            .iter()
            .map(|rule| ("route_rule", compact_state, rule.as_str()));
        let batch = Batch::read(&self.store, self.version(), payloads)?;
        let missing = batch.missing(rule_texts);
        let fresh = if missing.is_empty() {
            Vec::new()
        } else {
            self.inner.route_rules(compact_state, &missing).await?
        };
        batch.fill(&self.store, fresh)
    }

    async fn score_steps(&self, goal: &str, steps: &[String]) -> Result<Vec<f64>, OracleError> {
        let payloads = steps
            .iter()
            .map(|step| ("score_steps", goal, step.as_str()));
        let batch = Batch::read(&self.store, self.version(), payloads)?;
        let missing = batch.missing(steps);
        let fresh = if missing.is_empty() {
            Vec::new()
        } else {
            self.inner.score_steps(goal, &missing).await?
        };
        batch.fill(&self.store, fresh)
    }
}

// One entry for each text. The answers are in the API cache and not in a generation,
// so they stay after a rollback.
impl<E: EmbeddingOracle> EmbeddingOracle for Cached<E> {
    fn version(&self) -> &str {
        self.inner.version()
    }

    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, OracleError> {
        let payloads = texts.iter().map(|text| ("embed", text.as_str()));
        let batch = Batch::read(&self.store, self.version(), payloads)?;
        let missing = batch.missing(texts);
        let fresh = if missing.is_empty() {
            Vec::new()
        } else {
            self.inner.embed(&missing).await?
        };
        batch.fill(&self.store, fresh)
    }
}

impl<O: System2Oracle> System2Oracle for Cached<O> {
    fn version(&self) -> &str {
        self.inner.version()
    }

    async fn recompute_derived(
        &self,
        context: &str,
        old_derived: &str,
        updated_deps: &[Dependency],
    ) -> Result<RecomputedDerived, OracleError> {
        let payload = ("recompute_derived", context, old_derived, updated_deps);
        let call = self
            .inner
            .recompute_derived(context, old_derived, updated_deps);
        cached(&self.store, self.version(), &payload, call).await
    }

    async fn recompute_from_reads(
        &self,
        context: &str,
        old_derived: &str,
        used: &[Dependency],
        only_read: &[Dependency],
    ) -> Result<RecomputedDerived, OracleError> {
        let payload = (
            "recompute_from_reads",
            context,
            old_derived,
            used,
            only_read,
        );
        let call = self
            .inner
            .recompute_from_reads(context, old_derived, used, only_read);
        cached(&self.store, self.version(), &payload, call).await
    }

    async fn execute_task(
        &self,
        context_prompt: &str,
        query: &str,
        decoding: Decoding,
    ) -> Result<TaskResult, OracleError> {
        let payload = ("execute_task", context_prompt, query, decoding);
        let call = self.inner.execute_task(context_prompt, query, decoding);
        cached(&self.store, self.version(), &payload, call).await
    }

    async fn curate_rules(
        &self,
        evidence: &str,
        rules: &[RuleView],
        rejected: &[RejectedEdits],
    ) -> Result<Vec<RuleEdit>, OracleError> {
        let payload = ("curate_rules", evidence, rules, rejected);
        let call = self.inner.curate_rules(evidence, rules, rejected);
        cached(&self.store, self.version(), &payload, call).await
    }
}

/// A runner that reads each run from the store if the same run was made before. The key
/// has the runner version, the context, the task, the decoding and the prefix. Thus a
/// second experiment with the same runs makes no model call.
pub struct CachedRunner<T> {
    inner: T,
    store: Arc<Store>,
}

impl<T> CachedRunner<T> {
    pub fn new(inner: T, store: Arc<Store>) -> Self {
        Self { inner, store }
    }
}

impl<T: TaskRunner> TaskRunner for CachedRunner<T> {
    fn version(&self) -> &str {
        self.inner.version()
    }

    async fn run(
        &self,
        context: &str,
        task: &str,
        decoding: Decoding,
        prefix: &[RunStep],
    ) -> Result<Trajectory, OracleError> {
        let payload = ("run_task", context, task, decoding, prefix);
        let call = self.inner.run(context, task, decoding, prefix);
        cached(&self.store, self.version(), &payload, call).await
    }
}

#[cfg(test)]
mod tests;
