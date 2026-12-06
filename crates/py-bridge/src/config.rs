//! The configuration that Python gives as dicts. An unknown key is an error.

use std::num::NonZeroU32;
use std::time::Duration;

use elench_core::{NodeId, RewardEstimator};
use elench_runtime::mock::{MockEmbedder, MockSystem1, MockSystem2};
use elench_runtime::{
    EdgeClass, EmbedConfig, EngineConfig, HybridRetriever, JevConfig, LlmConfig, NewFact, RuleEdit,
    TaskResult,
};
use serde::Deserialize;

// No `Debug` on the two endpoint types: they hold an API key.

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JevEndpoint {
    api_key: String,
    model_id: Option<String>,
    base_url: Option<String>,
    requests_per_second: Option<u32>,
    max_concurrency: Option<usize>,
    max_retries: Option<u32>,
    timeout_seconds: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LlmEndpoint {
    api_key: String,
    model_id: String,
    base_url: Option<String>,
    task_temperature: Option<f64>,
    extra_body: Option<serde_json::Map<String, serde_json::Value>>,
    requests_per_second: Option<u32>,
    max_concurrency: Option<usize>,
    max_retries: Option<u32>,
    timeout_seconds: Option<u64>,
}

pub enum System1Config {
    Jev(JevConfig),
    OpenAi(LlmConfig),
}

/// The System 1 dict. Its key `kind` selects the client: `jev` (the default) or `openai`.
pub fn system1(mut config: serde_json::Value) -> Result<System1Config, String> {
    let kind = config
        .as_object_mut()
        .and_then(|fields| fields.remove("kind"));
    // An error of serde names a field and not a value, so it does not show the key.
    let text = |error: serde_json::Error| error.to_string();
    match kind.as_ref().map(serde_json::Value::as_str) {
        None | Some(Some("jev")) => {
            let jev: JevEndpoint = serde_json::from_value(config).map_err(text)?;
            jev.into_config().map(System1Config::Jev)
        }
        Some(Some("openai")) => {
            let llm: LlmEndpoint = serde_json::from_value(config).map_err(text)?;
            if llm.task_temperature.is_some() {
                return Err("`task_temperature` is not a key of a System 1 config".into());
            }
            llm.into_config().map(System1Config::OpenAi)
        }
        Some(_) => Err("`kind` must be `jev` or `openai`".into()),
    }
}

/// The embedding client, and the two values of the hybrid retriever.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmbedEndpoint {
    api_key: String,
    model_id: String,
    base_url: Option<String>,
    dimensions: Option<u32>,
    rrf_k: Option<f64>,
    min_cosine: Option<f64>,
    requests_per_second: Option<u32>,
    max_concurrency: Option<usize>,
    max_retries: Option<u32>,
    timeout_seconds: Option<u64>,
}

impl EmbedEndpoint {
    /// The client configuration, and a function that sets the values of a retriever.
    pub fn into_config<E>(
        self,
    ) -> Result<(EmbedConfig, impl FnOnce(&mut HybridRetriever<E>)), String> {
        let mut config = EmbedConfig::new(self.api_key, self.model_id);
        if let Some(base_url) = self.base_url {
            config.base_url = base_url;
        }
        config.dimensions = checked(
            "dimensions",
            self.dimensions,
            |dimensions| dimensions > 0,
            "more than 0",
        )?;
        if let Some(requests_per_second) = self.requests_per_second {
            config.requests_per_second = rate(requests_per_second)?;
        }
        if let Some(max_concurrency) = self.max_concurrency {
            config.max_concurrency = concurrency(max_concurrency)?;
        }
        if let Some(max_retries) = self.max_retries {
            config.max_retries = max_retries;
        }
        if let Some(seconds) = self.timeout_seconds {
            config.timeout = Duration::from_secs(seconds);
        }
        let finite = |rrf_k: f64| rrf_k >= 0.0 && rrf_k.is_finite();
        let rrf_k = checked("rrf_k", self.rrf_k, finite, "0 or more")?;
        let cosine = |limit: f64| (-1.0..=1.0).contains(&limit);
        let min_cosine = checked("min_cosine", self.min_cosine, cosine, "in [-1, 1]")?;
        Ok((config, move |retriever: &mut HybridRetriever<E>| {
            retriever.rrf_k = rrf_k.unwrap_or(retriever.rrf_k);
            retriever.min_cosine = min_cosine.unwrap_or(retriever.min_cosine);
        }))
    }
}

fn rate(requests_per_second: u32) -> Result<NonZeroU32, String> {
    NonZeroU32::new(requests_per_second)
        .ok_or_else(|| "requests_per_second must be more than 0".to_string())
}

// With no permit, each call waits forever.
fn concurrency(max_concurrency: usize) -> Result<usize, String> {
    if max_concurrency == 0 {
        return Err("max_concurrency must be more than 0".into());
    }
    Ok(max_concurrency)
}

