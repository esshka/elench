//! A step with a runner of the caller, with many runs for one score, and with a minimum
//! gain for the gate.

use super::*;
use crate::cache::CachedRunner;
use crate::oracle::OracleError;
use crate::runner::{RunStep, TaskRunner, Trajectory};

/// The context, the decoding and the step texts of the prefix of one call.
type Call = (String, Decoding, Vec<String>);
type Calls = Arc<Mutex<Vec<Call>>>;
/// Tells if a run with this context and decoding is good.
type Good = Box<dyn Fn(&str, Decoding) -> bool + Send + Sync>;

/// An agent of two steps. It records each call.
struct Agent {
    calls: Calls,
    good: Good,
}

impl Agent {
    fn new(good: impl Fn(&str, Decoding) -> bool + Send + Sync + 'static) -> (Self, Calls) {
        let calls = Calls::default();
        let agent = Self {
            calls: Arc::clone(&calls),
            good: Box::new(good),
        };
        (agent, calls)
    }
}

impl TaskRunner for Agent {
    fn version(&self) -> &'static str {
        "agent-1"
    }

    async fn run(
        &self,
        context: &str,
        _task: &str,
        decoding: Decoding,
        prefix: &[RunStep],
    ) -> Result<Trajectory, OracleError> {
        let texts = prefix.iter().map(|step| step.text.clone()).collect();
        self.calls
            .lock()
            .unwrap()
            .push((context.into(), decoding, texts));
        let mut steps = prefix.to_vec();
        for number in steps.len()..2 {
            steps.push(RunStep {
                text: format!("search {number}"),
                state: format!("state {number}"),
            });
        }
        let answer = if (self.good)(context, decoding) {
            "good"
        } else {
            "bad"
        };
        Ok(Trajectory {
            steps,
            answer: answer.into(),
        })
    }
}

fn add(text: &str) -> RuleEdit {
    RuleEdit::Add { text: text.into() }
}

#[tokio::test]
async fn a_runner_of_the_caller_makes_each_run() {
    let system2 = MockSystem2::default().edit(add(CITE));
    let (_dir, mut engine) = engine(MockSystem1::default(), system2);
    let (agent, calls) = Agent::new(|context, _| context.contains(CITE));

    let report = engine
        .evolve_rules_step_with(&task(), &GoldAnswer, &agent, 1)
        .await
        .unwrap();

    assert!(report.v_pre.abs() < 1e-12);
    assert_eq!(report.outcome, EditOutcome::Accepted { v_post: 1.0 });
    // System 2 gives the edits only: it makes no run.
    assert_eq!(engine.system2.calls("execute_task"), 0);
    assert_eq!(engine.system2.calls("curate_rules"), 1);
    // The curator gets the short text of each step.
    assert!(report.evidence.contains("- search 0 (step score"));
    assert!(!report.evidence.contains("state 0"));

    let calls = calls.lock().unwrap();
    // The run for `v_pre`, three sample runs and the run for `v_post`.
    assert_eq!(calls.len(), 5);
    assert_eq!(calls[0].1, Decoding::Deterministic);
    assert!(calls[0].2.is_empty());
    let seed = ["search 0", "search 1"];
    for (branch, (_, decoding, prefix)) in (0..).zip(&calls[1..4]) {
        assert_eq!(*decoding, Decoding::Sample(branch));
        // A sample run continues after some of the first steps of the measured run.
        assert_eq!(prefix[..], seed[..prefix.len()]);
    }
    assert!(calls[4].0.contains(CITE) && calls[4].2.is_empty());
}

#[tokio::test]
async fn a_second_step_on_the_same_task_makes_the_same_tree() {
    let prefixes = async || {
        let (_dir, mut engine) = engine(MockSystem1::default(), MockSystem2::default());
        let (agent, calls) = Agent::new(|_, _| false);
        engine
            .evolve_rules_step_with(&task(), &GoldAnswer, &agent, 1)
            .await
            .unwrap();
        let calls = calls.lock().unwrap();
        calls[1..]
            .iter()
            .map(|call| call.2.len())
            .collect::<Vec<_>>()
    };
    assert_eq!(prefixes().await, prefixes().await);
}

#[tokio::test]
async fn the_score_of_a_playbook_is_the_mean_of_its_runs() {
    let config = EngineConfig {
        eval_runs: 3,
        ..EngineConfig::default()
    };
    let (_dir, mut engine) = engine_with(MockSystem1::default(), MockSystem2::default(), config);
    // Only the second of the three runs is good.
    let (agent, calls) = Agent::new(|_, decoding| decoding == Decoding::Repeat(1));

    let report = engine
        .evolve_rules_step_with(&task(), &GoldAnswer, &agent, 1)
        .await
        .unwrap();

    assert!((report.v_pre - 1.0 / 3.0).abs() < 1e-12);
    let calls = calls.lock().unwrap();
    let decodings: Vec<Decoding> = calls[..3].iter().map(|call| call.1).collect();
    assert_eq!(
        decodings,
        [
            Decoding::Deterministic,
            Decoding::Repeat(1),
            Decoding::Repeat(2)
        ]
    );
    // The curator gets each of the three runs.
    assert_eq!(report.evidence.matches("(deterministic)").count(), 3);
    assert_eq!(report.evidence.matches("(sample)").count(), 3);
}

