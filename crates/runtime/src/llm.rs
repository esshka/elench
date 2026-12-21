//! Client for System 2: a server with the `OpenAI` chat completions API and structured
//! outputs (`response_format` with a JSON schema).

use std::num::NonZeroU32;
use std::sync::Mutex;
use std::time::Duration;

use elench_core::NodeId;
use serde_json::{Value, json};

use crate::http::{DEFAULT_RATE, Sender, invalid};
use crate::oracle::{
    Decoding, Dependency, OracleError, RecomputedDerived, RejectedEdits, RuleEdit, RuleView,
    System2Oracle, TaskResult,
};

mod system1;

pub use system1::OpenAiSystem1Client;

// A change to a prompt below changes the answers. Increase this then: it is part of each
// cache key, so old answers are not read for the new prompts.
const PROMPT_SET: &str = "prompts-5";
// The fields of a request that the client sets. `extra_body` cannot have them.
const CLIENT_FIELDS: [&str; 5] = [
    "model",
    "temperature",
    "seed",
    "messages",
    "response_format",
];

const RECOMPUTE: &str = "You keep a memory of conclusions. A conclusion was made from evidence, \
and some of that evidence changed. Write the conclusion again so that it is true for the \
current evidence. If the meaning does not change, keep the old words. In `cited`, give the \
index of each evidence item that the new conclusion uses.";
const RECOMPUTE_FROM_READS: &str = "You keep a memory of conclusions. A conclusion was \
made from evidence, and some items changed. `used` is the evidence that the old conclusion \
uses. `only_read` has other items that its author read before. Most of them are about a \
different subject or a different person. Write the conclusion again so that it is true for \
the current items. It must be about the same subject and have the same parts as the old \
conclusion. Do not add a part, a cost or a person from `only_read`. The author can also \
forget to name a source: use an item of `only_read` only if the old conclusion cannot come \
from `used` alone, or if the item gives the current value of something that the old \
conclusion says. If no item changes the meaning, give the old words again. Give only the \
conclusion, in the style of the old one, with no calculation and no explanation. In \
`cited`, give the index of each item that the new conclusion uses.";
const TASK: &str = "Do the task. Use the rules and the facts in `context`. Give your work \
as short steps in `steps`, then the result in `answer`.";
const CURATE: &str = "You keep a playbook of rules for an agent. `evidence` shows runs of one \
task: the goal, and for each run its steps, its answer and its result score. The first run \
is deterministic, and its score is the score of the playbook. The other runs are samples of \
the same task. Compare a run with a high score with a run with a low score, and find where \
they go different ways. Each rule has an index, its text, its number of trials and `lcb`, a \
careful estimate of its value. Give a small number of edits that make the low-score way less \
likely. The agent that uses the playbook gets only the task and its context. It does not \
get the goal, the scores or these runs, so a rule must not refer to them. A rule must be \
general: it must help with other tasks of the same kind, and it must not have the answer of \
this task in it. `add` makes a new rule. `replace` gives a rule a \
better text. `retire` removes a rule that makes the runs worse, or that has a low `lcb` after \
many trials. For `retire`, give an empty `text`. Give no edit if the playbook is good. \
`rejected` has the edits of your earlier tries for this task that were not kept, each with \
its reason. Give different edits, or no edit.";

pub struct LlmConfig {
    pub api_key: String,
    /// The caller must give a pinned model id. The client cannot find out from a name
    /// if it can move: `llama3:latest` on a local server and a dated id with `preview`
    /// are pinned.
    pub model: String,
    /// The URL before `/chat/completions`.
    pub base_url: String,
    pub requests_per_second: NonZeroU32,
    pub max_concurrency: usize,
    pub max_retries: u32,
    pub timeout: Duration,
    /// For the sample runs of `execute_task` only, so that different branches give
    /// different runs. The other calls use temperature 0.
    pub task_temperature: f64,
    /// Fields that go into each request body with no change, for an option that only one
    /// server has (for example `provider` on `OpenRouter`). They are part of the version.
    pub extra_body: serde_json::Map<String, Value>,
}

impl LlmConfig {
    pub fn new(api_key: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            api_key: api_key.into(),
            model: model.into(),
            base_url: "https://api.openai.com/v1".into(),
            requests_per_second: DEFAULT_RATE,
            max_concurrency: 4,
            max_retries: 4,
            timeout: Duration::from_secs(120),
            task_temperature: 0.7,
            extra_body: serde_json::Map::new(),
        }
    }
}

