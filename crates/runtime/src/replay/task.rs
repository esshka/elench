//! A runner sees a prepared context. A separate receipt refers to that lock.
use super::{Recorder, Result, Tool, Transcript, invalid, storage};
use crate::{
    CandidateRetriever, Decoding, EvalTask, OracleError, System1Oracle, System2Oracle, TaskResult,
    TaskRunner, Trajectory,
    selection::{self, Scope, Source},
};
use elench_core::{ContextLock, EvidenceGraph};
use serde::{Deserialize, Serialize};
use std::{future::Future, path::Path};

tokio::task_local! {pub(crate) static TOOLS: Recorder;}

/// Record a declared tool call inside a live task. Outside capture this
/// fails before invoking the closure. Replay has no action parameter.
pub async fn invoke_tool<F: Future<Output = Result<Vec<u8>>> + Send>(
    tool: &Tool,
    args: &[u8],
    action: impl FnOnce() -> F + Send,
) -> Result<Vec<u8>> {
    let rec = TOOLS
        .try_with(Clone::clone)
        .map_err(|_| invalid("no active tool capture"))?;
    rec.tool(tool, args, action).await
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) enum Boundary {
    Model(String),
    Runner(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Receipt {
    pub(crate) lock_id: String,
    pub(crate) task: EvalTask,
    pub(crate) boundary: Boundary,
    pub(crate) calls: Transcript,
    pub(crate) tools: Transcript,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Execution {
    pub id: String,
    pub lock: ContextLock,
    pub receipt: Receipt,
    pub outcome: Result<TaskResult>,
}

const FORMAT: &str = "elench.execution.v1";
impl Receipt {
    #[must_use]
    pub fn lock_id(&self) -> &str {
        &self.lock_id
    }
    #[must_use]
    pub fn observations(&self) -> &Transcript {
        &self.calls
    }
    /// Only declared calls are observable. Other runner internals are opaque.
    #[must_use]
    pub fn tools(&self) -> &Transcript {
        &self.tools
    }
    #[must_use]
    pub const fn opaque_runner(&self) -> bool {
        matches!(self.boundary, Boundary::Runner(_))
    }
    pub(crate) fn save(&self, root: &Path) -> Result<String> {
        storage::save(&root.join("receipt"), FORMAT, self)
    }

    /// Reproduce the exact task boundary. A recorded failure stays an
    /// outcome. A damaged or incomplete recording fails the replay itself.
    pub async fn replay(root: impl AsRef<Path>, expected: &str) -> Result<Execution> {
        let root = root.as_ref();
        let receipt: Self = storage::open(&root.join("receipt"), FORMAT, expected)?;
        let bundle = selection::open(root.join("lock"), Some(&receipt.lock_id))
            .map_err(|e| invalid(e.to_string()))?;
        if bundle.decision_only()
            || receipt.calls.owner() != "task"
            || receipt.tools.owner() != "task/runner"
        {
            return Err(invalid("wrong task boundary"));
        }
        receipt.tools.validate()?;
        let selection = bundle.selection();
        let Source::Model(model) = &selection.source else {
            return Err(invalid("expected model context"));
        };
        let graph = EvidenceGraph::restore(&selection.graph).map_err(|e| invalid(e.to_string()))?;
        let replay = receipt.calls.replay()?;
        let source = replay.adapter(&model.router);
        let texts = model
            .ranking
            .rules
            .iter()
            .map(|id| {
                graph
                    .get(*id)
                    .map(|n| n.text.clone())
                    .ok_or_else(|| invalid("missing rule"))
            })
            .collect::<Result<Vec<_>>>()?;
        if model.request.query != receipt.task.query
            || model.request.compact_state != receipt.task.query
            || source.route_rules(&receipt.task.query, &texts).await? != model.ranking.routes
            || source
                .top_k(&graph, &receipt.task.query, model.policy.context_top_k)
                .await?
                != model.ranking.hits
        {
            return Err(invalid("task context mismatch"));
        }
        let bytes = bundle
            .rebuild(Scope::Decision)
            .map_err(|e| invalid(e.to_string()))?;
        let context = std::str::from_utf8(&bytes).map_err(|_| invalid("invalid context"))?;
        let text = receipt.task.text();
        let decoding = Decoding::Deterministic;
        let outcome = match &receipt.boundary {
            Boundary::Model(version) => {
                replay
                    .adapter(version)
                    .execute_task(context, &text, decoding)
                    .await
            }
            Boundary::Runner(version) => replay
                .adapter(version)
                .run(context, &text, decoding, &[])
                .await
                .as_ref()
                .map(Trajectory::result)
                .map_err(OracleError::clone),
        };
        replay.finish()?;
        Ok(Execution {
            id: expected.to_owned(),
            lock: selection.decision.lock.clone(),
            receipt,
            outcome,
        })
    }
}

impl Execution {
    /// Keep recorded provider errors private. A recorded failure is distinct
    /// from a damaged package or a successful task.
    #[must_use]
    pub fn report(&self) -> serde_json::Value {
        serde_json::json!({"id":self.id,"lock":self.receipt.lock_id(),
            "status":if self.outcome.is_ok() {"pass"} else {"recorded_failure"},
            "result":self.outcome.as_ref().ok(),
            "calls":self.receipt.observations().events().len(),
            "tools":self.receipt.tools().events().len(),"opaque_runner":self.receipt.opaque_runner()})
    }

    #[must_use]
    pub fn diff(&self, after: &Self) -> serde_json::Value {
        serde_json::json!({"before":self.id,"after":after.id,
            "lock_changed":self.receipt.lock_id()!=after.receipt.lock_id(),
            "task_changed":self.receipt.task!=after.receipt.task,
            "boundary_changed":self.receipt.boundary!=after.receipt.boundary,
            "observations_changed":self.receipt.observations()!=after.receipt.observations(),
            "tools_changed":self.receipt.tools()!=after.receipt.tools(),
            "outcome_changed":self.outcome!=after.outcome})
    }
}
