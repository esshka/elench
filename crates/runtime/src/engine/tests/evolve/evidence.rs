//! The text that the curator gets about the runs of a task.

use super::*;

#[tokio::test]
async fn the_evidence_has_each_run_with_its_steps_its_answer_and_its_score() {
    let system1 = MockSystem1::default()
        .score("look in the atlas", 0.9)
        .score("guess a city", 0.1);
    let system2 = MockSystem2::default().task(|_, _, decoding| {
        if decoding == Decoding::Sample(0) {
            run(&["read the question", "look in the atlas"], "good")
        } else {
            run(&["read the question", "guess a city"], "bad")
        }
    });
    let (_dir, mut engine) = engine(system1, system2);
    let asked = EvalTask {
        instructions: "Answer with one word.".into(),
        ..task()
    };

    let report = engine
        .evolve_rules_step(&asked, &GoldAnswer, 1)
        .await
        .unwrap();

    assert_eq!(
        report.evidence,
        "Task: What is the capital of France?\nAnswer with one word.\n\
         Goal: Give the capital with a source.\n\
         Steps that all runs have:\n\
         - read the question (step score 0.50)\n\
         Run 1 (deterministic), result score 0.00:\n\
         - guess a city (step score 0.10)\n\
         Answer: bad\n\
         Run 2 (sample), result score 1.00:\n\
         - look in the atlas (step score 0.90)\n\
         Answer: good\n\
         Run 3 (sample), result score 0.00:\n\
         - guess a city (step score 0.10)\n\
         Answer: bad\n\
         Run 4 (sample), result score 0.00:\n\
         - guess a city (step score 0.10)\n\
         Answer: bad"
    );
    // Each different step is scored one time.
    assert_eq!(engine.system1.calls("score_step"), 3);
}

#[tokio::test]
async fn the_evidence_of_a_solved_task_has_one_run_and_says_what_edit_can_stay() {
    let system2 = MockSystem2::default().task(|_, _, _| run(&["think"], "good"));
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 1)
        .await
        .unwrap();

    assert_eq!(
        report.evidence,
        "Task: What is the capital of France?\n\
         Goal: Give the capital with a source.\n\
         The task is solved. Only an edit that makes the playbook shorter can be kept.\n\
         Run 1 (deterministic), result score 1.00:\n\
         - think (step score 0.50)\n\
         Answer: good"
    );
}

#[tokio::test]
async fn runs_with_no_steps_do_not_stop_the_step() {
    let system2 = MockSystem2::default().task(|_, _, _| run(&[], "bad"));
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);

    let report = engine
        .evolve_rules_step(&task(), &GoldAnswer, 1)
        .await
        .unwrap();

    assert!(
        report
            .evidence
            .ends_with("Run 4 (sample), result score 0.00:\nAnswer: bad")
    );
    assert_eq!(engine.system1.calls("score_step"), 0);
}
