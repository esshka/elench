//! Client for System 1 on a server with the `OpenAI` chat completions API, for a caller
//! with no Jev key. A general model gives its own estimate of a probability: the value is
//! not calibrated as a Jev value is.

use std::sync::Mutex;

use futures::future::try_join_all;
use serde_json::{Value, json};

use super::{Chat, LlmConfig, LlmUsage, chat_body, content, object, validate};
use crate::http::{Sender, invalid};
use crate::oracle::{EdgeClassification, OracleError, System1Oracle};

// The client kind keeps these cache entries apart from the System 2 entries of the same
// server and model.
const KIND: &str = "openai-s1";
// A change to a prompt below changes the answers. Increase this then: it is part of each
// cache key, so old answers are not read for the new prompts.
const PROMPT_SET: &str = "prompts-1";

const EDGE: &str = "You compare two statements. Give the probability of each relation of \
`new_statement` to `existing_statement`. The four probabilities must add up to 1. \
`supports`: the new statement agrees with the existing statement in each detail, or it is \
evidence for it. `contradicts`: the two statements cannot be true at the same time, and \
they are not two values of one attribute at different times. `supersedes`: the two \
statements are about the same subject and the same attribute, and they give different \
values. The new statement is later, so its value replaces the value of the existing \
statement. `unrelated`: the two statements are about different things, or the two can be \
true at the same time and one is not evidence for the other.";
const EQUIVALENT: &str = "Give the probability, from 0 to 1, that `first_text` and \
`second_text` have the same meaning. They have the same meaning if a reader gets the same \
facts and the same conclusion from each text. Different words are permitted. They do not \
have the same meaning if one text has a fact, a value or a conclusion that the other text \
does not have.";
const ROUTE: &str = "Give the probability, from 0 to 1, that `rule` applies to \
`situation`. The rule applies if it is about this situation and to use it changes or \
improves the result. It does not apply if it is about a different situation or if it has \
no effect here.";
const SCORE: &str = "Give a score from 0 to 1 for how much `step` helps to get to `goal`. \
0: the step is wrong or works against the goal. 0.33: the step does not help the goal. \
0.67: the step helps the goal a little. 1: the step is a clear and correct move to the \
goal.";

const EDGE_CLASSES: [&str; 4] = ["supports", "contradicts", "supersedes", "unrelated"];
// The four edge probabilities must add up to this value or more. A division by a lower
// sum makes a low probability high: 0.1 alone becomes 1.
const MIN_EDGE_SUM: f64 = 0.5;

/// Sends one request for each item of a call. Thus the answer for an item does not change
/// with the other items of the call, and it can go into the cache alone. The rate limit
/// and the concurrency limit of the configuration apply to these requests.
///
/// `task_temperature` of the configuration has no effect: each request has temperature 0.
pub struct OpenAiSystem1Client {
    usage: Mutex<LlmUsage>,
    sender: Sender,
    model: String,
    url: String,
    version: String,
    extra_body: serde_json::Map<String, Value>,
}

impl OpenAiSystem1Client {
    pub fn new(config: LlmConfig) -> Result<Self, OracleError> {
        validate(&config)?;
        let base_url = config.base_url.trim_end_matches('/');
        let mut version = format!("{KIND}+{PROMPT_SET}+{base_url}+{}", config.model);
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
            extra_body: config.extra_body,
        })
    }

    /// The token counts of the requests of this client, since it was made.
    pub fn usage(&self) -> LlmUsage {
        self.usage.lock().map(|usage| *usage).unwrap_or_default()
    }

    async fn ask(&self, question: Question) -> Result<Value, OracleError> {
        let body = chat_body(&self.model, &self.extra_body, &question.chat());
        let response = self.sender.post_json(&self.url, &body).await?;
        // An answer that is an error below was paid too.
        if let Ok(mut usage) = self.usage.lock() {
            usage.add(&response);
        }
        content(&response)
    }

    /// One number in `[0, 1]` for each item, in the order of the items.
    async fn ask_each<'a>(
        &self,
        items: &'a [String],
        field: &'static str,
        question: impl Fn(&'a str) -> Question,
    ) -> Result<Vec<f64>, OracleError> {
        let requests = items.iter().map(|item| {
            let question = question(item);
            async move { unit(&self.ask(question).await?, field) }
        });
        try_join_all(requests).await
    }
}

