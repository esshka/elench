//! How one step measures a playbook and values its rules.

use super::*;

#[tokio::test]
async fn each_score_is_one_deterministic_run_and_a_solved_task_gets_no_sample_run() {
    // Only the deterministic run is good, so a score from a sample run is 0.
    let system2 = MockSystem2::default().task(|_, _, decoding| {
        let good = decoding == Decoding::Deterministic;
        run(&["think"], if good { "good" } else { "bad" })
    });
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);
    engine.add_rule(METRIC, 4, 1).unwrap();

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 2)
        .await
        .unwrap();

    assert_eq!(report.v_pre.to_bits(), 1.0_f64.to_bits());
    assert_eq!(report.probe.unwrap().v_sub.to_bits(), 1.0_f64.to_bits());
    // The run with the playbook and the run without the rule: no sample run.
    assert_eq!(engine.system2.calls("execute_task"), 2);
    // The curator can still make a solved playbook shorter.
    assert_eq!(engine.system2.calls("curate_rules"), 1);
}

#[tokio::test]
async fn a_task_that_is_not_solved_gets_the_sample_runs_for_the_curator() {
    // The deterministic run is bad, and one sample run is good.
    let system2 = MockSystem2::default().task(|_, _, decoding| {
        let good = decoding == Decoding::Sample(1);
        run(&["think"], if good { "good" } else { "bad" })
    });
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 1)
        .await
        .unwrap();

    // The good sample run does not change the score of the playbook.
    assert_eq!(report.v_pre.to_bits(), 0.0_f64.to_bits());
    assert_eq!(engine.system2.calls("execute_task"), 4);
}

/// Four rules that have no effect on a run, sorted by id.
fn four_rules(engine: &mut TestEngine) -> Vec<NodeId> {
    let texts = [CITE, GUESS, METRIC, "Use short words."];
    let ids = texts
        .iter()
        .zip(1..)
        .map(|(text, now)| engine.add_rule(text, 4, now).unwrap().0);
    sorted(ids.collect())
}

#[tokio::test]
async fn the_probe_is_a_group_with_the_square_root_of_the_rules() {
    let (_dir, mut engine) = engine(MockSystem1::default(), playbook_decides());
    let rules = four_rules(&mut engine);

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 5)
        .await
        .unwrap();

    // Two of four rules, with no trial each: the smallest ids.
    let probe = report.probe.unwrap();
    assert_eq!(probe.rules, rules[..2]);
    let stats = engine.graph().rule_stats();
    for rule in &rules[..2] {
        assert_eq!(stats[rule].trials, 1);
        assert_eq!(stats[rule].mean.to_bits(), probe.reward.to_bits());
    }
    assert!(
        rules[2..]
            .iter()
            .all(|rule| stats[rule] == RuleStats::default())
    );

    // The next step probes the two rules that have no trial.
    let next = engine
        .evolve_rules_step(&task(), &GoldAnswer, 6)
        .await
        .unwrap();
    assert_eq!(next.probe.unwrap().rules, rules[2..]);
}

#[tokio::test]
async fn the_bonus_of_a_probe_uses_the_trials_of_all_active_rules() {
    // `tried` and `fresh` are in the context. `far` is not, but it has many trials.
    let config = EngineConfig {
        ucb_beta: 0.2,
        ..EngineConfig::default()
    };
    let system1 = MockSystem1::default().route(GUESS, 0.0);
    let (_dir, mut engine) = engine_with(system1, MockSystem2::default(), config);
    let (tried, _) = engine.add_rule(METRIC, 4, 1).unwrap();
    let (fresh, _) = engine.add_rule(CITE, 4, 2).unwrap();
    let (far, _) = engine.add_rule(GUESS, 4, 3).unwrap();
    let mut graph = engine.graph().clone();
    let mut record = |rule, reward, times| {
        for _ in 0..times {
            graph
                .record_reward(rule, reward, RewardEstimator::SampleMean)
                .unwrap();
        }
    };
    record(tried, 0.6, 3);
    record(fresh, 0.4, 1);
    record(far, 0.5, 4000);
    engine.commit(graph, 4).unwrap();

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 5)
        .await
        .unwrap();

    // With the 4 trials of the two rules of the context, `tried` has the higher UCB
    // (0.75 against 0.65). With the 4004 trials of the playbook, `fresh` has it
    // (0.98 against 0.93).
    assert_eq!(report.probe.unwrap().rules, [fresh]);
}

#[tokio::test]
async fn a_new_rule_starts_with_the_gain_of_its_edit_as_one_trial() {
    let system2 = playbook_decides().edit(RuleEdit::Add { text: CITE.into() });
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 1)
        .await
        .unwrap();

    // The score went from 0 to 1: clip(0.5 + 0.5 * (1 - 0)) is 1.
    assert_eq!(report.outcome, EditOutcome::Accepted { v_post: 1.0 });
    let stats = engine.graph().rule_stats()[&rule_id(CITE)];
    assert_eq!((stats.trials, stats.mean.to_bits()), (1, 1.0_f64.to_bits()));
}
