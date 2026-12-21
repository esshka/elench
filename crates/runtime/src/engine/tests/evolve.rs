use std::sync::Mutex;

use elench_core::{Node, RuleStats};

use super::*;
use crate::cache::Cached;
use crate::oracle::{Decoding, RuleEdit, TaskResult};

mod context;
mod evidence;
mod measure;
mod runner;
mod tries;

const CITE: &str = "Cite the source.";
const GUESS: &str = "Guess when you are not sure.";
const METRIC: &str = "Use metric units.";

/// The score is 1 for the answer `good`, and 0 for each other answer.
struct GoldAnswer;

impl Evaluator for GoldAnswer {
    fn score(&self, _task: &EvalTask, result: &TaskResult) -> f64 {
        if result.answer == "good" { 1.0 } else { 0.0 }
    }
}

fn task() -> EvalTask {
    EvalTask {
        query: "What is the capital of France?".into(),
        goal: "Give the capital with a source.".into(),
        instructions: String::new(),
    }
}

fn run(steps: &[&str], answer: &str) -> TaskResult {
    TaskResult {
        steps: steps.iter().map(ToString::to_string).collect(),
        answer: answer.into(),
    }
}

/// A run is good only if the playbook has the cite rule and does not have the guess rule.
fn playbook_decides() -> MockSystem2 {
    MockSystem2::default().task(|playbook, _, _| {
        let good = playbook.contains(CITE) && !playbook.contains(GUESS);
        run(&["think"], if good { "good" } else { "bad" })
    })
}

fn rule_id(text: &str) -> NodeId {
    Node {
        text: text.into(),
        kind: NodeKind::Rule {
            stats: RuleStats::default(),
            token_cost: 0,
            retired: false,
        },
    }
    .id()
}

fn active_texts(engine: &TestEngine) -> Vec<String> {
    let mut texts: Vec<String> = active_rules(engine.graph())
        .into_iter()
        .map(|rule| rule.text)
        .collect();
    texts.sort_unstable();
    texts
}

#[tokio::test]
async fn a_rule_that_helps_gets_a_reward_above_one_half() {
    let (_dir, mut engine) = engine(MockSystem1::default(), playbook_decides());
    let (cite, _) = engine.add_rule(CITE, 4, 1).unwrap();

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 2)
        .await
        .unwrap();

    assert!((report.v_pre - 1.0).abs() < 1e-12);
    let probe = report.probe.unwrap();
    assert_eq!(probe.rules, [cite]);
    assert!(probe.v_sub.abs() < 1e-12);
    assert!((probe.reward - 1.0).abs() < 1e-12);
    assert_eq!(report.outcome, EditOutcome::NoEdit);
    assert_eq!(report.generation, Some(2));

    let stats = engine.graph().rule_stats()[&cite];
    assert_eq!(stats.trials, 1);
    assert!((stats.mean - 1.0).abs() < 1e-12);
    assert_graph_is_the_head(&engine);
}

#[tokio::test]
async fn a_rule_that_hurts_gets_a_reward_below_one_half() {
    let system2 = MockSystem2::default().task(|playbook, _, _| {
        run(
            &["think"],
            if playbook.contains(GUESS) {
                "bad"
            } else {
                "good"
            },
        )
    });
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);
    let (guess, _) = engine.add_rule(GUESS, 4, 1).unwrap();

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 2)
        .await
        .unwrap();

    let probe = report.probe.unwrap();
    assert!(report.v_pre.abs() < 1e-12);
    assert!((probe.v_sub - 1.0).abs() < 1e-12);
    assert!(probe.reward.abs() < 1e-12);
    assert!(engine.graph().rule_stats()[&guess].mean < 0.5);
}

#[tokio::test]
async fn a_rule_with_no_effect_gets_the_neutral_reward() {
    let (_dir, mut engine) = engine(MockSystem1::default(), MockSystem2::default());
    engine.add_rule(METRIC, 4, 1).unwrap();

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 2)
        .await
        .unwrap();

    assert_eq!(report.probe.unwrap().reward.to_bits(), 0.5_f64.to_bits());
}

#[tokio::test]
async fn only_the_probed_rule_changes() {
    let (_dir, mut engine) = engine(MockSystem1::default(), playbook_decides());
    let (cite, _) = engine.add_rule(CITE, 4, 1).unwrap();
    let (metric, _) = engine.add_rule(METRIC, 4, 2).unwrap();

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 3)
        .await
        .unwrap();

    // With no trials, all rules have the same UCB. The smallest id is the probe.
    let probed = report.probe.unwrap().rules[0];
    let other = if probed == cite { metric } else { cite };
    assert_eq!(probed, cite.min(metric));
    assert_eq!(engine.graph().rule_stats()[&probed].trials, 1);
    assert_eq!(engine.graph().rule_stats()[&other], RuleStats::default());
}

