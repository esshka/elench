//! Python binding for the Elench engine. Build it with maturin (see `pyproject.toml`).

// The pyo3 macros make unsafe code.
#![allow(unsafe_code)]

mod api_cache;
mod config;
mod local;
mod oracles;
mod runner;

use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, ThreadId};

use elench_core::{GraphError, NodeId};
use elench_runtime::{
    AnyRetriever, Bm25Retriever, Cached, CachedRunner, Engine, EngineConfig, EngineError, EvalTask,
    Evaluator, HybridRetriever, LlmUsage, NewFact, OpenAiCompatClient, OpenAiEmbeddingClient,
    OpenAiSystem1Client, OracleError, System1Oracle, System2Oracle, TaskResult, TypeSafeJevClient,
    report,
};
use elench_store::Store;
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple};
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::runtime::Runtime;

use crate::api_cache::PyApiCache;
use crate::config::{EmbedEndpoint, FactSpec, LlmEndpoint, MockTables, System1Config, Thresholds};
use crate::oracles::{AnySystem1, AnySystem2};

type Inner = Engine<AnySystem1, AnySystem2, AnyRetriever>;
type Parts = (AnySystem1, AnySystem2, AnyRetriever);

enum BridgeError {
    /// The caller gave a bad argument.
    Value(String),
    Runtime(String),
}

impl From<EngineError> for BridgeError {
    fn from(error: EngineError) -> Self {
        Self::Runtime(error.to_string())
    }
}

impl From<BridgeError> for PyErr {
    fn from(error: BridgeError) -> Self {
        match error {
            BridgeError::Value(message) => PyValueError::new_err(message),
            BridgeError::Runtime(message) => PyRuntimeError::new_err(message),
        }
    }
}

fn runtime_error(error: impl std::fmt::Display) -> BridgeError {
    BridgeError::Runtime(error.to_string())
}

fn closed() -> BridgeError {
    BridgeError::Runtime("the engine is closed".into())
}

/// The memory engine. Each method releases the GIL while it works, so other Python
/// threads continue. Calls on one engine run one after the other.
#[pyclass(name = "Engine", module = "elench", frozen)]
struct PyEngine {
    runtime: Runtime,
    /// `None` after `close`.
    engine: Mutex<Option<Inner>>,
    /// The thread that uses the engine at this time. A second call from the same thread
    /// (from an evaluator) would wait for itself, so it is an error.
    owner: Mutex<Option<ThreadId>>,
    /// The store with the answers of the model calls: the engine store, or an `ApiCache`.
    /// `None` after `close`: the file of the engine store is free only with no owner.
    cache: Mutex<Option<Arc<Store>>>,
    uses_recency: bool,
    description: String,
}

struct OwnerGuard<'a>(&'a Mutex<Option<ThreadId>>);

impl Drop for OwnerGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut owner) = self.0.lock() {
            *owner = None;
        }
    }
}

impl PyEngine {
    fn open(
        store_path: &str,
        thresholds: Thresholds,
        cache: Option<Arc<Store>>,
        parts: impl FnOnce(&Arc<Store>) -> Result<Parts, BridgeError>,
    ) -> Result<Self, BridgeError> {
        let config: EngineConfig = thresholds.into_config().map_err(BridgeError::Value)?;
        let store = Arc::new(Store::open(store_path).map_err(runtime_error)?);
        let cache = cache.unwrap_or_else(|| Arc::clone(&store));
        let (system1, system2, retriever) = parts(&cache)?;
        let embeddings = retriever
            .embedder_version()
            .map(|version| format!(", embeddings={version:?}"));
        let description = format!(
            "Engine(store={store_path:?}, system1={:?}, system2={:?}{})",
            system1.version(),
            system2.version(),
            embeddings.unwrap_or_default()
        );
        let uses_recency = config.recency_half_life.is_some();
        let engine = Engine::open(store, system1, system2, retriever, config)?;
        // One worker thread for each engine: a benchmark makes many engines. The worker
        // drives the HTTP connections between two calls. A current-thread runtime
        // drives nothing between two `block_on` calls.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(runtime_error)?;
        Ok(Self {
            runtime,
            engine: Mutex::new(Some(engine)),
            owner: Mutex::new(None),
            cache: Mutex::new(Some(cache)),
            uses_recency,
            description,
        })
    }

