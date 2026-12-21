pub(super) mod history;
use std::collections::{BTreeMap, BTreeSet};

use elench_core::{
    ContextLock, EdgeKind, EvidenceGraph, GraphError, NodeId, RuleStats, leave_out_reward,
    probe_group_size, select_ucb,
};
use elench_store::cache_key;
use futures::future::try_join_all;

use super::context::{LockRequest, RuleBound};
use super::run::context_prompt;
use super::{ActiveRule, Engine, EngineError, active_rules, estimate_tokens};
use crate::oracle::{
    Decoding, RejectedEdits, RuleEdit, RuleView, System1Oracle, System2Oracle, TaskResult,
};
use crate::retrieval::CandidateRetriever;
use crate::runner::{SingleCall, TaskRunner, Trajectory};

/// One task that the playbook is measured on.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EvalTask {
    /// Routes the rules, retrieves the facts, and is the task of each run.
    pub query: String,
    /// What a good run gets to. Each step of a run is scored against it.
    pub goal: String,
    /// Text that each run gets after the query, for example the form of the answer. It
    /// does not route a rule and does not retrieve a fact. It can be empty.
    pub instructions: String,
}

impl EvalTask {
    /// The task as a run gets it.
    pub(crate) fn text(&self) -> String {
        if self.instructions.is_empty() {
            return self.query.clone();
        }
        format!("{}\n{}", self.query, self.instructions)
    }
}

/// Scores one run of a task. A benchmark compares the answer with its gold answer.
pub trait Evaluator: Send + Sync {
    /// In `[0, 1]`. The same input must always give the same score.
    fn score(&self, task: &EvalTask, result: &TaskResult) -> f64;
}