#[tokio::test]
async fn an_edit_that_makes_the_score_higher_is_accepted() {
    let system2 = playbook_decides().edit(RuleEdit::Add { text: CITE.into() });
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 1)
        .await
        .unwrap();

    assert!(report.v_pre.abs() < 1e-12);
    assert_eq!(report.probe, None);
    assert_eq!(report.outcome, EditOutcome::Accepted { v_post: 1.0 });
    assert_eq!(report.generation, Some(1));
    assert_eq!(active_texts(&engine), vec![CITE]);
    assert_eq!(head(&engine), Some(1));
    assert_graph_is_the_head(&engine);
}

#[tokio::test]
async fn an_edit_that_does_not_make_the_score_higher_is_dropped() {
    let system2 = MockSystem2::default().edit(RuleEdit::Add {
        text: METRIC.into(),
    });
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 1)
        .await
        .unwrap();

    assert_eq!(report.outcome, EditOutcome::NotBetter { v_post: 0.0 });
    // No probe and no accepted edit: nothing is written.
    assert_eq!(report.generation, None);
    assert!(engine.graph().is_empty());
    assert_eq!(head(&engine), None);
}

#[tokio::test]
async fn a_dropped_edit_keeps_the_reward_of_the_probe() {
    let system2 = MockSystem2::default().edit(RuleEdit::Add {
        text: "One more rule.".into(),
    });
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);
    let (metric, _) = engine.add_rule(METRIC, 4, 1).unwrap();

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 2)
        .await
        .unwrap();

    assert!(matches!(report.outcome, EditOutcome::NotBetter { .. }));
    assert_eq!(report.generation, Some(2));
    assert_eq!(active_texts(&engine), vec![METRIC]);
    assert_eq!(engine.graph().rule_stats()[&metric].trials, 1);
    assert_graph_is_the_head(&engine);
}

#[tokio::test]
async fn a_replace_edit_supersedes_the_old_rule() {
    let system2 = playbook_decides().edit(RuleEdit::Replace {
        rule: rule_id(GUESS),
        text: CITE.into(),
    });
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);
    let (guess, _) = engine.add_rule(GUESS, 4, 1).unwrap();

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 2)
        .await
        .unwrap();

    assert_eq!(report.outcome, EditOutcome::Accepted { v_post: 1.0 });
    assert_eq!(engine.graph().is_superseded(guess), Ok(true));
    assert_eq!(active_texts(&engine), vec![CITE]);

    // The curator gives the same edit again. The rule is not active now, so the edit
    // cannot be applied. This is a result, not an error.
    let again = engine
        .evolve_rules_step(&task(), &GoldAnswer, 3)
        .await
        .unwrap();
    assert!(matches!(again.outcome, EditOutcome::Invalid { .. }));
    assert_eq!(active_texts(&engine), vec![CITE]);
}

#[tokio::test]
async fn an_edit_for_an_unknown_rule_is_dropped_with_a_reason() {
    let system2 = MockSystem2::default().edit(RuleEdit::Replace {
        rule: NodeId::from_bytes([9; 32]),
        text: CITE.into(),
    });
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);
    let (metric, _) = engine.add_rule(METRIC, 4, 1).unwrap();

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 2)
        .await
        .unwrap();

    assert!(matches!(report.outcome, EditOutcome::Invalid { .. }));
    assert_eq!(active_texts(&engine), vec![METRIC]);
    // The probe is stored.
    assert_eq!(engine.graph().rule_stats()[&metric].trials, 1);
}

#[tokio::test]
async fn an_add_edit_with_the_text_of_an_active_rule_is_dropped() {
    let system2 = MockSystem2::default().edit(RuleEdit::Add {
        text: METRIC.into(),
    });
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);
    engine.add_rule(METRIC, 4, 1).unwrap();

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 2)
        .await
        .unwrap();

    assert!(matches!(report.outcome, EditOutcome::Invalid { .. }));
    assert_eq!(active_texts(&engine), vec![METRIC]);
}

fn is_retired(engine: &TestEngine, rule: NodeId) -> bool {
    matches!(
        engine.graph().get(rule).unwrap().kind,
        NodeKind::Rule { retired: true, .. }
    )
}