#[tokio::test]
async fn the_gate_keeps_edits_only_with_the_minimum_gain() {
    // Without the cite rule one of three runs is good, and with it two are: a gain of 1/3.
    let good = |context: &str, decoding: Decoding| {
        decoding == Decoding::Deterministic
            || (context.contains(CITE) && decoding == Decoding::Repeat(1))
    };
    for (min_gain, kept) in [(0.5, false), (0.3, true)] {
        let config = EngineConfig {
            eval_runs: 3,
            min_gain,
            curator_tries: 1,
            ..EngineConfig::default()
        };
        let system2 = MockSystem2::default().edit(add(CITE));
        let (_dir, mut engine) = engine_with(MockSystem1::default(), system2, config);
        let (agent, _) = Agent::new(good);

        let report = engine
            .evolve_rules_step_with(&task(), &GoldAnswer, &agent, 1)
            .await
            .unwrap();

        let v_post = match report.outcome {
            EditOutcome::Accepted { v_post } if kept => v_post,
            EditOutcome::NotBetter { v_post } if !kept => v_post,
            other => panic!("min_gain {min_gain}: {other:?}"),
        };
        assert!((v_post - 2.0 / 3.0).abs() < 1e-12);
        assert_eq!(active_texts(&engine).len(), usize::from(kept));
    }
}

#[tokio::test]
async fn a_step_must_have_a_run_for_each_score() {
    let config = EngineConfig {
        eval_runs: 0,
        ..EngineConfig::default()
    };
    let (_dir, mut engine) = engine_with(MockSystem1::default(), MockSystem2::default(), config);
    let step = engine.evolve_rules_step(&task(), &GoldAnswer, 1).await;
    assert!(matches!(step, Err(EngineError::NoEvalRuns)));
}

#[tokio::test]
async fn a_task_runs_one_time_with_the_runner_and_the_served_context() {
    let (_dir, mut engine) = engine(MockSystem1::default(), MockSystem2::default());
    engine.add_rule(CITE, 4, 1).unwrap();
    let (agent, calls) = Agent::new(|context, _| context.contains(CITE));

    let run = engine
        .run_task_with(&task(), None, 2, &agent)
        .await
        .unwrap();

    assert_eq!(run.result.answer, "good");
    assert_eq!(run.result.steps, ["search 0", "search 1"]);
    assert_eq!(calls.lock().unwrap().len(), 1);
    assert_eq!(engine.system2.calls("execute_task"), 0);
}

#[tokio::test]
async fn a_cached_runner_reads_an_equal_run_from_the_store() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path().join("cache.redb")).unwrap());
    let (agent, calls) = Agent::new(|_, _| true);
    let runner = CachedRunner::new(agent, store);
    let step = RunStep {
        text: "search 0".into(),
        state: "state 0".into(),
    };

    let first = runner
        .run("rules", "task", Decoding::Deterministic, &[])
        .await
        .unwrap();
    let again = runner
        .run("rules", "task", Decoding::Deterministic, &[])
        .await
        .unwrap();
    assert_eq!(first, again);
    assert_eq!(calls.lock().unwrap().len(), 1);

    // A different run number, a different prefix and a different context are runs of
    // their own.
    let more = [
        ("rules", Decoding::Repeat(1), vec![]),
        ("rules", Decoding::Deterministic, vec![step]),
        ("other rules", Decoding::Deterministic, vec![]),
    ];
    for (context, decoding, prefix) in more {
        runner
            .run(context, "task", decoding, &prefix)
            .await
            .unwrap();
    }
    assert_eq!(calls.lock().unwrap().len(), 4);
}

#[tokio::test]
async fn e08_tools_stay_with_their_branch_when_completion_order_changes() {
    use crate::replay::{Effect, Tool, invoke_tool};
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Branches(AtomicUsize);
    impl TaskRunner for Branches {
        fn version(&self) -> &str {
            "branches-1"
        }
        async fn run(
            &self,
            _: &str,
            _: &str,
            decoding: Decoding,
            prefix: &[RunStep],
        ) -> Result<Trajectory, OracleError> {
            let label = format!("{decoding:?}");
            if decoding == Decoding::Sample(0) {
                tokio::task::yield_now().await;
            }
            let tool = Tool {
                name: "send".into(),
                version: "v1".into(),
                schema: "bytes".into(),
                effect: Effect::Write,
            };
            invoke_tool(&tool, label.as_bytes(), || async {
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok(label.as_bytes().to_vec())
            })
            .await?;
            let mut steps = prefix.to_vec();
            steps.push(RunStep {
                text: "step".into(),
                state: label,
            });
            Ok(Trajectory {
                steps,
                answer: "incorrect".into(),
            })
        }
    }
    let (_dir, engine) = engine(MockSystem1::default(), MockSystem2::default());
    let runner = Branches(AtomicUsize::new(0));
    let receipt = engine
        .record_rule_step_with(
            &task(),
            RuleVersions {
                task: "q-1".into(),
                evaluator: "gold-1".into(),
            },
            &GoldAnswer,
            &runner,
            3,
        )
        .await
        .unwrap();
    let labels: Vec<Vec<u8>> = receipt
        .tools()
        .iter()
        .map(|t| postcard::from_bytes(t.events()[0].outcome.as_ref().unwrap()).unwrap())
        .collect();
    assert_eq!(
        labels,
        ["Deterministic", "Sample(0)", "Sample(1)", "Sample(2)"].map(|s| s.as_bytes())
    );
    for _ in 0..3 {
        receipt.replay().await.unwrap();
    }
    assert_eq!(runner.0.load(Ordering::SeqCst), 4);
}