/// The sums of the `usage` fields of the answers that a client got from its server. An
/// answer that comes from a cache makes no request, so it is not in the sums.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LlmUsage {
    pub calls: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    /// A part of `completion_tokens`.
    pub reasoning_tokens: u64,
    /// In dollars. Zero for a server that does not give it.
    pub cost: f64,
}

impl LlmUsage {
    fn add(&mut self, response: &str) {
        let body: Value = serde_json::from_str(response).unwrap_or_default();
        let usage = &body["usage"];
        self.calls += 1;
        self.prompt_tokens += usage["prompt_tokens"].as_u64().unwrap_or(0);
        self.completion_tokens += usage["completion_tokens"].as_u64().unwrap_or(0);
        self.reasoning_tokens += usage["completion_tokens_details"]["reasoning_tokens"]
            .as_u64()
            .unwrap_or(0);
        self.cost += usage["cost"].as_f64().unwrap_or(0.0);
    }
}

pub struct OpenAiCompatClient {
    usage: Mutex<LlmUsage>,
    sender: Sender,
    model: String,
    url: String,
    version: String,
    task_temperature: f64,
    extra_body: serde_json::Map<String, Value>,
}

impl OpenAiCompatClient {
    pub fn new(config: LlmConfig) -> Result<Self, OracleError> {
        validate(&config)?;
        let base_url = config.base_url.trim_end_matches('/');
        // Each setting that can change an answer is in the version, and thus in each
        // cache key: the model, the prompts, the server, the temperature of the task
        // runs and the extra fields.
        let mut version = format!(
            "{}+{PROMPT_SET}+{base_url}+t{}",
            config.model, config.task_temperature
        );
        if !config.extra_body.is_empty() {
            version.push('+');
            version.push_str(&Value::Object(config.extra_body.clone()).to_string());
        }
        Ok(Self {
            usage: Mutex::default(),
            sender: Sender::new(
                config.api_key,
                config.requests_per_second,
                config.max_concurrency,
                config.max_retries,
                config.timeout,
            )?,
            url: format!("{base_url}/chat/completions"),
            version,
            model: config.model,
            task_temperature: config.task_temperature,
            extra_body: config.extra_body,
        })
    }

    /// The token counts of the requests of this client, since it was made.
    pub fn usage(&self) -> LlmUsage {
        self.usage.lock().map(|usage| *usage).unwrap_or_default()
    }

    async fn chat(&self, request: &Chat<'_>) -> Result<Value, OracleError> {
        let body = chat_body(&self.model, &self.extra_body, request);
        let response = self.sender.post_json(&self.url, &body).await?;
        // An answer that is an error below was paid too.
        if let Ok(mut usage) = self.usage.lock() {
            usage.add(&response);
        }
        content(&response)
    }
}

impl System2Oracle for OpenAiCompatClient {
    fn version(&self) -> &str {
        &self.version
    }

    async fn recompute_derived(
        &self,
        context: &str,
        old_derived: &str,
        updated_deps: &[Dependency],
    ) -> Result<RecomputedDerived, OracleError> {
        let evidence: Vec<Value> = updated_deps
            .iter()
            .enumerate()
            .map(|(index, dep)| json!({ "index": index, "text": dep.text }))
            .collect();
        let answer = self
            .chat(&Chat {
                system: RECOMPUTE,
                user: json!({ "changes": context, "old_conclusion": old_derived, "evidence": evidence }),
                schema_name: "conclusion",
                schema: object(&[("text", string()), ("cited", array(&json!({ "type": "integer" })))]),
                temperature: 0.0,
                seed: 0,
            })
            .await?;
        recomputed(&answer, updated_deps)
    }

    async fn recompute_from_reads(
        &self,
        context: &str,
        old_derived: &str,
        used: &[Dependency],
        only_read: &[Dependency],
    ) -> Result<RecomputedDerived, OracleError> {
        let request = from_reads(context, old_derived, used, only_read);
        let answer = self.chat(&request).await?;
        recomputed(&answer, &[used, only_read].concat())
    }