    /// Waits for the engine. Call it without the GIL: a thread that waits for the lock
    /// with the GIL would stop an evaluator that holds the lock and waits for the GIL.
    fn lock_engine(&self) -> Result<MutexGuard<'_, Option<Inner>>, BridgeError> {
        let in_evaluator =
            *self.owner.lock().map_err(runtime_error)? == Some(thread::current().id());
        if in_evaluator || runner::runs_for(self.address()) {
            return Err(BridgeError::Runtime(
                "the engine is in use by this thread: an evaluator and a runner must not call \
                 their engine"
                    .into(),
            ));
        }
        self.engine.lock().map_err(runtime_error)
    }

    /// The identity of this engine for the threads of its runner.
    fn address(&self) -> usize {
        std::ptr::from_ref(self).addr()
    }

    /// The runner of a call: the Python callable with the cache of this engine.
    fn runner(
        &self,
        runner: Option<Py<PyAny>>,
        version: Option<String>,
    ) -> Result<Option<(CachedRunner<runner::PyRunner>, runner::FirstError)>, BridgeError> {
        let cache = self.cache.lock().map_err(runtime_error)?;
        let cache = Arc::clone(cache.as_ref().ok_or_else(closed)?);
        runner::cached(runner, version, self.address(), cache)
    }

    /// Runs `work` on the engine without the GIL.
    fn with_engine<T: Send>(
        &self,
        py: Python<'_>,
        work: impl FnOnce(&mut Inner, &Runtime) -> Result<T, BridgeError> + Send,
    ) -> Result<T, BridgeError> {
        py.detach(|| {
            let mut engine = self.lock_engine()?;
            let engine = engine.as_mut().ok_or_else(closed)?;
            *self.owner.lock().map_err(runtime_error)? = Some(thread::current().id());
            let _guard = OwnerGuard(&self.owner);
            work(engine, &self.runtime)
        })
    }

    fn call(
        &self,
        py: Python<'_>,
        work: impl FnOnce(&mut Inner, &Runtime) -> Result<Value, BridgeError> + Send,
    ) -> PyResult<Py<PyAny>> {
        let value = self.with_engine(py, work)?;
        to_python(py, &value)
    }
}

#[pymethods]
impl PyEngine {
    /// Open an offline engine for structured documents and tracked calculations.
    #[staticmethod]
    #[pyo3(signature=(store_path, *, strict=false))]
    fn local(py: Python<'_>, store_path: &Bound<'_, PyAny>, strict: bool) -> PyResult<Py<PyAny>> {
        Ok(py
            .import("elench")?
            .getattr("LocalEngine")?
            .call1((store_path, strict))?
            .unbind())
    }

