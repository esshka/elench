//! A runner of tasks that the caller gives: an agent with tools and many model calls.

use std::future::Future;

use serde::{Deserialize, Serialize};

use crate::oracle::{Decoding, OracleError, System2Oracle, TaskResult};

/// One step of a run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunStep {
    /// A short text of the step. The evaluator, the curator and System 1 get it.
    pub text: String,
    /// What the runner needs to continue a run after this step. The engine does not read
    /// it.
    pub state: String,
}

/// One run of a task: its steps and its answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trajectory {
    pub steps: Vec<RunStep>,
    pub answer: String,
}

impl Trajectory {
    /// The run as an evaluator and the curator see it.
    #[must_use]
    pub fn result(&self) -> TaskResult {
        TaskResult {
            steps: self.steps.iter().map(|step| step.text.clone()).collect(),
            answer: self.answer.clone(),
        }
    }
}

/// Runs a task for the engine. The engine gives the context text that it solved for the
/// task, and it measures and evolves the rules from the runs.
///
/// A runner must not call the engine that calls it.
pub trait TaskRunner: Send + Sync {
    /// Each thing that can change a run: the model, the prompts, the tools. A cache of
    /// runs has it in each key.
    fn version(&self) -> &str;

    /// One run of `task` with the context. With a `prefix`, the run continues after
    /// these steps of an earlier run, and gives them back as its first steps. An error
    /// that can go away with a new request must be an error: a cache keeps each run that
    /// this call gives.
    fn run(
        &self,
        context: &str,
        task: &str,
        decoding: Decoding,
        prefix: &[RunStep],
    ) -> impl Future<Output = Result<Trajectory, OracleError>> + Send;
}

/// The runner of an engine call with no runner of the caller: one System 2 call for a
/// run. Such a run cannot continue after a step, so the prefix is not used.
pub(crate) struct SingleCall<'a, S2>(pub &'a S2);

impl<S2: System2Oracle> TaskRunner for SingleCall<'_, S2> {
    fn version(&self) -> &str {
        self.0.version()
    }

    async fn run(
        &self,
        context: &str,
        task: &str,
        decoding: Decoding,
        _prefix: &[RunStep],
    ) -> Result<Trajectory, OracleError> {
        let result = self.0.execute_task(context, task, decoding).await?;
        let steps = result.steps.into_iter().map(|text| RunStep {
            text,
            state: String::new(),
        });
        Ok(Trajectory {
            steps: steps.collect(),
            answer: result.answer,
        })
    }
}
