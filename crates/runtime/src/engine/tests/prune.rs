use elench_core::RewardEstimator::SampleMean;

use super::*;
use crate::oracle::TaskResult;

const CITE: &str = "Cite the source.";
const GUESS: &str = "Guess when you are not sure.";
const METRIC: &str = "Use metric units.";

/// A rule with `trials` trials that each gave `reward`.
fn rule(engine: &mut TestEngine, text: &str, reward: f64, trials: u32, now: i64) -> NodeId {
    let (id, _) = engine.add_rule(text, 4, now).unwrap();
    for _ in 0..trials {
        engine.graph.record_reward(id, reward, SampleMean).unwrap();
    }
    id
}

fn is_retired(engine: &TestEngine, rule: NodeId) -> bool {
    matches!(
        engine.graph().get(rule).unwrap().kind,
        NodeKind::Rule { retired: true, .. }
    )
}

#[test]
fn the_rules_with_the_lowest_lcb_are_retired() {
    let (_dir, mut engine) = engine(MockSystem1::default(), MockSystem2::default());
    let good = rule(&mut engine, CITE, 1.0, 5, 1);
    let neutral = rule(&mut engine, METRIC, 0.5, 5, 2);
    let harmful = rule(&mut engine, GUESS, 0.0, 5, 3);
    let new = rule(&mut engine, "A rule with no trial.", 0.0, 0, 4);

    let report = engine.retire_lowest_lcb_rules(1, 3, 5).unwrap();
    assert_eq!(report.retired, vec![harmful]);
    assert_eq!(report.generation, Some(5));
    assert_graph_is_the_head(&engine);

    // The other rules stay, also with a high limit: no trial, a neutral mean, a good mean.
    let report = engine.retire_lowest_lcb_rules(10, 3, 6).unwrap();
    assert!(report.retired.is_empty());
    assert_eq!(report.generation, None);
    assert_eq!(head(&engine), Some(5));
    assert!(!is_retired(&engine, good) && !is_retired(&engine, neutral));
    assert!(!is_retired(&engine, new));
}

/// The score is 1 for the answer `good`.
struct GoldAnswer;

impl Evaluator for GoldAnswer {
    fn score(&self, _task: &EvalTask, result: &TaskResult) -> f64 {
        if result.answer == "good" { 1.0 } else { 0.0 }
    }
}

// The LCB has `ucb_beta` in it. A rule that helps must stay for a low and for a high
// value, after an evolution that gives it few trials or many.
#[tokio::test]
async fn a_rule_that_helps_is_not_retired_for_a_low_and_a_high_beta() {
    for ucb_beta in [0.3, 1.0] {
        // A run is good only with the cite rule and without the guess rule.
        let system2 = MockSystem2::default().task(|context, _, _| {
            let good = context.contains(CITE) && !context.contains(GUESS);
            TaskResult {
                steps: vec!["think".into()],
                answer: if good { "good" } else { "bad" }.into(),
            }
        });
        let config = EngineConfig {
            ucb_beta,
            ..EngineConfig::default()
        };
        let (_dir, mut engine) = engine_with(MockSystem1::default(), system2, config);
        let (cite, _) = engine.add_rule(CITE, 4, 1).unwrap();
        let (metric, _) = engine.add_rule(METRIC, 4, 2).unwrap();
        let (guess, _) = engine.add_rule(GUESS, 4, 3).unwrap();
        let task = EvalTask {
            query: "What is the capital of France?".into(),
            goal: "Give the capital with a source.".into(),
            instructions: String::new(),
        };

        for now in 4..34 {
            engine
                .evolve_rules_step(&task, &GoldAnswer, now)
                .await
                .unwrap();
        }
        // While the guess rule is active, each run is bad, so the cite rule has only
        // neutral rewards. That is no evidence against it: only the guess rule goes.
        let report = engine.retire_lowest_lcb_rules(10, 1, 40).unwrap();
        assert_eq!(report.retired, vec![guess], "beta {ucb_beta}");

        // Without the harmful rule, the cite rule gets rewards above the neutral value.
        for now in 41..51 {
            engine
                .evolve_rules_step(&task, &GoldAnswer, now)
                .await
                .unwrap();
        }
        let report = engine.retire_lowest_lcb_rules(10, 1, 60).unwrap();
        assert!(report.retired.is_empty(), "beta {ucb_beta}");
        assert!(
            engine.graph().rule_stats()[&cite].mean > 0.5,
            "beta {ucb_beta}"
        );
        assert!(!is_retired(&engine, cite) && !is_retired(&engine, metric));
    }
}