    /// An engine with the Jev client for System 1 and an OpenAI-compatible client for
    /// System 2. `jev_config` and `llm_config` are dicts with `api_key`, `model_id` and
    /// `base_url`. With `"kind": "openai"`, `jev_config` is the dict of an
    /// OpenAI-compatible client for System 1, and `model_id` is necessary. Each answer
    /// goes into `cache`, or into the engine store if no cache is given.
    ///
    /// With `embed_config` (`api_key`, `model_id`, and if necessary `base_url`,
    /// `dimensions`, `rrf_k` and `min_cosine`), the retriever uses BM25 and the
    /// embeddings of an OpenAI-compatible server. Without it, the retriever is BM25.
    #[staticmethod]
    #[pyo3(signature = (store_path, jev_config, llm_config, thresholds=None, cache=None, embed_config=None))]
    #[allow(clippy::too_many_arguments, reason = "the Python signature")]
    fn with_http(
        py: Python<'_>,
        store_path: &str,
        jev_config: &Bound<'_, PyAny>,
        llm_config: &Bound<'_, PyAny>,
        thresholds: Option<&Bound<'_, PyAny>>,
        cache: Option<&Bound<'_, PyApiCache>>,
        embed_config: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let system1 = config::system1(from_python(py, jev_config, "jev_config")?)
            .map_err(|error| BridgeError::Value(format!("jev_config: {error}")))?;
        let llm: LlmEndpoint = from_python(py, llm_config, "llm_config")?;
        let thresholds = optional(py, thresholds, "thresholds")?;
        let llm = llm.into_config().map_err(BridgeError::Value)?;
        let embed = match embed_config.filter(|config| !config.is_none()) {
            Some(config) => {
                let embed: EmbedEndpoint = from_python(py, config, "embed_config")?;
                Some(embed.into_config().map_err(BridgeError::Value)?)
            }
            None => None,
        };
        let cache = cache.map(|cache| cache.get().store()).transpose()?;
        let client = |error: OracleError| BridgeError::Value(error.to_string());
        Ok(Self::open(store_path, thresholds, cache, |store| {
            let system1 = match system1 {
                System1Config::Jev(jev) => {
                    let jev = TypeSafeJevClient::new(jev).map_err(client)?;
                    AnySystem1::Jev(Cached::new(jev, Arc::clone(store)))
                }
                System1Config::OpenAi(llm) => {
                    let llm = OpenAiSystem1Client::new(llm).map_err(client)?;
                    AnySystem1::OpenAi(Cached::new(llm, Arc::clone(store)))
                }
            };
            let llm = OpenAiCompatClient::new(llm).map_err(client)?;
            let retriever = match embed {
                Some((config, set_values)) => {
                    let embedder = OpenAiEmbeddingClient::new(config).map_err(client)?;
                    let embedder = Cached::new(embedder, Arc::clone(store));
                    let mut retriever = HybridRetriever::new(embedder);
                    set_values(&mut retriever);
                    AnyRetriever::Hybrid(retriever)
                }
                None => AnyRetriever::Bm25(Bm25Retriever::default()),
            };
            let system2 = AnySystem2::Http(Cached::new(llm, Arc::clone(store)));
            Ok((system1, system2, retriever))
        })?)
    }

    /// An engine with mock oracles that answer from `tables`. It makes no network call.
    /// With the key `embeddings` in `tables`, the retriever uses BM25 and these vectors.
    #[staticmethod]
    #[pyo3(signature = (store_path, tables=None, thresholds=None))]
    fn with_mocks(
        py: Python<'_>,
        store_path: &str,
        tables: Option<&Bound<'_, PyAny>>,
        thresholds: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let tables: MockTables = optional(py, tables, "tables")?;
        let thresholds = optional(py, thresholds, "thresholds")?;
        let (system1, system2, embedder) = tables.into_mocks().map_err(BridgeError::Value)?;
        let retriever = match embedder {
            Some(embedder) => AnyRetriever::Mock(HybridRetriever::new(embedder)),
            None => AnyRetriever::Bm25(Bm25Retriever::default()),
        };
        Ok(Self::open(store_path, thresholds, None, |_| {
            Ok((
                AnySystem1::Mock(system1),
                AnySystem2::Mock(system2),
                retriever,
            ))
        })?)
    }

    /// `relate=False` adds the fact with no edge to an older node, and with no call to
    /// the retriever and to System 1.
    #[pyo3(signature = (text, source, event_time, gen_time, trust=1.0, relate=true))]
    #[allow(clippy::too_many_arguments, reason = "the Python signature")]
    fn ingest_fact(
        &self,
        py: Python<'_>,
        text: String,
        source: String,
        event_time: i64,
        gen_time: i64,
        trust: f64,
        relate: bool,
    ) -> PyResult<Py<PyAny>> {
        let fact = NewFact {
            text,
            source,
            timestamp: event_time,
            trust,
            relate,
        };
        self.call(py, move |engine, runtime| {
            let report = runtime.block_on(engine.ingest_batch(&[fact], gen_time))?;
            Ok(report::ingest_one(&report))
        })
    }

    /// Adds the facts in their order and writes one generation for all of them. Each
    /// fact is a dict with `text`, `source`, `event_time` and, if necessary, `trust`
    /// and `relate` (see `ingest_fact`).
    /// If one fact gives an error, no fact is added.
    fn ingest_batch(
        &self,
        py: Python<'_>,
        facts: &Bound<'_, PyAny>,
        gen_time: i64,
    ) -> PyResult<Py<PyAny>> {
        let facts: Vec<FactSpec> = from_python(py, facts, "facts")?;
        let facts: Vec<NewFact> = facts.into_iter().map(FactSpec::into_fact).collect();
        self.call(py, move |engine, runtime| {
            let report = runtime.block_on(engine.ingest_batch(&facts, gen_time))?;
            Ok(report::ingest_batch(&report))
        })
    }