/// The leave-out probe of a group of rules.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Probe {
    /// The rules that the run did not have, sorted. Each one gets the reward.
    pub rules: Vec<NodeId>,
    /// The score of the deterministic run without the rules.
    pub v_sub: f64,
    pub reward: f64,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum EditOutcome {
    /// The curator gave no edit.
    NoEdit,
    /// The playbook with the edits scored higher, or it scored the same with a lower
    /// token cost. The edits are in the new generation.
    Accepted { v_post: f64 },
    /// The playbook with the edits is not better. The edits are dropped.
    NotBetter { v_post: f64 },
    /// An edit cannot be applied. The edits are dropped. This is not an error: the
    /// curator can try again.
    Invalid { reason: String },
    /// The gate is off (`gate_edits`): the edits are in the new generation, and no run
    /// measured them.
    // Keep new variants at the end, as for `RuleEdit`.
    Ungated,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EvolveReport {
    /// The score of the full playbook: the mean of its `eval_runs` deterministic runs.
    pub v_pre: f64,
    pub probe: Option<Probe>,
    /// The runs of the task as text. The curator gets this text.
    pub evidence: String,
    /// The edits of the last try of the curator that gave edits.
    pub edits: Vec<RuleEdit>,
    /// The result of those edits.
    pub outcome: EditOutcome,
    /// How many times the curator was asked.
    pub tries: u32,
    /// `None` if the step changed nothing: no probe and no accepted edit.
    pub generation: Option<u64>,
}

impl<S1, S2, R> Engine<S1, S2, R>
where
    S1: System1Oracle,
    S2: System2Oracle,
    R: CandidateRetriever,
{
    /// One step of rule evolution on one task.
    ///
    /// Each score that measures a playbook (`v_pre`, `v_sub`, `v_post`) comes from runs
    /// with deterministic decoding, so a difference of two scores is an effect of the
    /// rules and not of the sampling. It is the mean of `eval_runs` runs: one run, if
    /// the model gives the same run for an equal request.
    ///
    /// 1. Runs the task with the context that the engine solves for it: rules, facts and
    ///    derived memories. The score is `v_pre`.
    /// 2. Runs the task again with a context that is solved without a group of rules,
    ///    and updates the value of each rule of the group with the same reward. The
    ///    group has `max(1, floor(sqrt(M)))` of the `M` rules of the first context: the
    ///    rules with no trial, then the rules with the highest UCB.
    /// 3. If the task is not solved (`v_pre` below 1), makes `rollout_branches` sample
    ///    runs. A sample run continues after some of the first steps of the first
    ///    deterministic run, if the runner can do that. The curator gets all runs with
    ///    their steps, answers and scores. A solved task gets no sample run: no new rule
    ///    can make its score higher.
    /// 4. Gets rule edits from System 2 for the rules of the first context. It keeps them
    ///    only if the task scores higher with the context of the edited playbook, by
    ///    `min_gain` or more. Edits
    ///    that make the token cost of the playbook lower are kept also if the score is
    ///    the same and not 0. If the edits are not kept, System 2 gets them with the
    ///    reason and tries again, `curator_tries` times at most. A solved task gets
    ///    one try.
    ///
    /// The value update of step 2 is stored also when the edits are dropped.
    pub async fn evolve_rules_step(
        &mut self,
        task: &EvalTask,
        evaluator: &impl Evaluator,
        now: i64,
    ) -> Result<EvolveReport, EngineError> {
        let runner = SingleCall(&self.system2);
        let plan = self.plan_step(task, evaluator, &runner, now).await?;
        self.commit_step(plan, now)
    }

    /// `evolve_rules_step` for a task that a runner of the caller runs: an agent with
    /// tools and many model calls. System 2 makes no run. It only gives the rule edits.
    pub async fn evolve_rules_step_with(
        &mut self,
        task: &EvalTask,
        evaluator: &impl Evaluator,
        runner: &impl TaskRunner,
        now: i64,
    ) -> Result<EvolveReport, EngineError> {
        let plan = self.plan_step(task, evaluator, runner, now).await?;
        self.commit_step(plan, now)
    }

    fn commit_step(
        &mut self,
        (next, mut report): (Option<EvidenceGraph>, EvolveReport),
        now: i64,
    ) -> Result<EvolveReport, EngineError> {
        if let Some(graph) = next {
            report.generation = Some(self.commit(graph, now)?);
        }
        Ok(report)
    }

    /// The step with no write: the report, and the graph to commit if the step changed
    /// it.
    async fn plan_step(
        &self,
        task: &EvalTask,
        evaluator: &impl Evaluator,
        runner: &impl TaskRunner,
        now: i64,
    ) -> Result<(Option<EvidenceGraph>, EvolveReport), EngineError> {
        if self.config.rollout_branches == 0 {
            return Err(EngineError::NoBranches);
        }
        if self.config.eval_runs == 0 {
            return Err(EngineError::NoEvalRuns);
        }
        let (lock, context) = self.task_context(&self.graph, task, &[], now).await?;
        let (seeds, seed_scores) = self.measure(runner, &context, task, evaluator).await?;
        let v_pre = mean(&seed_scores);

        let mut next = self.graph.clone();
        let probe = self
            .probe(&mut next, &lock, task, evaluator, runner, v_pre, now)
            .await?;

        let measured = seeds.len();
        let mut runs: Vec<TaskResult> = seeds.iter().map(Trajectory::result).collect();
        let mut scores = seed_scores;
        if v_pre < 1.0 {
            let samples = self.rollouts(runner, &context, task, &seeds[0]).await?;
            let samples: Vec<TaskResult> = samples.iter().map(Trajectory::result).collect();
            scores.extend(evaluate(evaluator, task, &samples)?);
            runs.extend(samples);
        }
        let evidence = self.evidence(task, &runs, &scores, measured).await?;

        // The curator gets only the rules of the context. The runs give no evidence about
        // a rule that was not in it, so an edit of such a rule is not permitted.
        let views = rule_views(&active_rules(&next), &lock, self.config.ucb_beta);
        // A solved task can only get a shorter playbook: one try is sufficient.
        let max_tries = if v_pre < 1.0 {
            self.config.curator_tries
        } else {
            self.config.curator_tries.min(1)
        };
        let (mut edits, mut outcome, mut tries) = (Vec::new(), EditOutcome::NoEdit, 0);
        let mut rejected: Vec<RejectedEdits> = Vec::new();
        while tries < max_tries {
            let proposed = self
                .system2
                .curate_rules(&evidence, &views, &rejected)
                .await?;
            tries += 1;
            // No edit, or the edits of an earlier try: the curator has no new idea.
            if proposed.is_empty() || rejected.iter().any(|earlier| earlier.edits == proposed) {
                break;
            }
            edits = proposed;
            let (judged, accepted) = self
                .judge_edits(&next, &edits, &lock, task, evaluator, runner, v_pre, now)
                .await?;
            if let Some(log) = &self.history {
                log.lock()
                    .expect("rule history")
                    .judgments
                    .push((edits.clone(), judged.clone()));
            }
            outcome = judged;
            let reason = match (&outcome, accepted) {
                (_, Some(graph)) => {
                    next = graph;
                    break;
                }
                (EditOutcome::Invalid { reason }, None) => reason.clone(),
                (EditOutcome::NotBetter { v_post }, None) => {
                    not_better(*v_post, v_pre, self.config.min_gain)
                }
                _ => unreachable!("edits that are not accepted are invalid or not better"),
            };
            rejected.push(RejectedEdits {
                edits: edits.clone(),
                reason,
            });
        }

        let kept = matches!(outcome, EditOutcome::Accepted { .. } | EditOutcome::Ungated);
        let changed = probe.is_some() || kept;
        let report = EvolveReport {
            v_pre,
            probe,
            evidence,
            edits,
            outcome,
            tries,
            generation: None,
        };
        Ok((changed.then_some(next), report))
    }

    /// The leave-out probe of a group of the rules of the context. Each rule of the group
    /// gets the reward in `next`.
    #[allow(clippy::too_many_arguments, reason = "the state of one evolution step")]
    async fn probe(
        &self,
        next: &mut EvidenceGraph,
        lock: &ContextLock,
        task: &EvalTask,
        evaluator: &impl Evaluator,
        runner: &impl TaskRunner,
        v_pre: f64,
        now: i64,
    ) -> Result<Option<Probe>, EngineError> {
        // A rule that is not in the context has no effect on the runs, so a probe of it
        // would only record the neutral reward. The trials are those of all active
        // rules, as for the weights of a context.
        let active = active_rules(&self.graph);
        let total_trials: u32 = active.iter().map(|rule| rule.stats.trials).sum();
        let pool: BTreeMap<NodeId, RuleStats> = active
            .iter()
            .filter(|rule| lock.active_nodes.contains(&rule.id))
            .map(|rule| (rule.id, rule.stats))
            .collect();
        let group_size = if self.config.probe_rules {
            probe_group_size(pool.len())
        } else {
            0
        };
        let group = select_ucb(&pool, total_trials, self.config.ucb_beta, group_size);
        if group.is_empty() {
            return Ok(None);
        }
        let (_, without) = self.task_context(&self.graph, task, &group, now).await?;
        let (_, scores) = self.measure(runner, &without, task, evaluator).await?;
        let v_sub = mean(&scores);
        let reward = leave_out_reward(v_pre, v_sub);
        for &rule in &group {
            next.record_reward(rule, reward, self.config.estimator)?;
        }
        Ok(Some(Probe {
            rules: group,
            v_sub,
            reward,
        }))
    }

    /// Applies the edits to a copy of the graph and measures the task with it. The
    /// second value is the graph with the edits, if they are accepted.
    #[allow(clippy::too_many_arguments, reason = "the state of one evolution step")]
    async fn judge_edits(
        &self,
        graph: &EvidenceGraph,
        edits: &[RuleEdit],
        lock: &ContextLock,
        task: &EvalTask,
        evaluator: &impl Evaluator,
        runner: &impl TaskRunner,
        v_pre: f64,
        now: i64,
    ) -> Result<(EditOutcome, Option<EvidenceGraph>), EngineError> {
        let (mut candidate, new_rules) = match apply_edits(graph, edits, lock) {
            Ok(applied) => applied,
            Err(reason) => return Ok((EditOutcome::Invalid { reason }, None)),
        };
        if !self.config.gate_edits {
            return Ok((EditOutcome::Ungated, Some(candidate)));
        }
        let (_, edited) = self.task_context(&candidate, task, &[], now).await?;
        let (_, scores) = self.measure(runner, &edited, task, evaluator).await?;
        let v_post = mean(&scores);
        let better = v_post > v_pre && v_post - v_pre >= self.config.min_gain;
        // An edit that makes the playbook cost fewer tokens is kept also on an equal
        // score: it removes a rule that does not help. A score of 0 is no evidence for
        // that, because each run failed.
        let cheaper = rule_tokens(&candidate) < rule_tokens(graph);
        if !(better || (cheaper && v_post >= v_pre && v_post > 0.0)) {
            return Ok((EditOutcome::NotBetter { v_post }, None));
        }
        // A new rule starts with the gain of the edit as its first trial, as in RACE.
        // With no trial, its bounds are the neutral value, which says nothing.
        let start = leave_out_reward(v_post, v_pre);
        for rule in new_rules {
            candidate.record_reward(rule, start, self.config.estimator)?;
        }
        Ok((EditOutcome::Accepted { v_post }, Some(candidate)))
    }

    /// The lock for one task on `graph`, and the lock as the context text of a run.
    ///
    /// ponytail: a task has no state text and no token budget. The query routes the
    /// rules, and the context has no limit. Add the two fields to `EvalTask` when a
    /// benchmark must measure a context with a budget.
    async fn task_context(
        &self,
        graph: &EvidenceGraph,
        task: &EvalTask,
        without: &[NodeId],
        now: i64,
    ) -> Result<(ContextLock, String), EngineError> {
        if let Some(log) = &self.history {
            let mut selection = self
                .trace_on(
                    graph,
                    crate::selection::Request {
                        compact_state: task.query.clone(),
                        query: task.query.clone(),
                        now,
                        max_tokens: None,
                        bound: RuleBound::Upper,
                        without: without.to_vec(),
                    },
                )
                .await?;
            let mut history = log.lock().expect("rule history");
            if let crate::selection::Source::Model(model) = &mut selection.source {
                model.bm25 = history.bm25;
            }
            let lock = selection.decision.lock.clone();
            let text = String::from_utf8(selection.render.bytes.clone())
                .map_err(|_| crate::replay::invalid("invalid rule context"))?;
            history.add(selection, rule_tokens(graph))?;
            return Ok((lock, text));
        }
        let request = LockRequest {
            graph,
            compact_state: &task.query,
            query: &task.query,
            max_tokens: None,
            now,
            bound: RuleBound::Upper,
            without,
        };
        let lock = self.solve_lock(request).await?;
        let context = context_prompt(graph, &lock);
        Ok((lock, context))
    }

    /// The `eval_runs` runs that measure a playbook, at the same time, and the score of
    /// each. The first run is the one of `Decoding::Deterministic`.
    async fn measure(
        &self,
        runner: &impl TaskRunner,
        context: &str,
        task: &EvalTask,
        evaluator: &impl Evaluator,
    ) -> Result<(Vec<Trajectory>, Vec<f64>), EngineError> {
        let text = task.text();
        let runs = (0..self.config.eval_runs).map(|run| {
            let decoding = match run {
                0 => Decoding::Deterministic,
                more => Decoding::Repeat(more),
            };
            runner.run(context, &text, decoding, &[])
        });
        let runs = try_join_all(runs).await?;
        let results: Vec<TaskResult> = runs.iter().map(Trajectory::result).collect();
        let scores = evaluate(evaluator, task, &results)?;
        Ok((runs, scores))
    }

    /// Sample runs, which can go different ways. They are evidence for the curator only.
    /// Each one continues after some of the first steps of `seed`: the runs are a tree.
    async fn rollouts(
        &self,
        runner: &impl TaskRunner,
        context: &str,
        task: &EvalTask,
        seed: &Trajectory,
    ) -> Result<Vec<Trajectory>, EngineError> {
        let text = task.text();
        let runs = (0..self.config.rollout_branches).map(|branch| {
            let prefix = &seed.steps[..branch_point(&text, branch, seed.steps.len())];
            runner.run(context, &text, Decoding::Sample(branch), prefix)
        });
        Ok(try_join_all(runs).await?)
    }

    /// The runs as text for the curator: the task, the goal, and for each run its steps,
    /// its answer and its score. The first `measured` runs are the deterministic ones.
    /// Equal first steps of all runs show one time, so the place where the runs go
    /// different ways is easy to see.
    async fn evidence(
        &self,
        task: &EvalTask,
        runs: &[TaskResult],
        scores: &[f64],
        measured: usize,
    ) -> Result<String, EngineError> {
        // Each different step is scored one time, and all steps go in one request.
        let steps: BTreeSet<&str> = runs
            .iter()
            .flat_map(|run| run.steps.iter().map(String::as_str))
            .collect();
        let steps: Vec<String> = steps.into_iter().map(str::to_string).collect();
        let step_scores = self.system1.score_steps(&task.goal, &steps).await?;
        let step_score: BTreeMap<&str, f64> =
            steps.iter().map(String::as_str).zip(step_scores).collect();
        let line =
            |step: &String| format!("- {step} (step score {:.2})", step_score[step.as_str()]);

        let shared = if runs.len() > 1 {
            runs[0]
                .steps
                .iter()
                .enumerate()
                .take_while(|&(at, step)| runs.iter().all(|run| run.steps.get(at) == Some(step)))
                .count()
        } else {
            0
        };
        let mut lines = vec![
            format!("Task: {}", task.text()),
            format!("Goal: {}", task.goal),
        ];
        if mean(&scores[..measured]) >= 1.0 && self.config.gate_edits {
            lines.push(
                "The task is solved. Only an edit that makes the playbook shorter can be kept."
                    .into(),
            );
        }
        if shared > 0 {
            lines.push("Steps that all runs have:".into());
            lines.extend(runs[0].steps[..shared].iter().map(line));
        }
        for (number, (run, score)) in runs.iter().zip(scores).enumerate() {
            let kind = if number < measured {
                "deterministic"
            } else {
                "sample"
            };
            lines.push(format!(
                "Run {} ({kind}), result score {score:.2}:",
                number + 1
            ));
            lines.extend(run.steps[shared..].iter().map(line));
            lines.push(format!("Answer: {}", run.answer));
        }
        Ok(lines.join("\n"))
    }
}

/// The mean of the scores of the runs that measure one playbook.
fn mean(scores: &[f64]) -> f64 {
    // The number of runs is small, so the conversion loses nothing.
    #[allow(clippy::cast_precision_loss)]
    let count = scores.len() as f64;
    scores.iter().sum::<f64>() / count
}

/// How many of the first steps of the measured run a sample run keeps. The number comes
/// from a hash of the task and the branch, so a second step on the same task makes the
/// same tree.
fn branch_point(task: &str, branch: u32, steps: usize) -> usize {
    let key = cache_key(
        "branch-point",
        &[task.as_bytes(), &branch.to_le_bytes()].concat(),
    );
    let mut first = [0; 8];
    first.copy_from_slice(&key.as_bytes()[..8]);
    let places = u64::try_from(steps).unwrap_or(u64::MAX).saturating_add(1);
    usize::try_from(u64::from_le_bytes(first) % places).unwrap_or(steps)
}

/// The reason that the curator gets for edits that the gate did not keep.
fn not_better(v_post: f64, v_pre: f64, min_gain: f64) -> String {
    let rule = if min_gain > 0.0 {
        format!(
            "edits stay only if the score goes up by {min_gain:.2} or more, or if it is not \
             lower and the playbook is shorter"
        )
    } else {
        "edits stay only if the score goes up, or if it is the same and the playbook is shorter"
            .into()
    };
    format!(
        "the score of the task with these edits is {v_post:.2}, and it was {v_pre:.2} \
         before: {rule}"
    )
}

/// The token cost of all active rules.
fn rule_tokens(graph: &EvidenceGraph) -> usize {
    active_rules(graph).iter().map(|rule| rule.token_cost).sum()
}

/// The rules of the context as the curator sees them. The total of the trials is over
/// all active rules, as it is for the bandit.
fn rule_views(rules: &[ActiveRule], lock: &ContextLock, beta: f64) -> Vec<RuleView> {
    let total_trials: u32 = rules.iter().map(|rule| rule.stats.trials).sum();
    rules
        .iter()
        .filter(|rule| lock.active_nodes.contains(&rule.id))
        .map(|rule| RuleView {
            id: rule.id,
            text: rule.text.clone(),
            trials: rule.stats.trials,
            lcb: rule.stats.lcb(total_trials, beta),
        })
        .collect()
}

/// A copy of the graph with all edits and the ids of its new rules, or the reason why
/// one edit cannot be applied.
fn apply_edits(
    graph: &EvidenceGraph,
    edits: &[RuleEdit],
    lock: &ContextLock,
) -> Result<(EvidenceGraph, Vec<NodeId>), String> {
    let mut candidate = graph.clone();
    let mut new_rules = Vec::new();
    for edit in edits {
        match edit {
            RuleEdit::Add { text } => {
                new_rules.push(new_rule(&mut candidate, text)?);
            }
            RuleEdit::Replace { rule, text } => {
                let new = new_rule(&mut candidate, text)?;
                new_rules.push(new);
                must_be_in_context(&candidate, lock, *rule)?;
                candidate
                    .add_edge(new, *rule, EdgeKind::Supersedes)
                    .map_err(|error| error.to_string())?;
            }
            RuleEdit::Retire { rule } => {
                must_be_in_context(&candidate, lock, *rule)?;
                candidate
                    .retire_rule(*rule)
                    .map_err(|error| error.to_string())?;
            }
        }
    }
    Ok((candidate, new_rules))
}

fn new_rule(graph: &mut EvidenceGraph, text: &str) -> Result<NodeId, String> {
    graph
        .insert_rule(text, estimate_tokens(text))
        .map_err(|error| match error {
            GraphError::DuplicateNode(_) => {
                format!("a rule with the text `{text}` is or was in the playbook")
            }
            other => other.to_string(),
        })
}

fn must_be_in_context(
    graph: &EvidenceGraph,
    lock: &ContextLock,
    rule: NodeId,
) -> Result<(), String> {
    if !active_rules(graph).iter().any(|active| active.id == rule) {
        return Err(format!("{rule} is not an active rule"));
    }
    if !lock.active_nodes.contains(&rule) {
        return Err(format!("{rule} was not in the context of this task"));
    }
    Ok(())
}

fn score(
    evaluator: &impl Evaluator,
    task: &EvalTask,
    run: &TaskResult,
) -> Result<f64, EngineError> {
    let score = evaluator.score(task, run);
    if (0.0..=1.0).contains(&score) {
        Ok(score)
    } else {
        Err(EngineError::InvalidScore(score))
    }
}

fn evaluate(
    evaluator: &impl Evaluator,
    task: &EvalTask,
    runs: &[TaskResult],
) -> Result<Vec<f64>, EngineError> {
    runs.iter().map(|run| score(evaluator, task, run)).collect()
}
