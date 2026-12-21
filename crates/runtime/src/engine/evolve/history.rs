//! Preserve a rule plan without committing it. Replay uses a fresh scratch store.
use super::{
    EditOutcome, Engine, EngineError, EvalTask, Evaluator, EvolveReport, RuleEdit, SingleCall,
    TaskResult, TaskRunner,
};
use crate::{
    Bm25Retriever, CandidateRetriever, EngineConfig, System1Oracle, System2Oracle,
    replay::{Recorder, Transcript, encode, invalid, storage},
    selection::Selection,
};
use elench_core::{EvidenceGraph, GraphSnapshot};
use elench_store::Store;
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

type Result<T> = std::result::Result<T, EngineError>;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuleVersions {
    pub task: String,
    pub evaluator: String,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct Trial {
    pub lock_id: String,
    pub token_cost: usize,
    pub selection: Selection,
}

#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
pub(crate) struct History {
    pub(super) bm25: Option<Bm25Retriever>,
    trials: Vec<Trial>,
    pub(super) judgments: Vec<(Vec<RuleEdit>, EditOutcome)>,
}

impl History {
    pub(super) fn add(&mut self, selection: Selection, token_cost: usize) -> Result<()> {
        let lock_id = selection
            .model_lock_id()
            .map_err(|e| invalid(e.to_string()))?;
        self.trials.push(Trial {
            lock_id,
            token_cost,
            selection,
        });
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
pub struct EvolutionReceipt {
    versions: RuleVersions,
    task: EvalTask,
    config: EngineConfig,
    head: Option<u64>,
    now: i64,
    s1: String,
    s2: String,
    runner: String,
    history: History,
    scores: Vec<(TaskResult, f64)>,
    calls: Transcript,
    tools: Vec<Transcript>,
    report: EvolveReport,
    after: GraphSnapshot,
}

struct Grader<'a> {
    evaluator: &'a dyn Evaluator,
    scores: Mutex<Vec<(TaskResult, f64)>>,
}
impl Evaluator for Grader<'_> {
    fn score(&self, task: &EvalTask, result: &TaskResult) -> f64 {
        let value = self.evaluator.score(task, result);
        self.scores
            .lock()
            .expect("scores")
            .push((result.clone(), value));
        value
    }
}

impl<S1: System1Oracle, S2: System2Oracle, R: CandidateRetriever> Engine<S1, S2, R> {
    /// Run the production planner without a commit. The source may have a live cache.
    pub async fn record_rule_step(
        &self,
        task: &EvalTask,
        versions: RuleVersions,
        evaluator: &impl Evaluator,
        now: i64,
    ) -> Result<EvolutionReceipt> {
        self.record_rule_step_with(task, versions, evaluator, &SingleCall(&self.system2), now)
            .await
    }

    pub async fn record_rule_step_with(
        &self,
        task: &EvalTask,
        versions: RuleVersions,
        evaluator: &impl Evaluator,
        runner: &impl TaskRunner,
        now: i64,
    ) -> Result<EvolutionReceipt> {
        if versions.task.is_empty() || versions.evaluator.is_empty() {
            return Err(invalid("missing rule version").into());
        }
        if self.store.head_generation()? != self.head {
            return Err(elench_store::StoreError::StaleRevision.into());
        }
        let rec = Recorder::new("evolution");
        let mut observed = self.observed(&rec);
        observed.history = Some(Box::new(Mutex::new(History {
            bm25: self.retriever.bm25_policy(),
            ..History::default()
        })));
        let grader = Grader {
            evaluator,
            scores: Mutex::default(),
        };
        let branches = Branches {
            runner,
            logs: Mutex::default(),
        };
        let (graph, report) = observed
            .plan_step(task, &grader, &rec.wrap(&branches), now)
            .await?;
        let history = observed
            .history
            .take()
            .expect("history")
            .into_inner()
            .expect("history");
        Ok(EvolutionReceipt {
            versions,
            task: task.clone(),
            config: self.config.clone(),
            head: self.head,
            now,
            s1: self.system1.version().into(),
            s2: self.system2.version().into(),
            runner: runner.version().into(),
            calls: rec.finish()?,
            tools: branches
                .logs
                .into_inner()
                .expect("branches")
                .into_iter()
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| invalid("missing runner branch"))?,
            history,
            report,
            scores: grader.scores.into_inner().expect("scores"),
            after: graph.as_ref().unwrap_or(&self.graph).snapshot(),
        })
    }
}

const FORMAT: &str = "elench.rules.v1";