    fn add_derived(
        &self,
        py: Python<'_>,
        text: String,
        manifest_ids: Vec<String>,
        event_time: i64,
        gen_time: i64,
    ) -> PyResult<Py<PyAny>> {
        self.call(py, move |engine, _| {
            let manifest = manifest_ids
                .iter()
                .map(|id| node_id(id))
                .collect::<Result<Vec<NodeId>, _>>()?;
            let (id, generation) = engine.add_derived(&text, &manifest, event_time, gen_time)?;
            Ok(report::added(id, generation))
        })
    }

    /// Adds a conclusion that the caller made after it read the items in `read_ids`. A
    /// change of one of them makes the conclusion dirty. A context takes only the items
    /// in `cited_ids` with it: with an empty list, it takes all of them. The result also
    /// has `dirty`, `manifest_ids` and `cited_ids`.
    fn add_conclusion(
        &self,
        py: Python<'_>,
        text: String,
        read_ids: Vec<String>,
        cited_ids: Vec<String>,
        event_time: i64,
        gen_time: i64,
    ) -> PyResult<Py<PyAny>> {
        self.call(py, move |engine, _| {
            let parse = |ids: &[String]| {
                ids.iter()
                    .map(|id| node_id(id))
                    .collect::<Result<Vec<NodeId>, _>>()
            };
            let (read, cited) = (parse(&read_ids)?, parse(&cited_ids)?);
            let (id, generation) =
                engine.add_conclusion(&text, &read, &cited, event_time, gen_time)?;
            Ok(report::conclusion(engine.graph(), id, generation))
        })
    }

    /// The items that are most relevant to `query`, best first: `items` with `id`, `kind`,
    /// `text` and `timestamp`, and `dirty_ids`, the stale conclusions that it found. It
    /// changes nothing.
    #[pyo3(signature = (query, limit=15))]
    fn search(&self, py: Python<'_>, query: String, limit: usize) -> PyResult<Py<PyAny>> {
        self.call(py, move |engine, runtime| {
            let found = runtime.block_on(engine.search(&query, limit))?;
            Ok(report::search(&found, engine.graph()))
        })
    }

    fn add_rule(
        &self,
        py: Python<'_>,
        text: String,
        token_cost: usize,
        gen_time: i64,
    ) -> PyResult<Py<PyAny>> {
        self.call(py, move |engine, _| {
            let (id, generation) = engine.add_rule(&text, token_cost, gen_time)?;
            Ok(report::added(id, generation))
        })
    }

    /// With `ids`, only these stale conclusions and the stale ones that they depend on are
    /// built again. An empty list builds nothing again.
    #[pyo3(signature = (gen_time, ids=None))]
    fn recompute_dirty(
        &self,
        py: Python<'_>,
        gen_time: i64,
        ids: Option<Vec<String>>,
    ) -> PyResult<Py<PyAny>> {
        self.call(py, move |engine, runtime| {
            let report = if let Some(ids) = ids {
                let ids = ids
                    .iter()
                    .map(|id| node_id(id))
                    .collect::<Result<Vec<_>, _>>()?;
                runtime.block_on(engine.recompute_only(&ids, gen_time))?
            } else {
                runtime.block_on(engine.recompute(gen_time))?
            };
            Ok(report::rebuild(&report, engine.graph()))
        })
    }