impl JevEndpoint {
    pub fn into_config(self) -> Result<JevConfig, String> {
        let mut config = JevConfig::new(self.api_key);
        if let Some(model_id) = self.model_id {
            config.model = model_id;
        }
        if let Some(base_url) = self.base_url {
            config.base_url = base_url;
        }
        if let Some(requests_per_second) = self.requests_per_second {
            config.requests_per_second = rate(requests_per_second)?;
        }
        if let Some(max_concurrency) = self.max_concurrency {
            config.max_concurrency = concurrency(max_concurrency)?;
        }
        if let Some(max_retries) = self.max_retries {
            config.max_retries = max_retries;
        }
        if let Some(seconds) = self.timeout_seconds {
            config.timeout = Duration::from_secs(seconds);
        }
        Ok(config)
    }
}

impl LlmEndpoint {
    pub fn into_config(self) -> Result<LlmConfig, String> {
        let mut config = LlmConfig::new(self.api_key, self.model_id);
        if let Some(base_url) = self.base_url {
            config.base_url = base_url;
        }
        if let Some(task_temperature) = self.task_temperature {
            config.task_temperature = task_temperature;
        }
        if let Some(extra_body) = self.extra_body {
            config.extra_body = extra_body;
        }
        if let Some(requests_per_second) = self.requests_per_second {
            config.requests_per_second = rate(requests_per_second)?;
        }
        if let Some(max_concurrency) = self.max_concurrency {
            config.max_concurrency = concurrency(max_concurrency)?;
        }
        if let Some(max_retries) = self.max_retries {
            config.max_retries = max_retries;
        }
        if let Some(seconds) = self.timeout_seconds {
            config.timeout = Duration::from_secs(seconds);
        }
        Ok(config)
    }
}

/// One fact of `ingest_batch`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FactSpec {
    text: String,
    source: String,
    event_time: i64,
    trust: Option<f64>,
    relate: Option<bool>,
}

impl FactSpec {
    pub fn into_fact(self) -> NewFact {
        NewFact {
            text: self.text,
            source: self.source,
            timestamp: self.event_time,
            trust: self.trust.unwrap_or(1.0),
            relate: self.relate.unwrap_or(true),
        }
    }
}

/// Each key that is not given keeps the default of `EngineConfig`.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Thresholds {
    ingest_top_k: Option<usize>,
    edge_threshold: Option<f64>,
    contradicts_threshold: Option<f64>,
    conflict_threshold: Option<f64>,
    supersedes_min: Option<f64>,
    early_cutoff_threshold: Option<f64>,
    rule_routing_threshold: Option<f64>,
    conflict_recency_margin: Option<f64>,
    context_top_k: Option<usize>,
    recency_half_life: Option<i64>,
    ucb_beta: Option<f64>,
    /// If given, the rule reward uses an exponential moving average with this alpha.
    ema_alpha: Option<f64>,
    rollout_branches: Option<u32>,
    curator_tries: Option<u32>,
    gate_edits: Option<bool>,
    probe_rules: Option<bool>,
    eval_runs: Option<u32>,
    min_gain: Option<f64>,
}

/// A value that is given must obey `permitted`. The comparisons are false for `NaN`.
fn checked<T: Copy + std::fmt::Display>(
    name: &str,
    value: Option<T>,
    permitted: impl Fn(T) -> bool,
    range: &str,
) -> Result<Option<T>, String> {
    match value {
        Some(value) if !permitted(value) => Err(format!("{name} is {value}: it must be {range}")),
        value => Ok(value),
    }
}

fn unit(name: &str, value: Option<f64>, default: f64) -> Result<f64, String> {
    let in_unit = |value| (0.0..=1.0).contains(&value);
    Ok(checked(name, value, in_unit, "in [0, 1]")?.unwrap_or(default))
}