#[tokio::test]
async fn a_retire_edit_that_makes_the_score_higher_is_accepted() {
    let system2 = playbook_decides().edit(RuleEdit::Retire {
        rule: rule_id(GUESS),
    });
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);
    let (cite, _) = engine.add_rule(CITE, 4, 1).unwrap();
    let (guess, _) = engine.add_rule(GUESS, 4, 2).unwrap();

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 3)
        .await
        .unwrap();

    assert!(report.v_pre.abs() < 1e-12);
    assert_eq!(report.outcome, EditOutcome::Accepted { v_post: 1.0 });
    assert!(is_retired(&engine, guess));
    assert_eq!(active_texts(&engine), vec![CITE]);
    assert_graph_is_the_head(&engine);

    // The retired rule is not probed, and the same edit cannot be applied again.
    let again = engine
        .evolve_rules_step(&task(), &GoldAnswer, 4)
        .await
        .unwrap();
    assert_eq!(again.probe.unwrap().rules, [cite]);
    assert!(matches!(again.outcome, EditOutcome::Invalid { .. }));
}

#[tokio::test]
async fn a_retire_edit_with_an_equal_score_is_accepted() {
    // The metric rule has no effect on the runs, so the playbook is cheaper without it.
    let system2 = playbook_decides().edit(RuleEdit::Retire {
        rule: rule_id(METRIC),
    });
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);
    engine.add_rule(CITE, 4, 1).unwrap();
    let (metric, _) = engine.add_rule(METRIC, 4, 2).unwrap();

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 3)
        .await
        .unwrap();

    assert!((report.v_pre - 1.0).abs() < 1e-12);
    assert_eq!(report.outcome, EditOutcome::Accepted { v_post: 1.0 });
    assert!(is_retired(&engine, metric));
    assert_eq!(active_texts(&engine), vec![CITE]);
}

#[tokio::test]
async fn a_cheaper_playbook_with_a_score_of_zero_is_not_kept() {
    // Each run fails with and without the rule. That is no evidence against the rule.
    let system2 = MockSystem2::default().edit(RuleEdit::Retire {
        rule: rule_id(METRIC),
    });
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);
    let (metric, _) = engine.add_rule(METRIC, 4, 1).unwrap();

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 2)
        .await
        .unwrap();

    assert_eq!(report.outcome, EditOutcome::NotBetter { v_post: 0.0 });
    assert!(!is_retired(&engine, metric));
}

#[tokio::test]
async fn a_rule_that_was_not_in_the_context_cannot_be_edited() {
    // The metric rule is not routed for this task, so the runs say nothing about it.
    let system1 = MockSystem1::default().route(METRIC, 0.1);
    let system2 = playbook_decides().edit(RuleEdit::Retire {
        rule: rule_id(METRIC),
    });
    let (_dir, mut engine) = engine(system1, system2);
    let (cite, _) = engine.add_rule(CITE, 4, 1).unwrap();
    let (metric, _) = engine.add_rule(METRIC, 4, 2).unwrap();

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 3)
        .await
        .unwrap();

    assert!(
        matches!(&report.outcome, EditOutcome::Invalid { reason } if reason.contains("context"))
    );
    assert!(!is_retired(&engine, metric));
    // The curator got only the rule of the context.
    assert_eq!(engine.system2.curated(), vec![vec![cite]]);
}

#[tokio::test]
async fn a_retire_edit_that_makes_the_score_lower_is_dropped() {
    let system2 = playbook_decides().edit(RuleEdit::Retire {
        rule: rule_id(CITE),
    });
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);
    let (cite, _) = engine.add_rule(CITE, 4, 1).unwrap();

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 2)
        .await
        .unwrap();

    assert_eq!(report.outcome, EditOutcome::NotBetter { v_post: 0.0 });
    assert!(!is_retired(&engine, cite));
}