    /// `compact_state` routes the rules. `query` retrieves the facts and the derived
    /// memories. `now` is necessary only if `recency_half_life` is set.
    ///
    /// Each active node has a `replaces` list: the nodes that it superseded, through
    /// `history_depth` levels. These nodes are not active, and `max_tokens` does not
    /// count them. `dirty_ids` and `contradicted_ids` are the stale conclusions that the
    /// query found and that the context leaves out.
    #[pyo3(signature = (compact_state, query, max_tokens=None, now=None, history_depth=1))]
    fn build_context_lock(
        &self,
        py: Python<'_>,
        compact_state: String,
        query: String,
        max_tokens: Option<usize>,
        now: Option<i64>,
        history_depth: usize,
    ) -> PyResult<Py<PyAny>> {
        if self.uses_recency && now.is_none() {
            return Err(PyValueError::new_err(
                "`now` is necessary because `recency_half_life` is set",
            ));
        }
        self.call(py, move |engine, runtime| {
            let lock = runtime.block_on(engine.build_context_lock(
                &compact_state,
                &query,
                max_tokens,
                now.unwrap_or(0),
            ))?;
            let stale = runtime.block_on(engine.stale_matches(&query))?;
            Ok(report::context(
                &lock,
                &stale,
                engine.graph(),
                history_depth,
            ))
        })
    }

    /// Solves the context for `query` as `build_context_lock` does, and runs the task
    /// one time with deterministic decoding. It changes nothing. The result has
    /// `answer`, `steps` and the `lock`. `instructions` is text that the run gets after
    /// the query. It routes no rule and retrieves no fact. `runner` and `runner_version`
    /// are as in `evolve_rules_step`.
    #[pyo3(signature = (query, instructions=String::new(), max_tokens=None, now=None, history_depth=1, runner=None, runner_version=None))]
    #[allow(clippy::too_many_arguments, reason = "the Python signature")]
    fn run_task(
        &self,
        py: Python<'_>,
        query: String,
        instructions: String,
        max_tokens: Option<usize>,
        now: Option<i64>,
        history_depth: usize,
        runner: Option<Py<PyAny>>,
        runner_version: Option<String>,
    ) -> PyResult<Py<PyAny>> {
        if self.uses_recency && now.is_none() {
            return Err(PyValueError::new_err(
                "`now` is necessary because `recency_half_life` is set",
            ));
        }
        let runner = self.runner(runner, runner_version)?;
        let result = self.with_engine(py, |engine, runtime| {
            let task = EvalTask {
                query,
                instructions,
                ..EvalTask::default()
            };
            let now = now.unwrap_or(0);
            let run = match &runner {
                Some((runner, _)) => {
                    runtime.block_on(engine.run_task_with(&task, max_tokens, now, runner))
                }
                None => runtime.block_on(engine.run_task(&task, max_tokens, now)),
            }?;
            Ok(report::task_run(&run, engine.graph(), history_depth))
        });
        raise_first(runner.as_ref().map(|(_, error)| error))?;
        to_python(py, &result?)
    }

    /// `evaluator` is a callable `(answer: str, steps: list[str]) -> float` in `[0, 1]`.
    /// It must not call this engine. `instructions` is text that each run gets after
    /// the query. It routes no rule and retrieves no fact.
    ///
    /// Without `runner`, one System 2 call makes a run. `runner` is a callable for a
    /// task of many model calls: `(context, task, decoding, prefix) -> {"steps":
    /// [{"text", "state"}], "answer"}`. `decoding` has `sample` (false: temperature 0)
    /// and `number` (which run of its kind). With a `prefix`, the run continues after
    /// these steps and gives them back first. Each run goes into the cache with
    /// `runner_version`, which must name each thing that can change a run. The runner
    /// must not call this engine, and its runs of one score go at the same time.
    #[pyo3(signature = (query, goal, evaluator, gen_time, instructions=String::new(), runner=None, runner_version=None))]
    #[allow(clippy::too_many_arguments, reason = "the Python signature")]
    fn evolve_rules_step(
        &self,
        py: Python<'_>,
        query: String,
        goal: String,
        evaluator: Py<PyAny>,
        gen_time: i64,
        instructions: String,
        runner: Option<Py<PyAny>>,
        runner_version: Option<String>,
    ) -> PyResult<Py<PyAny>> {
        let runner = self.runner(runner, runner_version)?;
        let evaluator = PyEvaluator {
            callable: evaluator,
            error: Mutex::new(None),
        };
        let result = self.with_engine(py, |engine, runtime| {
            let task = EvalTask {
                query,
                goal,
                instructions,
            };
            let step = match &runner {
                Some((runner, _)) => runtime
                    .block_on(engine.evolve_rules_step_with(&task, &evaluator, runner, gen_time)),
                None => runtime.block_on(engine.evolve_rules_step(&task, &evaluator, gen_time)),
            };
            Ok(report::evolve(&step?))
        });
        // An exception from the runner or the evaluator is the cause. The engine saw it
        // only as a run with an error or as a bad score.
        raise_first(runner.as_ref().map(|(_, error)| error))?;
        if let Some(error) = evaluator.error.lock().map_err(runtime_error)?.take() {
            return Err(error);
        }
        to_python(py, &result?)
    }