impl Thresholds {
    pub fn into_config(self) -> Result<EngineConfig, String> {
        let default = EngineConfig::default();
        let ucb_beta = checked(
            "ucb_beta",
            self.ucb_beta,
            |beta| beta >= 0.0 && beta.is_finite(),
            "0 or more",
        )?;
        let half_life = checked(
            "recency_half_life",
            self.recency_half_life,
            |seconds| seconds > 0,
            "more than 0",
        )?;
        let alpha = checked(
            "ema_alpha",
            self.ema_alpha,
            |alpha| alpha > 0.0 && alpha <= 1.0,
            "more than 0 and not more than 1",
        )?;
        let branches = checked(
            "rollout_branches",
            self.rollout_branches,
            |branches| branches >= 1,
            "1 or more",
        )?;
        let eval_runs = checked("eval_runs", self.eval_runs, |runs| runs >= 1, "1 or more")?;
        Ok(EngineConfig {
            ingest_top_k: self.ingest_top_k.unwrap_or(default.ingest_top_k),
            edge_threshold: unit(
                "edge_threshold",
                self.edge_threshold,
                default.edge_threshold,
            )?,
            contradicts_threshold: unit(
                "contradicts_threshold",
                self.contradicts_threshold,
                default.contradicts_threshold,
            )?,
            conflict_threshold: unit(
                "conflict_threshold",
                self.conflict_threshold,
                default.conflict_threshold,
            )?,
            supersedes_min: unit(
                "supersedes_min",
                self.supersedes_min,
                default.supersedes_min,
            )?,
            early_cutoff_threshold: unit(
                "early_cutoff_threshold",
                self.early_cutoff_threshold,
                default.early_cutoff_threshold,
            )?,
            rule_routing_threshold: unit(
                "rule_routing_threshold",
                self.rule_routing_threshold,
                default.rule_routing_threshold,
            )?,
            conflict_recency_margin: unit(
                "conflict_recency_margin",
                self.conflict_recency_margin,
                default.conflict_recency_margin,
            )?,
            context_top_k: self.context_top_k.unwrap_or(default.context_top_k),
            recency_half_life: half_life.or(default.recency_half_life),
            ucb_beta: ucb_beta.unwrap_or(default.ucb_beta),
            estimator: alpha.map_or(default.estimator, |alpha| RewardEstimator::Ema { alpha }),
            rollout_branches: branches.unwrap_or(default.rollout_branches),
            curator_tries: self.curator_tries.unwrap_or(default.curator_tries),
            gate_edits: self.gate_edits.unwrap_or(default.gate_edits),
            probe_rules: self.probe_rules.unwrap_or(default.probe_rules),
            eval_runs: eval_runs.unwrap_or(default.eval_runs),
            min_gain: unit("min_gain", self.min_gain, default.min_gain)?,
        })
    }
}

/// The answers of the mock oracles. Each list is empty if it is not given.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MockTables {
    /// `[new_fact, candidate, class]`. The class is `supports`, `contradicts`,
    /// `supersedes` or `unrelated`.
    edges: Vec<(String, String, String)>,
    /// `[old_text, new_text, probability]`.
    equivalences: Vec<(String, String, f64)>,
    /// `[old_text, new_text]` for a rebuild of a derived memory.
    rewrites: Vec<(String, String)>,
    /// `[rule_text, probability]`.
    routes: Vec<(String, f64)>,
    /// `[step_text, score]`.
    step_scores: Vec<(String, f64)>,
    /// `[context_part, answer]`. A task run gives the answer of the first pair whose
    /// first text is in the context of the run.
    task_answers: Vec<(String, String)>,
    edits: Vec<EditSpec>,
    /// `[text, vector]`. With this key, the engine uses the hybrid retriever. A text
    /// that is not in the list gets a vector of zeros.
    embeddings: Option<Vec<(String, Vec<f32>)>>,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum EditSpec {
    Add { text: String },
    Replace { rule: String, text: String },
    Retire { rule: String },
}

impl MockTables {
    pub fn into_mocks(self) -> Result<(MockSystem1, MockSystem2, Option<MockEmbedder>), String> {
        let mut system1 = MockSystem1::default();
        for (new_fact, candidate, class) in &self.edges {
            let class = match class.as_str() {
                "supports" => EdgeClass::Supports,
                "contradicts" => EdgeClass::Contradicts,
                "supersedes" => EdgeClass::Supersedes,
                "unrelated" => EdgeClass::Unrelated,
                other => return Err(format!("`{other}` is not an edge class")),
            };
            system1 = system1.edge(new_fact, candidate, class);
        }
        for (old_text, new_text, probability) in &self.equivalences {
            system1 = system1.equivalent(old_text, new_text, *probability);
        }
        for (rule_text, probability) in &self.routes {
            system1 = system1.route(rule_text, *probability);
        }
        for (step_text, score) in &self.step_scores {
            system1 = system1.score(step_text, *score);
        }

        let mut system2 = MockSystem2::default();
        for (old_text, new_text) in &self.rewrites {
            system2 = system2.rewrite(old_text, new_text);
        }
        for edit in self.edits {
            system2 = system2.edit(match edit {
                EditSpec::Add { text } => RuleEdit::Add { text },
                EditSpec::Replace { rule, text } => RuleEdit::Replace {
                    rule: node_id(&rule)?,
                    text,
                },
                EditSpec::Retire { rule } => RuleEdit::Retire {
                    rule: node_id(&rule)?,
                },
            });
        }
        let answers = self.task_answers;
        system2 = system2.task(move |context, _, _| TaskResult {
            steps: vec!["mock step".into()],
            answer: answers
                .iter()
                .find(|(part, _)| context.contains(part.as_str()))
                .map_or_else(|| "mock answer".into(), |(_, answer)| answer.clone()),
        });
        let embedder = self.embeddings.map(|vectors| {
            let embedder = MockEmbedder::default();
            vectors.iter().fold(embedder, |embedder, (text, vector)| {
                embedder.vector(text, vector)
            })
        });
        Ok((system1, system2, embedder))
    }
}

fn node_id(text: &str) -> Result<NodeId, String> {
    text.parse()
        .map_err(|_| format!("`{text}` is not a node id"))
}
