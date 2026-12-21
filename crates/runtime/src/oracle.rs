use std::future::Future;

use elench_core::NodeId;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Clone, Debug, Error, PartialEq, Eq, Serialize, Deserialize)]
pub enum OracleError {
    #[error("model `{0}` is an alias that can move: use a versioned model id")]
    UnpinnedModel(String),
    #[error("the client configuration is not valid: {0}")]
    Config(String),
    #[error("HTTP request did not complete: {0}")]
    Http(String),
    #[error("the API answered with status {status}: {body}")]
    Status { status: u16, body: String },
    #[error("the answer of the model is not valid: {0}")]
    InvalidAnswer(String),
    #[error("the answer cache gave an error: {0}")]
    Cache(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum EdgeClass {
    Supports,
    Contradicts,
    Supersedes,
    Unrelated,
}

/// How a new statement relates to an existing node: one probability for each class.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EdgeClassification {
    pub supports: f64,
    pub contradicts: f64,
    pub supersedes: f64,
    pub unrelated: f64,
}

impl EdgeClassification {
    /// Probability 1 for one class.
    #[must_use]
    pub fn certain(class: EdgeClass) -> Self {
        let of = |other| if other == class { 1.0 } else { 0.0 };
        Self {
            supports: of(EdgeClass::Supports),
            contradicts: of(EdgeClass::Contradicts),
            supersedes: of(EdgeClass::Supersedes),
            unrelated: of(EdgeClass::Unrelated),
        }
    }

    /// The class with the highest probability, and that probability. On a tie, the class
    /// that changes the graph least comes first: `Unrelated`, `Supports`, `Contradicts`,
    /// `Supersedes`.
    #[must_use]
    pub fn best(&self) -> (EdgeClass, f64) {
        [
            (EdgeClass::Unrelated, self.unrelated),
            (EdgeClass::Supports, self.supports),
            (EdgeClass::Contradicts, self.contradicts),
            (EdgeClass::Supersedes, self.supersedes),
        ]
        .into_iter()
        .fold((EdgeClass::Unrelated, f64::NEG_INFINITY), |best, next| {
            if next.1 > best.1 { next } else { best }
        })
    }
}

/// System 1: fast, calibrated, typed judgments. Each probability and score is in `[0, 1]`.
pub trait System1Oracle: Send + Sync {
    /// The pinned model id and the version of the prompt set. It is part of each cache key.
    fn version(&self) -> &str;

    /// How `new_fact` relates to each candidate: one answer for each candidate, in the
    /// same order. `Supersedes` means that the new fact replaces the candidate. The
    /// answer for a candidate must not change with the other candidates of the call.
    fn classify_edges(
        &self,
        new_fact: &str,
        candidates: &[String],
    ) -> impl Future<Output = Result<Vec<EdgeClassification>, OracleError>> + Send;

    /// The probability that the two texts have the same meaning.
    fn semantic_equivalent(
        &self,
        old_text: &str,
        new_text: &str,
    ) -> impl Future<Output = Result<f64, OracleError>> + Send;

    /// The probability that each rule applies to the state, in the order of the rules.
    /// The answer for a rule must not change with the other rules of the call.
    fn route_rules(
        &self,
        compact_state: &str,
        rule_texts: &[String],
    ) -> impl Future<Output = Result<Vec<f64>, OracleError>> + Send;

    /// How much each step helps the goal, in the order of the steps: 0 is harmful, 1 is
    /// a clear step to the goal. The answer for a step must not change with the other
    /// steps of the call.
    fn score_steps(
        &self,
        goal: &str,
        steps: &[String],
    ) -> impl Future<Output = Result<Vec<f64>, OracleError>> + Send;
}

/// One node that a derived memory can cite.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dependency {
    pub id: NodeId,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecomputedDerived {
    pub text: String,
    /// The dependencies that the new text uses, from the given ones only. The
    /// node keeps all the dependencies that it was given, and a context takes these.
    pub cited_ids: Vec<NodeId>,
}

/// How the model decodes one run of a task.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Decoding {
    /// Temperature 0. The run that measures a playbook: the same context gives the
    /// same run.
    Deterministic,
    /// A sample run. The number selects one of many different runs of the same task.
    Sample(u32),
    /// One more run that measures a playbook, with temperature 0 as `Deterministic`. A
    /// server can give different runs for an equal request, so the mean of some runs
    /// measures a playbook with less noise. The number is 1 or more: it makes the run a
    /// run of its own in a cache.
    // Keep new variants at the end: the position of a variant is in each cache key.
    Repeat(u32),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskResult {
    pub steps: Vec<String>,
    pub answer: String,
}

/// One rule as the curator sees it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RuleView {
    pub id: NodeId,
    pub text: String,
    pub trials: u32,
    pub lcb: f64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuleEdit {
    Add {
        text: String,
    },
    /// The new text supersedes the rule.
    Replace {
        rule: NodeId,
        text: String,
    },
    /// The rule leaves the playbook. Its node and its statistics stay.
    // Keep new variants at the end: the cache stores the index of the variant.
    Retire {
        rule: NodeId,
    },
}

/// Edits of an earlier try of the curator for the same task, which were not kept.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RejectedEdits {
    pub edits: Vec<RuleEdit>,
    pub reason: String,
}

/// System 2: a generative model with structured outputs.
pub trait System2Oracle: Send + Sync {
    /// The pinned model id and the version of the prompt set. It is part of each cache key.
    fn version(&self) -> &str;

    /// Writes the derived memory again from its updated dependencies. `context` tells
    /// which dependencies changed.
    fn recompute_derived(
        &self,
        context: &str,
        old_derived: &str,
        updated_deps: &[Dependency],
    ) -> impl Future<Output = Result<RecomputedDerived, OracleError>> + Send;

    /// As `recompute_derived`, for a memory that cites only a part of what its author
    /// read. `used` has the dependencies that the old text uses. `only_read` has the
    /// others: they can have a source that the author did not name, but most of them are
    /// about a different subject. A client that does not know the difference gets all of
    /// them in one list.
    fn recompute_from_reads(
        &self,
        context: &str,
        old_derived: &str,
        used: &[Dependency],
        only_read: &[Dependency],
    ) -> impl Future<Output = Result<RecomputedDerived, OracleError>> + Send {
        async move {
            let all = [used, only_read].concat();
            self.recompute_derived(context, old_derived, &all).await
        }
    }

    /// One run of the task with the context.
    fn execute_task(
        &self,
        context_prompt: &str,
        query: &str,
        decoding: Decoding,
    ) -> impl Future<Output = Result<TaskResult, OracleError>> + Send;

    /// Edits for the rules of a context. `rejected` has the edits of the earlier tries
    /// for the same task: a new answer must be different.
    fn curate_rules(
        &self,
        evidence: &str,
        rules: &[RuleView],
        rejected: &[RejectedEdits],
    ) -> impl Future<Output = Result<Vec<RuleEdit>, OracleError>> + Send;
}