impl EvolutionReceipt {
    pub fn save(&self, path: impl AsRef<Path>) -> Result<String> {
        Ok(storage::save(path.as_ref(), FORMAT, self)?)
    }
    pub fn open(path: impl AsRef<Path>, id: &str) -> Result<Self> {
        Ok(storage::open(path.as_ref(), FORMAT, id)?)
    }
    #[must_use]
    pub fn trials(&self) -> &[Trial] {
        &self.history.trials
    }
    #[must_use]
    pub fn observations(&self) -> &Transcript {
        &self.calls
    }
    #[must_use]
    pub fn tools(&self) -> &[Transcript] {
        &self.tools
    }
    #[must_use]
    pub fn judgments(&self) -> &[(Vec<RuleEdit>, EditOutcome)] {
        &self.history.judgments
    }
    #[must_use]
    pub fn report(&self) -> &EvolveReport {
        &self.report
    }
    #[must_use]
    pub fn after(&self) -> &GraphSnapshot {
        &self.after
    }

    /// Replay uses the recorded evaluator results in their original order.
    pub async fn replay(&self) -> Result<EvolveReport> {
        struct Frozen<'a>(Mutex<std::slice::Iter<'a, (TaskResult, f64)>>);
        impl Evaluator for Frozen<'_> {
            fn score(&self, _: &EvalTask, result: &TaskResult) -> f64 {
                match self.0.lock().expect("scores").next() {
                    Some((run, s)) if run == result => *s,
                    _ => f64::NAN,
                }
            }
        }
        self.replay_with(&self.versions, &Frozen(Mutex::new(self.scores.iter())))
            .await
    }

    /// Optionally compare a trusted deterministic evaluator with all saved scores.
    pub async fn replay_with(
        &self,
        versions: &RuleVersions,
        evaluator: &impl Evaluator,
    ) -> Result<EvolveReport> {
        if versions != &self.versions {
            return Err(invalid("rule evaluation version mismatch").into());
        }
        let source = self
            .history
            .trials
            .first()
            .ok_or_else(|| invalid("no served lock"))?;
        let count = self.calls.events().len();
        if self.config.eval_runs as usize > count || self.config.rollout_branches > 1_000_000 {
            return Err(invalid("invalid evaluation count").into());
        }
        let branches = self
            .calls
            .events()
            .iter()
            .filter(|e| e.role == crate::replay::Role::Runner)
            .count();
        if branches != self.tools.len() {
            return Err(invalid("missing runner transcript").into());
        }
        for (i, log) in self.tools.iter().enumerate() {
            if log.owner() != format!("evolution/runner/{i}") {
                return Err(invalid("wrong runner branch").into());
            }
            log.validate()?;
        }
        let replay = self.calls.replay()?;
        let dir = tempfile::tempdir().map_err(elench_store::StoreError::from)?;
        let db = Store::open(dir.path().join("scratch"))?;
        let history = History {
            bm25: self.history.bm25,
            ..History::default()
        };
        let engine = Engine {
            graph: EvidenceGraph::restore(&source.selection.graph)?,
            head: self.head,
            store: Arc::new(db),
            system1: replay.adapter(&self.s1),
            system2: replay.adapter(&self.s2),
            retriever: replay.adapter("ranked-hits-v1"),
            config: self.config.clone(),
            history: Some(Box::new(Mutex::new(history))),
        };
        let grader = Grader {
            evaluator,
            scores: Mutex::default(),
        };
        let (next, report) = engine
            .plan_step(&self.task, &grader, &replay.adapter(&self.runner), self.now)
            .await?;
        let graph = next.as_ref().unwrap_or(&engine.graph).snapshot();
        let log = engine
            .history
            .expect("history")
            .into_inner()
            .expect("history");
        replay.finish()?;
        let scores = grader.scores.into_inner().expect("scores");
        if encode(&(&log, &report, &graph, &scores))?
            != encode(&(&self.history, &self.report, &self.after, &self.scores))?
        {
            return Err(invalid("rule history mismatch").into());
        }
        Ok(report)
    }
}

struct Branches<'a, T> {
    runner: &'a T,
    logs: Mutex<Vec<Option<Transcript>>>,
}

impl<T: TaskRunner> TaskRunner for Branches<'_, T> {
    fn version(&self) -> &str {
        self.runner.version()
    }

    async fn run(
        &self,
        context: &str,
        task: &str,
        decoding: crate::Decoding,
        prefix: &[crate::RunStep],
    ) -> std::result::Result<crate::Trajectory, crate::OracleError> {
        let index = {
            let mut slots = self.logs.lock().expect("runner branches");
            let index = slots.len();
            slots.push(None);
            index
        };
        let tools = Recorder::new(&format!("evolution/runner/{index}"));
        let answer = crate::replay::task::TOOLS
            .scope(
                tools.clone(),
                self.runner.run(context, task, decoding, prefix),
            )
            .await;
        self.logs.lock().expect("runner branches")[index] = Some(tools.finish()?);
        answer
    }
}