    /// Retires the active rules with the lowest LCB: `max_rules` at most, and only a
    /// rule with `min_trials` trials or more and a mean below 0.5.
    fn prune_rules(
        &self,
        py: Python<'_>,
        max_rules: usize,
        min_trials: u32,
        gen_time: i64,
    ) -> PyResult<Py<PyAny>> {
        self.call(py, move |engine, _| {
            let report = engine.retire_lowest_lcb_rules(max_rules, min_trials, gen_time)?;
            Ok(report::prune(&report))
        })
    }

    /// The active rules of the playbook, sorted by id: `id`, `text`, `trials`, `mean`,
    /// `lcb` and `token_cost` for each.
    fn rules(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.call(py, |engine, _| {
            Ok(report::rules(engine.graph(), engine.config().ucb_beta))
        })
    }

    /// Moves the head to an earlier generation and loads its graph. It erases nothing.
    fn rollback(&self, py: Python<'_>, target_gen: u64) -> PyResult<()> {
        Ok(self.with_engine(py, move |engine, _| Ok(engine.rollback(target_gen)?))?)
    }

    fn head_generation(&self, py: Python<'_>) -> PyResult<Option<u64>> {
        Ok(self.with_engine(py, |engine, _| {
            engine.store().head_generation().map_err(runtime_error)
        })?)
    }

    fn graph_stats(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.call(py, |engine, _| {
            let head = engine.store().head_generation().map_err(runtime_error)?;
            Ok(report::stats(engine.graph(), head))
        })
    }

    /// The derived memories that wait for a rebuild, sorted by id: `id`, `text`,
    /// `timestamp`, `manifest_ids`, `superseded_dependencies` and `dirty_dependencies`
    /// for each. It changes nothing.
    fn dirty_derived(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.call(py, |engine, _| Ok(report::dirty(engine.graph())))
    }

    /// All data of one node: `id`, `kind`, `text`, the fields of its kind, `superseded`,
    /// `edges` and `replaces` (the nodes that it superseded, through `history_depth`
    /// levels). It changes nothing.
    #[pyo3(signature = (node_id, history_depth=1))]
    fn get_node(&self, py: Python<'_>, node_id: &str, history_depth: usize) -> PyResult<Py<PyAny>> {
        let id = crate::node_id(node_id)?;
        self.call(py, move |engine, _| {
            report::node(engine.graph(), id, history_depth, engine.config().ucb_beta)
                .ok_or_else(|| runtime_error(GraphError::UnknownNode(id)))
        })
    }

    /// A list of nodes, the newest first: `id`, `kind`, `text`, `timestamp` and
    /// `superseded` for each. `kind` is `fact`, `derived` or `rule`. It changes nothing.
    #[pyo3(signature = (kind=None, include_superseded=false, limit=50))]
    fn list_nodes(
        &self,
        py: Python<'_>,
        kind: Option<String>,
        include_superseded: bool,
        limit: usize,
    ) -> PyResult<Py<PyAny>> {
        self.call(py, move |engine, _| {
            report::nodes(engine.graph(), kind.as_deref(), include_superseded, limit)
                .map_err(BridgeError::Value)
        })
    }

    /// The System 2 requests that this engine made, since it was opened: `calls`,
    /// `prompt_tokens`, `completion_tokens`, `reasoning_tokens` and `cost` in dollars.
    /// An answer from the cache is not in the sums. All are zero with mocks.
    fn llm_usage(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.call(py, |engine, _| {
            Ok(report::llm_usage(match engine.system2() {
                AnySystem2::Http(client) => client.inner().usage(),
                AnySystem2::Mock(_) => LlmUsage::default(),
            }))
        })
    }

