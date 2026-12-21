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