impl System1Oracle for OpenAiSystem1Client {
    fn version(&self) -> &str {
        &self.version
    }

    async fn classify_edges(
        &self,
        new_fact: &str,
        candidates: &[String],
    ) -> Result<Vec<EdgeClassification>, OracleError> {
        let requests = candidates.iter().map(|candidate| async move {
            let question = Question {
                system: EDGE,
                user: json!({ "new_statement": new_fact, "existing_statement": candidate }),
                schema_name: "edge",
                fields: &EDGE_CLASSES,
            };
            edge_classification(&self.ask(question).await?)
        });
        try_join_all(requests).await
    }

    async fn semantic_equivalent(
        &self,
        old_text: &str,
        new_text: &str,
    ) -> Result<f64, OracleError> {
        let question = Question {
            system: EQUIVALENT,
            user: json!({ "first_text": old_text, "second_text": new_text }),
            schema_name: "probability",
            fields: &["probability"],
        };
        unit(&self.ask(question).await?, "probability")
    }

    async fn route_rules(
        &self,
        compact_state: &str,
        rule_texts: &[String],
    ) -> Result<Vec<f64>, OracleError> {
        self.ask_each(rule_texts, "probability", |rule| Question {
            system: ROUTE,
            user: json!({ "situation": compact_state, "rule": rule }),
            schema_name: "probability",
            fields: &["probability"],
        })
        .await
    }

    async fn score_steps(&self, goal: &str, steps: &[String]) -> Result<Vec<f64>, OracleError> {
        self.ask_each(steps, "score", |step| Question {
            system: SCORE,
            user: json!({ "goal": goal, "step": step }),
            schema_name: "score",
            fields: &["score"],
        })
        .await
    }
}

/// One request: the answer is an object with a number for each field.
struct Question {
    system: &'static str,
    user: Value,
    schema_name: &'static str,
    fields: &'static [&'static str],
}

impl Question {
    fn chat(&self) -> Chat<'_> {
        let fields: Vec<(&str, Value)> = self
            .fields
            .iter()
            .map(|field| (*field, json!({ "type": "number" })))
            .collect();
        Chat {
            system: self.system,
            user: self.user.clone(),
            schema_name: self.schema_name,
            schema: object(&fields),
            temperature: 0.0,
            seed: 0,
        }
    }
}

/// A strict schema cannot give a range to a number, so the client examines each value.
/// JSON has no `NaN` and no infinite number: such an answer is not read at all.
fn unit(answer: &Value, field: &str) -> Result<f64, OracleError> {
    match answer[field].as_f64() {
        Some(value) if (0.0..=1.0).contains(&value) => Ok(value),
        _ => Err(invalid(format!(
            "`{field}` is {}, not a number in [0, 1]",
            answer[field]
        ))),
    }
}

fn edge_classification(answer: &Value) -> Result<EdgeClassification, OracleError> {
    let [supports, contradicts, supersedes, unrelated] = EDGE_CLASSES;
    let values = [
        unit(answer, supports)?,
        unit(answer, contradicts)?,
        unit(answer, supersedes)?,
        unit(answer, unrelated)?,
    ];
    // The engine adds `supersedes` and `contradicts`. Four numbers that add up to more
    // than 1 would make an edge that no class supports, so they become a distribution.
    let sum: f64 = values.iter().sum();
    if sum < MIN_EDGE_SUM {
        return Err(invalid(format!(
            "the edge probabilities add up to {sum}, below {MIN_EDGE_SUM}"
        )));
    }
    let [supports, contradicts, supersedes, unrelated] = values.map(|value| value / sum);
    Ok(EdgeClassification {
        supports,
        contradicts,
        supersedes,
        unrelated,
    })
}

#[cfg(test)]
mod tests;