    async fn execute_task(
        &self,
        context_prompt: &str,
        query: &str,
        decoding: Decoding,
    ) -> Result<TaskResult, OracleError> {
        let (temperature, seed) = match decoding {
            Decoding::Deterministic => (0.0, 0),
            Decoding::Sample(branch) => (self.task_temperature, branch),
            Decoding::Repeat(run) => (0.0, run),
        };
        let answer = self
            .chat(&Chat {
                system: TASK,
                user: json!({ "context": context_prompt, "task": query }),
                schema_name: "task_result",
                schema: object(&[("steps", array(&string())), ("answer", string())]),
                temperature,
                seed,
            })
            .await?;
        task_result(&answer)
    }

    async fn curate_rules(
        &self,
        evidence: &str,
        rules: &[RuleView],
        rejected: &[RejectedEdits],
    ) -> Result<Vec<RuleEdit>, OracleError> {
        let playbook: Vec<Value> = rules
            .iter()
            .enumerate()
            .map(|(index, rule)| {
                json!({ "index": index, "text": rule.text, "trials": rule.trials, "lcb": rule.lcb })
            })
            .collect();
        let edit = object(&[
            (
                "op",
                json!({ "type": "string", "enum": ["add", "replace", "retire"] }),
            ),
            ("rule", json!({ "type": ["integer", "null"] })),
            ("text", string()),
        ]);
        let answer = self
            .chat(&Chat {
                system: CURATE,
                user: json!({
                    "evidence": evidence,
                    "rules": playbook,
                    "rejected": rejected_edits(rejected, rules),
                }),
                schema_name: "rule_edits",
                schema: object(&[("edits", array(&edit))]),
                temperature: 0.0,
                seed: 0,
            })
            .await?;
        rule_edits(&answer, rules)
    }
}

fn validate(config: &LlmConfig) -> Result<(), OracleError> {
    if config.model.trim().is_empty() {
        return Err(OracleError::Config("the model id is empty".into()));
    }
    if let Some(name) = CLIENT_FIELDS
        .iter()
        .find(|name| config.extra_body.contains_key(**name))
    {
        return Err(OracleError::Config(format!(
            "`extra_body` cannot have `{name}`: the client sets that field"
        )));
    }
    Ok(())
}

struct Chat<'a> {
    system: &'a str,
    user: Value,
    schema_name: &'a str,
    schema: Value,
    temperature: f64,
    seed: u32,
}

fn chat_body(model: &str, extra: &serde_json::Map<String, Value>, request: &Chat<'_>) -> Value {
    let mut body = json!({
        "model": model,
        "temperature": request.temperature,
        "seed": request.seed,
        "messages": [
            { "role": "system", "content": request.system },
            { "role": "user", "content": request.user.to_string() },
        ],
        "response_format": {
            "type": "json_schema",
            "json_schema": {
                "name": request.schema_name,
                "strict": true,
                "schema": request.schema,
            },
        },
    });
    // An extra field cannot replace a field of the client.
    if let Value::Object(fields) = &mut body {
        for (name, value) in extra {
            fields.entry(name.clone()).or_insert_with(|| value.clone());
        }
    }
    body
}

fn object(fields: &[(&str, Value)]) -> Value {
    let names: Vec<&str> = fields.iter().map(|(name, _)| *name).collect();
    let properties: serde_json::Map<String, Value> = fields
        .iter()
        .map(|(name, schema)| ((*name).to_string(), schema.clone()))
        .collect();
    json!({
        "type": "object",
        "properties": properties,
        "required": names,
        "additionalProperties": false,
    })
}

fn string() -> Value {
    json!({ "type": "string" })
}

fn array(items: &Value) -> Value {
    json!({ "type": "array", "items": items })
}

/// The JSON value that the model wrote as the text of its message.
fn content(response: &str) -> Result<Value, OracleError> {
    let body: Value = serde_json::from_str(response).map_err(invalid)?;
    let choice = &body["choices"][0];
    // A cut answer can be valid JSON with a part of the data, so it is an error.
    if let Some(reason @ ("length" | "content_filter")) = choice["finish_reason"].as_str() {
        return Err(invalid(format!(
            "the answer stopped early: `finish_reason` is `{reason}`"
        )));
    }
    if let Some(refusal) = choice["message"]["refusal"].as_str()
        && !refusal.is_empty()
    {
        return Err(invalid(format!("the model refused: {refusal}")));
    }
    let text = choice["message"]["content"]
        .as_str()
        .ok_or_else(|| invalid("the response has no message text"))?;
    serde_json::from_str(text).map_err(invalid)
}

