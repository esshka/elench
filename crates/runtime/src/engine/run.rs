use elench_core::{ContextLock, EvidenceGraph, NodeKind};

use super::{Engine, EngineError, EvalTask, timestamp_of};
use crate::oracle::{Decoding, System1Oracle, System2Oracle, TaskResult};
use crate::retrieval::CandidateRetriever;
use crate::runner::{SingleCall, TaskRunner};

/// One run of a task with the context that the engine serves for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskRun {
    pub lock: ContextLock,
    pub result: TaskResult,
}

impl<S1, S2, R> Engine<S1, S2, R>
where
    S1: System1Oracle,
    S2: System2Oracle,
    R: CandidateRetriever,
{
    /// Solves the context for the query of the task as `build_context_lock` does, and
    /// runs the task one time with deterministic decoding. It changes nothing. A
    /// benchmark measures a playbook with this call: the prompt is the prompt of the
    /// runs of an evolution step. The goal of the task is not used.
    pub async fn run_task(
        &self,
        task: &EvalTask,
        max_tokens: Option<usize>,
        now: i64,
    ) -> Result<TaskRun, EngineError> {
        let runner = SingleCall(&self.system2);
        self.run_task_with(task, max_tokens, now, &runner).await
    }

    /// `run_task` for a task that a runner of the caller runs.
    pub async fn run_task_with(
        &self,
        task: &EvalTask,
        max_tokens: Option<usize>,
        now: i64,
        runner: &impl TaskRunner,
    ) -> Result<TaskRun, EngineError> {
        let lock = self
            .build_context_lock(&task.query, &task.query, max_tokens, now)
            .await?;
        let context = context_prompt(&self.graph, &lock);
        let run = runner
            .run(&context, &task.text(), Decoding::Deterministic, &[])
            .await?;
        Ok(TaskRun {
            lock,
            result: run.result(),
        })
    }
}

/// The nodes of a lock as text. The rules are in id order. The facts and the conclusions
/// are in time order and then in id order, so that the model reads a history. The text
/// has no statistics: a change of a statistic must not change the text, because the text
/// is part of the cache key of each run.
pub(super) fn context_prompt(graph: &EvidenceGraph, lock: &ContextLock) -> String {
    prompt(graph, lock, None)
}

pub(crate) fn render(graph: &EvidenceGraph, lock: &ContextLock) -> crate::selection::Render {
    let mut spans = Vec::new();
    let bytes = prompt(graph, lock, Some(&mut spans)).into_bytes();
    crate::selection::Render {
        renderer: "runner-text-v1".into(),
        spans,
        bytes,
    }
}

fn prompt(
    graph: &EvidenceGraph,
    lock: &ContextLock,
    mut spans: Option<&mut Vec<crate::selection::Span>>,
) -> String {
    use crate::selection::{Section, Span};
    let mut sections = [
        ("Rules:", Vec::new()),
        ("Facts:", Vec::new()),
        ("Conclusions:", Vec::new()),
    ];
    for &id in &lock.active_nodes {
        let node = graph.get(id).expect("a node of the lock");
        let section = match node.kind {
            NodeKind::Rule { .. } => 0,
            NodeKind::SourceFact { .. } => 1,
            NodeKind::DerivedMemory { .. } => 2,
        };
        // A rule has no time, so the rules stay in id order.
        let line = (timestamp_of(graph, id), id, node.text.as_str());
        sections[section].1.push(line);
    }
    let mut text = String::new();
    for (i, (title, mut lines)) in sections.into_iter().enumerate() {
        if lines.is_empty() {
            continue;
        }
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(title);
        lines.sort_unstable();
        for (_, id, line) in lines {
            text.push_str("\n- ");
            let start = text.len();
            text.push_str(line);
            if let Some(log) = spans.as_deref_mut() {
                let section = match i {
                    0 => Section::Rule,
                    1 => Section::Fact,
                    _ => Section::Conclusion,
                };
                log.push(Span {
                    section,
                    id,
                    start,
                    end: text.len(),
                });
            }
        }
    }
    text
}

use crate::replay::{
    Execution, Receipt, Recorded, Recorder, invalid,
    task::{Boundary, TOOLS},
};
use std::path::Path;

impl<S1: System1Oracle, S2: System2Oracle, R: CandidateRetriever> Engine<S1, S2, R> {
    pub(super) fn observed(
        &self,
        rec: &Recorder,
    ) -> Engine<Recorded<'_, S1>, Recorded<'_, S2>, Recorded<'_, R>> {
        Engine {
            graph: self.graph.clone(),
            head: self.head,
            store: self.store.clone(),
            config: self.config.clone(),
            system1: rec.wrap(&self.system1),
            system2: rec.wrap(&self.system2),
            retriever: rec.wrap(&self.retriever),
            history: None,
        }
    }

    /// Create a new private directory. A lock without a receipt indicates
    /// incomplete execution. Never retry an external action automatically.
    pub async fn run_with_receipt(
        &self,
        task: &EvalTask,
        max_tokens: Option<usize>,
        now: i64,
        path: impl AsRef<Path>,
    ) -> Result<Execution, EngineError> {
        self.capture_run(
            task,
            max_tokens,
            now,
            path.as_ref(),
            None::<&SingleCall<'_, S2>>,
        )
        .await
    }

    /// Record the caller's trajectory and explicitly declared tool calls.
    pub async fn run_with_runner_receipt(
        &self,
        task: &EvalTask,
        max_tokens: Option<usize>,
        now: i64,
        path: impl AsRef<Path>,
        runner: &impl TaskRunner,
    ) -> Result<Execution, EngineError> {
        self.capture_run(task, max_tokens, now, path.as_ref(), Some(runner))
            .await
    }

    async fn capture_run(
        &self,
        task: &EvalTask,
        max_tokens: Option<usize>,
        now: i64,
        path: &Path,
        runner: Option<&impl TaskRunner>,
    ) -> Result<Execution, EngineError> {
        let rec = Recorder::new("task");
        let observed = self.observed(&rec);
        let selection = observed
            .trace_context(crate::selection::Request {
                compact_state: task.query.clone(),
                query: task.query.clone(),
                now,
                max_tokens,
                bound: crate::selection::RuleBound::Lower,
                without: vec![],
            })
            .await?;
        std::fs::create_dir(path).map_err(elench_store::StoreError::from)?;
        let lock_id = selection
            .save_model(path.join("lock"))
            .map_err(|e| invalid(e.to_string()))?;
        let context =
            std::str::from_utf8(&selection.render.bytes).map_err(|_| invalid("invalid context"))?;
        let text = task.text();
        let tools = Recorder::new("task/runner");
        let (boundary, outcome) = if let Some(runner) = runner {
            let version = runner.version().to_owned();
            let run = TOOLS
                .scope(
                    tools.clone(),
                    rec.wrap(runner)
                        .run(context, &text, Decoding::Deterministic, &[]),
                )
                .await;
            (Boundary::Runner(version), run.map(|v| v.result()))
        } else {
            let version = self.system2.version().to_owned();
            (
                Boundary::Model(version),
                observed
                    .system2
                    .execute_task(context, &text, Decoding::Deterministic)
                    .await,
            )
        };
        let receipt = Receipt {
            lock_id,
            task: task.clone(),
            boundary,
            calls: rec.finish()?,
            tools: tools.finish()?,
        };
        let id = receipt.save(path)?;
        Ok(Execution {
            id,
            lock: selection.decision.lock,
            receipt,
            outcome,
        })
    }
}
