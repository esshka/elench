//! A task runner that is a Python callable.

use std::cell::Cell;
use std::sync::{Arc, Mutex};

use elench_runtime::{CachedRunner, Decoding, OracleError, RunStep, TaskRunner, Trajectory};
use elench_store::Store;
use pyo3::prelude::*;
use serde_json::json;

use crate::{BridgeError, from_python, to_python};

thread_local! {
    /// The engine that this thread runs a task for, as an address. 0: no engine.
    static RUNS_FOR: Cell<usize> = const { Cell::new(0) };
}

/// True on a thread that runs a task for the engine with this address. A call of that
/// engine from its runner would wait for the engine call that waits for the runner.
pub fn runs_for(engine: usize) -> bool {
    RUNS_FOR.get() == engine
}

/// The first exception of the runner. The engine sees it only as an error of a run.
pub type FirstError = Arc<Mutex<Option<PyErr>>>;

pub struct PyRunner {
    callable: Arc<Py<PyAny>>,
    version: String,
    engine: usize,
    error: FirstError,
}

/// The runner of an engine call, with the cache of the engine. `runner` is a callable
/// `(context, task, decoding, prefix) -> {"steps": [{"text", "state"}], "answer"}`.
pub fn cached(
    runner: Option<Py<PyAny>>,
    version: Option<String>,
    engine: usize,
    cache: Arc<Store>,
) -> Result<Option<(CachedRunner<PyRunner>, FirstError)>, BridgeError> {
    let Some(callable) = runner else {
        return Ok(None);
    };
    let Some(version) = version.filter(|version| !version.trim().is_empty()) else {
        return Err(BridgeError::Value(
            "a runner needs `runner_version`: a text for each thing that can change a run, \
             because the runs go into the cache"
                .into(),
        ));
    };
    let error = FirstError::default();
    let runner = PyRunner {
        callable: Arc::new(callable),
        version,
        engine,
        error: Arc::clone(&error),
    };
    Ok(Some((CachedRunner::new(runner, cache), error)))
}

fn call(
    py: Python<'_>,
    callable: &Py<PyAny>,
    context: &str,
    task: &str,
    decoding: Decoding,
    prefix: &[RunStep],
) -> PyResult<Trajectory> {
    let (sample, number) = match decoding {
        Decoding::Deterministic => (false, 0),
        Decoding::Repeat(run) => (false, run),
        Decoding::Sample(branch) => (true, branch),
    };
    let decoding = to_python(py, &json!({ "sample": sample, "number": number }))?;
    let prefix = to_python(py, &json!(prefix))?;
    let run = callable.call1(py, (context, task, decoding, prefix))?;
    from_python(py, run.bind(py), "the result of the runner")
}

impl TaskRunner for PyRunner {
    fn version(&self) -> &str {
        &self.version
    }

    async fn run(
        &self,
        context: &str,
        task: &str,
        decoding: Decoding,
        prefix: &[RunStep],
    ) -> Result<Trajectory, OracleError> {
        let (callable, engine) = (Arc::clone(&self.callable), self.engine);
        let (context, task, prefix) = (context.to_owned(), task.to_owned(), prefix.to_vec());
        // A thread for each run: the runs of one score go at the same time, and the
        // Python code waits for the network without the GIL.
        let run = tokio::task::spawn_blocking(move || {
            RUNS_FOR.set(engine);
            let run = Python::attach(|py| call(py, &callable, &context, &task, decoding, &prefix));
            RUNS_FOR.set(0);
            run
        });
        match run.await {
            Ok(Ok(run)) => Ok(run),
            Ok(Err(error)) => {
                let text = error.to_string();
                if let Ok(mut first) = self.error.lock() {
                    first.get_or_insert(error);
                }
                Err(OracleError::InvalidAnswer(format!("the runner: {text}")))
            }
            Err(error) => Err(OracleError::InvalidAnswer(format!("the runner: {error}"))),
        }
    }
}
