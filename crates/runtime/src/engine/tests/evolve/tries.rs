//! The tries of the curator in one step.

use super::*;

fn add(text: &str) -> RuleEdit {
    RuleEdit::Add { text: text.into() }
}

#[tokio::test]
async fn the_curator_tries_again_after_edits_that_are_not_better() {
    // The metric rule does not help. The cite rule does.
    let system2 = playbook_decides().edit(add(METRIC)).retry(vec![add(CITE)]);
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 1)
        .await
        .unwrap();

    assert_eq!(report.tries, 2);
    assert_eq!(report.edits, [add(CITE)]);
    assert_eq!(report.outcome, EditOutcome::Accepted { v_post: 1.0 });
    // The edits of the first try are not in the graph.
    assert_eq!(active_texts(&engine), vec![CITE]);
}

#[tokio::test]
async fn the_curator_tries_again_after_an_edit_that_cannot_be_applied() {
    let unknown = RuleEdit::Retire {
        rule: NodeId::from_bytes([9; 32]),
    };
    let system2 = playbook_decides().edit(unknown).retry(vec![add(CITE)]);
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 1)
        .await
        .unwrap();

    assert_eq!(report.tries, 2);
    assert_eq!(report.outcome, EditOutcome::Accepted { v_post: 1.0 });
}

#[tokio::test]
async fn the_curator_stops_after_the_number_of_tries_of_the_config() {
    let system2 = MockSystem2::default()
        .edit(add("First idea."))
        .retry(vec![add("Second idea.")])
        .retry(vec![add("Third idea.")])
        .retry(vec![add(CITE)]);
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 1)
        .await
        .unwrap();

    // The default is three tries. The fourth idea is not asked for.
    assert_eq!(report.tries, 3);
    assert_eq!(engine.system2.calls("curate_rules"), 3);
    assert_eq!(report.edits, [add("Third idea.")]);
    assert_eq!(report.outcome, EditOutcome::NotBetter { v_post: 0.0 });
    assert!(engine.graph().is_empty());
}

#[tokio::test]
async fn the_curator_stops_when_it_gives_the_edits_of_an_earlier_try() {
    // The mock gives the same edit for each try.
    let system2 = MockSystem2::default().edit(add(METRIC));
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 1)
        .await
        .unwrap();

    assert_eq!(report.tries, 2);
    assert_eq!(report.outcome, EditOutcome::NotBetter { v_post: 0.0 });
    // One run for the first edits. The same edits are not measured again.
    assert_eq!(engine.system2.calls("execute_task"), 5);
}

#[tokio::test]
async fn a_solved_task_gets_one_try() {
    let system2 = MockSystem2::default()
        .task(|_, _, _| run(&["think"], "good"))
        .edit(add(METRIC))
        .retry(vec![add(CITE)]);
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 1)
        .await
        .unwrap();

    // A new rule cannot make a solved task better, and it makes the playbook longer.
    assert_eq!(report.tries, 1);
    assert_eq!(report.outcome, EditOutcome::NotBetter { v_post: 1.0 });
}

#[tokio::test]
async fn with_no_try_a_step_only_values_the_rules() {
    let config = EngineConfig {
        curator_tries: 0,
        ..EngineConfig::default()
    };
    let system2 = playbook_decides().edit(add(METRIC));
    let (_dir, mut engine) = engine_with(MockSystem1::default(), system2, config);
    let (cite, _) = engine.add_rule(CITE, 4, 1).unwrap();

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 2)
        .await
        .unwrap();

    assert_eq!((report.tries, &report.outcome), (0, &EditOutcome::NoEdit));
    assert_eq!(engine.system2.calls("curate_rules"), 0);
    assert_eq!(engine.graph().rule_stats()[&cite].trials, 1);
}

#[tokio::test]
async fn with_no_gate_and_no_probe_each_edit_stays_and_no_rule_gets_a_value() {
    let config = EngineConfig {
        gate_edits: false,
        probe_rules: false,
        ..EngineConfig::default()
    };
    // The metric rule does not make the task better. With the gate, it is dropped.
    let system2 = playbook_decides().edit(add(METRIC));
    let (_dir, mut engine) = engine_with(MockSystem1::default(), system2, config);
    let (guess, _) = engine.add_rule(GUESS, 4, 1).unwrap();

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 2)
        .await
        .unwrap();

    assert_eq!(report.probe, None);
    assert_eq!((report.tries, &report.outcome), (1, &EditOutcome::Ungated));
    assert_eq!(report.generation, Some(2));
    assert_eq!(active_texts(&engine), vec![GUESS, METRIC]);
    // No run measured the edit: the run with the playbook and three sample runs.
    assert_eq!(engine.system2.calls("execute_task"), 4);
    let stats = engine.graph().rule_stats();
    assert_eq!(stats[&guess], RuleStats::default());
    assert_eq!(stats[&rule_id(METRIC)], RuleStats::default());
}