/// The indexes go through the two lists, so that a citation has one meaning.
fn from_reads(
    context: &str,
    old_derived: &str,
    used: &[Dependency],
    only_read: &[Dependency],
) -> Chat<'static> {
    let items = |deps: &[Dependency], start: usize| -> Vec<Value> {
        deps.iter()
            .zip(start..)
            .map(|(dep, index)| json!({ "index": index, "text": dep.text }))
            .collect()
    };
    Chat {
        system: RECOMPUTE_FROM_READS,
        user: json!({
            "changes": context,
            "old_conclusion": old_derived,
            "used": items(used, 0),
            "only_read": items(only_read, used.len()),
        }),
        schema_name: "conclusion",
        schema: object(&[
            ("text", string()),
            ("cited", array(&json!({ "type": "integer" }))),
        ]),
        temperature: 0.0,
        seed: 0,
    }
}

fn recomputed(answer: &Value, deps: &[Dependency]) -> Result<RecomputedDerived, OracleError> {
    let cited_ids = list(answer, "cited")?
        .iter()
        .map(|index| item(deps, index).map(|dep| dep.id))
        .collect::<Result<Vec<NodeId>, _>>()?;
    // An error is not stored in the cache. A stored answer with no citation would make
    // each retry of the rebuild stop at the same place.
    if cited_ids.is_empty() {
        return Err(invalid("the conclusion cites no evidence"));
    }
    Ok(RecomputedDerived {
        text: text(answer, "text")?,
        cited_ids,
    })
}

fn task_result(answer: &Value) -> Result<TaskResult, OracleError> {
    let steps = list(answer, "steps")?
        .iter()
        .map(|step| step.as_str().map(str::to_string))
        .collect::<Option<Vec<String>>>()
        .ok_or_else(|| invalid("a step is not text"))?;
    Ok(TaskResult {
        steps,
        answer: text(answer, "answer")?,
    })
}

/// The edits of the earlier tries, with the index of each rule as the model got it.
fn rejected_edits(rejected: &[RejectedEdits], rules: &[RuleView]) -> Vec<Value> {
    let index = |id: &NodeId| rules.iter().position(|rule| rule.id == *id);
    rejected
        .iter()
        .map(|earlier| {
            let edits: Vec<Value> = earlier
                .edits
                .iter()
                .map(|edit| match edit {
                    RuleEdit::Add { text } => json!({ "op": "add", "text": text }),
                    RuleEdit::Replace { rule, text } => {
                        json!({ "op": "replace", "rule": index(rule), "text": text })
                    }
                    RuleEdit::Retire { rule } => json!({ "op": "retire", "rule": index(rule) }),
                })
                .collect();
            json!({ "edits": edits, "reason": earlier.reason })
        })
        .collect()
}

fn rule_edits(answer: &Value, rules: &[RuleView]) -> Result<Vec<RuleEdit>, OracleError> {
    list(answer, "edits")?
        .iter()
        .map(|edit| {
            let text = text(edit, "text")?;
            let operation = edit["op"].as_str();
            if text.trim().is_empty() && matches!(operation, Some("add" | "replace")) {
                return Err(invalid("a new rule has no text"));
            }
            match operation {
                Some("add") => Ok(RuleEdit::Add { text }),
                Some("replace") => Ok(RuleEdit::Replace {
                    rule: item(rules, &edit["rule"])?.id,
                    text,
                }),
                Some("retire") => Ok(RuleEdit::Retire {
                    rule: item(rules, &edit["rule"])?.id,
                }),
                _ => Err(invalid(format!("edit operation is {}", edit["op"]))),
            }
        })
        .collect()
}

fn text(value: &Value, field: &str) -> Result<String, OracleError> {
    match value[field].as_str() {
        Some(text) => Ok(text.to_string()),
        None => Err(invalid(format!("`{field}` is not text"))),
    }
}

fn list<'a>(value: &'a Value, field: &str) -> Result<&'a Vec<Value>, OracleError> {
    value[field]
        .as_array()
        .ok_or_else(|| invalid(format!("`{field}` is not a list")))
}

/// The model refers to an item by its index in the list that it got.
fn item<'a, T>(items: &'a [T], index: &Value) -> Result<&'a T, OracleError> {
    index
        .as_u64()
        .and_then(|index| usize::try_from(index).ok())
        .and_then(|index| items.get(index))
        .ok_or_else(|| invalid(format!("index {index} is not in the list")))
}

#[cfg(test)]
mod tests;
