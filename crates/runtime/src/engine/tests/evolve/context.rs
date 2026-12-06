//! The text that a task run gets from the lock.

use super::*;

const CAPITAL: &str = "The capital of France is Paris.";
const VISIT: &str = "Visit Paris to see the capital of France.";

/// System 2 that puts the context of each task run into the list. Each run is `bad`.
fn records_contexts() -> (MockSystem2, Arc<Mutex<Vec<String>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let system2 = MockSystem2::default().task(move |context, _, _| {
        log.lock().unwrap().push(context.to_string());
        run(&["think"], "bad")
    });
    (system2, seen)
}

#[tokio::test]
async fn a_task_run_gets_the_rules_the_facts_and_the_conclusions_of_the_lock() {
    let (system2, seen) = records_contexts();
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);
    let capital = engine
        .ingest_fact(CAPITAL, "atlas", 1, 1.0, 1)
        .await
        .unwrap();
    engine.add_derived(VISIT, &[capital.id], 2, 2).unwrap();
    engine.add_rule(CITE, 4, 3).unwrap();

    engine
        .evolve_rules_step(&task(), &GoldAnswer, 4)
        .await
        .unwrap();

    let memory = format!("Facts:\n- {CAPITAL}\n\nConclusions:\n- {VISIT}");
    let with_rule = format!("Rules:\n- {CITE}\n\n{memory}");
    // The run that measures the playbook, the run without the probed rule, and then
    // three sample runs, because the task is not solved.
    let expected = [vec![with_rule.clone()], vec![memory], vec![with_rule; 3]].concat();
    assert_eq!(*seen.lock().unwrap(), expected);
}

#[tokio::test]
async fn the_runs_after_an_edit_get_the_new_rule_and_the_facts() {
    let (system2, seen) = records_contexts();
    let system2 = system2.edit(RuleEdit::Add { text: CITE.into() });
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);
    engine
        .ingest_fact(CAPITAL, "atlas", 1, 1.0, 1)
        .await
        .unwrap();

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 2)
        .await
        .unwrap();

    let before = format!("Facts:\n- {CAPITAL}");
    let after = format!("Rules:\n- {CITE}\n\n{before}");
    // One deterministic run and three sample runs before the edit, and one
    // deterministic run after it.
    let expected = [vec![before; 4], vec![after]].concat();
    assert_eq!(*seen.lock().unwrap(), expected);
    // The new rule did not make the score higher, so it is not in the graph.
    assert_eq!(report.outcome, EditOutcome::NotBetter { v_post: 0.0 });
    assert!(active_texts(&engine).is_empty());
}

#[tokio::test]
async fn a_rule_with_few_trials_stays_in_the_evolution_runs() {
    let (system2, seen) = records_contexts();
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);
    engine.add_rule(CITE, 4, 1).unwrap();
    engine.add_rule(METRIC, 4, 2).unwrap();

    for now in 3..6 {
        engine
            .evolve_rules_step(&task(), &GoldAnswer, now)
            .await
            .unwrap();
    }

    // Each step has one run with the full context, one run without one rule, and three
    // sample runs with the full context.
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 15);
    for step in seen.chunks(5) {
        assert!(step[0].contains(CITE) && step[0].contains(METRIC));
    }
    // This is why the runs use the upper bound. The served context uses the lower
    // bound, which is below 0 for the two rules after these few trials.
    let query = task().query;
    let served = engine
        .build_context_lock(&query, &query, None, 9)
        .await
        .unwrap();
    assert!(served.active_nodes.is_empty());
}

#[tokio::test]
async fn the_facts_of_a_task_run_are_in_time_order() {
    const FIRST: &str = "The capital of France was Tours in 1940.";
    const SECOND: &str = "The capital of France was Vichy in 1941.";
    const THIRD: &str = "The capital of France is Paris from 1944.";
    let (system2, seen) = records_contexts();
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);
    let mut ids = Vec::new();
    for (time, text) in [(1, FIRST), (2, SECOND), (3, THIRD)] {
        ids.push(
            engine
                .ingest_fact(text, "atlas", time, 1.0, time)
                .await
                .unwrap()
                .id,
        );
    }
    // The id order is a different order, so this test can see a sort by id.
    assert_ne!(ids, sorted(ids.clone()));

    engine
        .evolve_rules_step(&task(), &GoldAnswer, 4)
        .await
        .unwrap();

    let expected = format!("Facts:\n- {FIRST}\n- {SECOND}\n- {THIRD}");
    assert_eq!(seen.lock().unwrap()[0], expected);
}

#[tokio::test]
async fn run_task_makes_one_deterministic_run_with_the_served_context() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let system2 = MockSystem2::default().task(move |context, text, decoding| {
        let call = (context.to_string(), text.to_string(), decoding);
        log.lock().unwrap().push(call);
        run(&["think"], "good")
    });
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);
    let capital = engine
        .ingest_fact(CAPITAL, "atlas", 1, 1.0, 1)
        .await
        .unwrap();
    let (cite, _) = engine.add_rule(CITE, 4, 2).unwrap();

    let asked = EvalTask {
        instructions: "Answer with one word.".into(),
        ..task()
    };
    let task_run = engine.run_task(&asked, None, 3).await.unwrap();

    assert_eq!(task_run.result, run(&["think"], "good"));
    assert_eq!(task_run.lock.active_nodes, [capital.id, cite].into());
    let context = format!("Rules:\n- {CITE}\n\nFacts:\n- {CAPITAL}");
    // The instructions are in the task text, after the query. They retrieve no fact.
    let text = format!("{}\nAnswer with one word.", task().query);
    let expected = [(context, text, Decoding::Deterministic)];
    assert_eq!(*seen.lock().unwrap(), expected);
    // The call changes nothing.
    assert_eq!(head(&engine), Some(2));
}