    /// The lookups of the API cache that this engine uses, since the cache was opened:
    /// `hits` are model calls that were read from the cache, `misses` are calls that
    /// were made. With a shared `ApiCache`, the counts are for all its engines.
    fn cache_stats(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let cache = self.cache.lock().map_err(runtime_error)?;
        let stats = cache.as_ref().ok_or_else(closed)?.cache_stats();
        to_python(py, &report::cache(stats))
    }

    /// Releases the store file, after a call that is in work. Then a different engine
    /// can open the store. A later call on this engine is an error. A second `close`
    /// does nothing. `with Engine.with_http(...) as engine:` closes the engine at the end.
    fn close(&self, py: Python<'_>) -> PyResult<()> {
        Ok(py.detach(|| {
            let mut engine = self.lock_engine()?;
            *engine = None;
            *self.cache.lock().map_err(runtime_error)? = None;
            Ok::<(), BridgeError>(())
        })?)
    }

    fn __enter__(slf: Py<Self>) -> Py<Self> {
        slf
    }

    #[pyo3(signature = (*_exception))]
    fn __exit__(&self, py: Python<'_>, _exception: &Bound<'_, PyTuple>) -> PyResult<bool> {
        self.close(py)?;
        Ok(false)
    }

    fn __repr__(&self) -> String {
        self.description.clone()
    }
}

/// Gives the exception of the runner back to Python, if it raised one.
fn raise_first(error: Option<&runner::FirstError>) -> PyResult<()> {
    match error.map(|error| error.lock().map(|mut first| first.take())) {
        Some(Ok(Some(error))) => Err(error),
        Some(Err(poisoned)) => Err(runtime_error(poisoned).into()),
        _ => Ok(()),
    }
}

/// Calls the Python evaluator. The engine calls it on a thread without the GIL.
struct PyEvaluator {
    callable: Py<PyAny>,
    error: Mutex<Option<PyErr>>,
}

impl Evaluator for PyEvaluator {
    fn score(&self, _task: &EvalTask, result: &TaskResult) -> f64 {
        Python::attach(|py| {
            let score = self
                .callable
                .call1(py, (result.answer.as_str(), result.steps.clone()))
                .and_then(|score| score.extract::<f64>(py));
            match score {
                Ok(score) => score,
                Err(error) => {
                    if let Ok(mut first) = self.error.lock() {
                        first.get_or_insert(error);
                    }
                    f64::NAN
                }
            }
        })
    }
}

fn node_id(text: &str) -> Result<NodeId, BridgeError> {
    text.parse()
        .map_err(|_| BridgeError::Value(format!("`{text}` is not a node id")))
}

// The `json` module of Python converts in the two directions, so the bridge has no
// conversion code of its own.
fn to_python(py: Python<'_>, value: &Value) -> PyResult<Py<PyAny>> {
    let json = py.import("json")?;
    Ok(json.call_method1("loads", (value.to_string(),))?.unbind())
}

fn from_python<T: DeserializeOwned>(
    py: Python<'_>,
    object: &Bound<'_, PyAny>,
    name: &str,
) -> PyResult<T> {
    let json = py.import("json")?;
    // Python writes `NaN` and `Infinity` by default, and they are not JSON. With this
    // option, Python gives the `ValueError` with a clear text.
    let strict = PyDict::new(py);
    strict.set_item("allow_nan", false)?;
    let text: String = json
        .call_method("dumps", (object,), Some(&strict))?
        .extract()?;
    serde_json::from_str(&text).map_err(|error| PyValueError::new_err(format!("{name}: {error}")))
}

fn optional<T: DeserializeOwned + Default>(
    py: Python<'_>,
    object: Option<&Bound<'_, PyAny>>,
    name: &str,
) -> PyResult<T> {
    match object {
        Some(object) if !object.is_none() => from_python(py, object, name),
        _ => Ok(T::default()),
    }
}

#[pymodule]
fn elench(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add("__version__", env!("CARGO_PKG_VERSION"))?;
    module.add_class::<local::Archive>()?;
    module.add_class::<local::Local>()?;
    module.add_class::<local::SharedLocal>()?;
    module.add_class::<PyEngine>()?;
    module.add_class::<PyApiCache>()
}