#[tokio::test]
async fn a_shorter_rule_with_an_equal_score_replaces_the_old_rule() {
    let short = "Cite.";
    let replace = |text: &str| RuleEdit::Replace {
        rule: rule_id(METRIC),
        text: text.into(),
    };
    let always_good = || MockSystem2::default().task(|_, _, _| run(&["think"], "good"));
    let (_dir, mut engine) = engine(MockSystem1::default(), always_good().edit(replace(short)));
    engine.add_rule(METRIC, 4, 1).unwrap();
    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 2)
        .await
        .unwrap();
    assert!(matches!(report.outcome, EditOutcome::Accepted { .. }));
    assert_eq!(active_texts(&engine), vec![short]);

    // A longer text with an equal score is not kept.
    let long = "Use metric units for each distance, each mass and each temperature.";
    let config = EngineConfig::default();
    let system2 = always_good().edit(replace(long));
    let (_dir, mut engine) = engine_with(MockSystem1::default(), system2, config);
    engine.add_rule(METRIC, 4, 1).unwrap();
    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 2)
        .await
        .unwrap();
    assert!(matches!(report.outcome, EditOutcome::NotBetter { .. }));
    assert_eq!(active_texts(&engine), vec![METRIC]);
}

#[tokio::test]
async fn a_second_equal_step_reads_the_runs_from_the_cache() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path().join("elench.redb")).unwrap());
    let mut engine = Engine::open(
        Arc::clone(&store),
        MockSystem1::default(),
        Cached::new(MockSystem2::default(), store),
        Bm25Retriever::default(),
        EngineConfig::default(),
    )
    .unwrap();

    let first = engine
        .evolve_rules_step(&task(), &GoldAnswer, 1)
        .await
        .unwrap();
    // One deterministic run, and three sample runs because the task is not solved.
    assert_eq!(engine.system2.inner().calls("execute_task"), 4);

    let second = engine
        .evolve_rules_step(&task(), &GoldAnswer, 2)
        .await
        .unwrap();
    assert_eq!(engine.system2.inner().calls("execute_task"), 4);
    assert_eq!(first, second);
}

#[tokio::test]
async fn a_step_with_no_branch_is_an_error() {
    let config = EngineConfig {
        rollout_branches: 0,
        ..EngineConfig::default()
    };
    let (_dir, mut engine) = engine_with(MockSystem1::default(), MockSystem2::default(), config);

    let result = engine.evolve_rules_step(&task(), &GoldAnswer, 1).await;
    assert!(matches!(result, Err(EngineError::NoBranches)));
}

#[tokio::test]
async fn a_score_outside_the_unit_interval_is_an_error() {
    struct Broken;
    impl Evaluator for Broken {
        fn score(&self, _task: &EvalTask, _result: &TaskResult) -> f64 {
            2.0
        }
    }
    let (_dir, mut engine) = engine(MockSystem1::default(), MockSystem2::default());

    let result = engine.evolve_rules_step(&task(), &Broken, 1).await;
    assert!(matches!(result, Err(EngineError::InvalidScore(score)) if score > 1.0));
}

#[tokio::test]
async fn an_oracle_error_in_the_middle_of_a_step_changes_nothing() {
    let (_dir, mut engine) = engine(MockSystem1::default(), playbook_decides());
    engine.add_rule(CITE, 4, 1).unwrap();
    let before = engine.graph().snapshot();
    // The run with the full playbook works. The run without the rule does not.
    engine.system2.fail_after(1);

    let result = engine.evolve_rules_step(&task(), &GoldAnswer, 2).await;

    assert!(matches!(result, Err(EngineError::Oracle(_))));
    assert_eq!(engine.graph().snapshot(), before);
    assert_eq!(head(&engine), Some(1));
}

#[tokio::test]
async fn a_rule_that_is_not_in_the_context_is_not_probed() {
    let system1 = MockSystem1::default().route(METRIC, 0.1);
    let (_dir, mut engine) = engine(system1, MockSystem2::default());
    let (metric, _) = engine.add_rule(METRIC, 4, 1).unwrap();

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 2)
        .await
        .unwrap();
    assert_eq!(report.probe, None);
    assert_eq!(report.generation, None);

    let (cite, _) = engine.add_rule(CITE, 4, 2).unwrap();
    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 3)
        .await
        .unwrap();
    assert_eq!(report.probe.unwrap().rules, [cite]);
    assert_eq!(engine.graph().rule_stats()[&metric], RuleStats::default());
}

#[tokio::test]
async fn e08_replay_gate_without_mutating_the_served_graph() {
    let out = tempfile::tempdir().unwrap();
    let versions = RuleVersions {
        task: "capital-1".into(),
        evaluator: "gold-1".into(),
    };
    let mut chances = vec![];
    let mut identities = vec![];
    for fixture in ["accepted", "rejected", "shorter", "ucb", "low", "high"] {
        let mut writer = playbook_decides();
        if fixture == "accepted" {
            writer = writer.edit(RuleEdit::Add { text: CITE.into() });
        }
        if fixture == "rejected" {
            writer = writer.edit(RuleEdit::Add { text: GUESS.into() });
        }
        if fixture == "shorter" {
            writer = writer.edit(RuleEdit::Retire {
                rule: rule_id(METRIC),
            });
        }
        let route = if fixture == "low" { 0.3 } else { 1. };
        let (store, mut engine) = engine_with(
            MockSystem1::default().route(CITE, route),
            writer,
            EngineConfig {
                eval_runs: 2,
                ..EngineConfig::default()
            },
        );
        if fixture != "accepted" {
            engine.add_rule(CITE, 4, 1).unwrap();
        }
        if fixture == "shorter" {
            engine.add_rule(METRIC, 6, 2).unwrap();
        }
        if fixture == "ucb" {
            let mut graph = engine.graph().clone();
            graph
                .record_reward(
                    rule_id(CITE),
                    0.75,
                    elench_core::RewardEstimator::SampleMean,
                )
                .unwrap();
            engine.commit(graph, 2).unwrap();
        }
        let original = engine.graph().snapshot();
        let record = engine
            .record_rule_step(&task(), versions.clone(), &GoldAnswer, 3)
            .await
            .unwrap();
        assert_eq!(original, engine.graph().snapshot());
        if fixture == "accepted" {
            assert_eq!(head(&engine), None);
        } else {
            assert_graph_is_the_head(&engine);
        }
        let trials = record.trials();
        let served = &trials[0];
        match fixture {
            "accepted" => assert!(matches!(
                record.report().outcome,
                EditOutcome::Accepted { .. }
            )),
            "rejected" => {
                assert!(matches!(
                    record.report().outcome,
                    EditOutcome::NotBetter { .. }
                ));
                assert_eq!(trials.len(), 3);
                assert_ne!(served.lock_id, trials[2].lock_id);
                assert!(!record.after().nodes.iter().any(|n| n.text == GUESS));
                assert!(
                    trials[2]
                        .selection
                        .graph
                        .nodes
                        .iter()
                        .any(|n| n.text == GUESS)
                );
            }
            "shorter" => {
                assert_eq!(
                    record.report().outcome,
                    EditOutcome::Accepted { v_post: 1. }
                );
                assert!(trials.last().unwrap().token_cost < served.token_cost);
            }
            "ucb" => {
                assert!(record.report().probe.is_some());
                assert_ne!(&original, record.after());
                let crate::selection::Source::Model(m) = &trials[1].selection.source else {
                    panic!()
                };
                assert_eq!(m.request.without, vec![rule_id(CITE)]);
            }
            _ => {
                chances.push(
                    served
                        .selection
                        .decision
                        .lock
                        .active_nodes
                        .contains(&rule_id(CITE)),
                );
                identities.push(served.lock_id.clone());
            }
        }
        let path = out.path().join(fixture);
        let id = record.save(&path).unwrap();
        if fixture == "accepted" {
            let mut different = versions.clone();
            different.evaluator = "gold-2".into();
            let second = engine
                .record_rule_step(&task(), different, &GoldAnswer, 3)
                .await
                .unwrap();
            assert_ne!(id, second.save(out.path().join("gold-v2")).unwrap());
        }
        for (i, trial) in trials.iter().enumerate() {
            let standalone = out.path().join(format!("{fixture}-{i}"));
            assert_eq!(
                trial.lock_id,
                trial.selection.save_model(&standalone).unwrap()
            );
        }
        assert_eq!(
            id,
            record
                .save(out.path().join(format!("{fixture}-again")))
                .unwrap()
        );
        let mut live = engine
            .evolve_rules_step(&task(), &GoldAnswer, 3)
            .await
            .unwrap();
        live.generation = None;
        assert_eq!(record.report(), &live);
        assert_eq!(record.after(), &engine.graph().snapshot());
        drop(engine);
        drop(store);
        let saved = EvolutionReceipt::open(&path, &id).unwrap();
        assert_eq!(saved.replay().await.unwrap(), live);
        assert_eq!(
            saved.replay_with(&versions, &GoldAnswer).await.unwrap(),
            live
        );
        let mut other = versions.clone();
        other.evaluator = "gold-2".into();
        assert!(saved.replay_with(&other, &GoldAnswer).await.is_err());
        println!(
            "E08 {}",
            serde_json::json!({"case":fixture,"id":id,"locks":trials.len(),"verdict":live.outcome,"calls":record.observations().events().len()})
        );
    }
    assert_eq!(chances, [false, true]);
    assert_ne!(identities[0], identities[1]);
}
