//! Client for Jev, the System 1 oracle from `TypeSafe`. API reference:
//! <https://docs.typesafe.ai/api/system-one.md>

use std::num::NonZeroU32;
use std::time::Duration;

use futures::future::try_join_all;
use serde_json::{Value, json};

use crate::http::{Sender, invalid};
use crate::oracle::{EdgeClassification, OracleError, System1Oracle};

// A change to a prompt below changes the answers. Increase this then: it is part of each
// cache key, so old answers are not read for the new prompts.
const PROMPT_SET: &str = "prompts-4";

// A request has a limit of 64k tokens, and it has no limit for the number of questions.
// The questions of one call go into requests of this size or less.
// ponytail: four bytes for each token is an estimate. Use a tokenizer if a request is
// refused for its size.
const REQUEST_TOKENS: usize = 48_000;
// ponytail: a probe at this rate got no refusal (1610 requests). The limit of an
// account is higher or lower: set `requests_per_second` to it.
const DEFAULT_RATE: NonZeroU32 = NonZeroU32::new(12).unwrap();
// These two names point to a different model after each release.
const ALIASES: [&str; 2] = ["jev-latest", "jev-preview"];
const SCORE_LEVELS: [&str; 4] = [
    "The step is wrong or works against the goal.",
    "The step does not help the goal.",
    "The step helps the goal a little.",
    "The step is a clear and correct move to the goal.",
];

pub struct JevConfig {
    pub api_key: String,
    /// A versioned id such as `jev-1.16.0`. An alias such as `jev-latest` is rejected.
    pub model: String,
    pub base_url: String,
    pub requests_per_second: NonZeroU32,
    pub max_concurrency: usize,
    /// Retries after a rate limit, an overload or a server error.
    pub max_retries: u32,
    pub timeout: Duration,
}

impl JevConfig {
    pub fn new(api_key: impl Into<String>) -> Self {
        Self {
            api_key: api_key.into(),
            model: "jev-1.16.0".into(),
            base_url: "https://api.typesafe.ai".into(),
            requests_per_second: DEFAULT_RATE,
            max_concurrency: 8,
            max_retries: 4,
            timeout: Duration::from_secs(60),
        }
    }
}

/// Sends the questions of one call in one request, because Jev reads the state one time
/// for all questions of a request.
pub struct TypeSafeJevClient {
    sender: Sender,
    model: String,
    url: String,
    version: String,
}

impl TypeSafeJevClient {
    pub fn new(config: JevConfig) -> Result<Self, OracleError> {
        if ALIASES.contains(&config.model.as_str()) {
            return Err(OracleError::UnpinnedModel(config.model));
        }
        Ok(Self {
            sender: Sender::new(
                config.api_key,
                config.requests_per_second,
                config.max_concurrency,
                config.max_retries,
                config.timeout,
            )?,
            url: format!("{}/v1/systemone", config.base_url.trim_end_matches('/')),
            version: format!("{}+{PROMPT_SET}", config.model),
            model: config.model,
        })
    }

    /// One answer for each question, in the order of the questions.
    async fn ask_all(&self, state: &Value, questions: &[Value]) -> Result<Vec<Value>, OracleError> {
        let requests = batches(state, questions)
            .into_iter()
            .map(|chunk| async move {
                let body = request_body(&self.model, state, chunk);
                let response = self.sender.post_json(&self.url, &body).await?;
                answers(&response, &self.model, chunk.len())
            });
        Ok(try_join_all(requests).await?.concat())
    }

    async fn ask(&self, state: &Value, question: Value) -> Result<Value, OracleError> {
        let answer = self.ask_all(state, &[question]).await?.pop();
        answer.ok_or_else(|| invalid("no answer to the question"))
    }
}

impl System1Oracle for TypeSafeJevClient {
    fn version(&self) -> &str {
        &self.version
    }

    // In the two batch calls, the state has only the text that all questions share. Each
    // item is in its own question. Thus the answer for an item does not change with the
    // other items of the request, and it can go into the cache alone.
    async fn classify_edges(
        &self,
        new_fact: &str,
        candidates: &[String],
    ) -> Result<Vec<EdgeClassification>, OracleError> {
        let state = json!({ "new_statement": new_fact });
        let questions: Vec<Value> = candidates
            .iter()
            .map(|candidate| {
                json!({
                    "type": "choice",
                    "instructions": {
                        "question": "How does `new_statement` relate to `existing_statement`?",
                        "existing_statement": candidate,
                    },
                    "criteria": {
                        "supports": "The new statement agrees with the existing statement in each detail, or it is evidence for it.",
                        "contradicts": "The two statements cannot be true at the same time, and they are not two values of one attribute at different times.",
                        "supersedes": "The two statements give different values for the same attribute of the same person or thing. The new statement is later, so its value replaces the value of the existing statement. A value for a different person or a different thing does not supersede. The user and a person with a name are different persons.",
                        "unrelated": "The two statements are about different things, or the two can be true at the same time and one is not evidence for the other. The same attribute of a different person or a different thing is unrelated. A statement about the user and a statement about a person with a name are about different persons, so they are unrelated.",
                    },
                })
            })
            .collect();
        let answers = self.ask_all(&state, &questions).await?;
        answers.iter().map(edge_classification).collect()
    }

    async fn semantic_equivalent(
        &self,
        old_text: &str,
        new_text: &str,
    ) -> Result<f64, OracleError> {
        let state = json!({ "first_text": old_text, "second_text": new_text });
        let question = json!({
            "type": "noul",
            "instructions": "Do `first_text` and `second_text` have the same meaning?",
            "criteria": {
                "true": "A reader gets the same facts and the same conclusion from each text. Different words are permitted.",
                "false": "One text has a fact, a value or a conclusion that the other text does not have.",
            },
        });
        noul(&self.ask(&state, question).await?)
    }

    async fn route_rules(
        &self,
        compact_state: &str,
        rule_texts: &[String],
    ) -> Result<Vec<f64>, OracleError> {
        let state = json!({ "situation": compact_state });
        let questions: Vec<Value> = rule_texts
            .iter()
            .map(|rule| {
                json!({
                    "type": "noul",
                    "instructions": { "question": "Does `rule` apply to `situation`?", "rule": rule },
                    "criteria": {
                        "true": "The rule is about this situation. To use it changes or improves the result.",
                        "false": "The rule is about a different situation or has no effect here.",
                    },
                })
            })
            .collect();
        let answers = self.ask_all(&state, &questions).await?;
        answers.iter().map(noul).collect()
    }

    async fn score_steps(&self, goal: &str, steps: &[String]) -> Result<Vec<f64>, OracleError> {
        let state = json!({ "goal": goal });
        let questions: Vec<Value> = steps
            .iter()
            .map(|step| {
                json!({
                    "type": "score",
                    "instructions": { "question": "How much does `step` help to get to `goal`?", "step": step },
                    "criteria": SCORE_LEVELS,
                })
            })
            .collect();
        let answers = self.ask_all(&state, &questions).await?;
        answers.iter().map(score).collect()
    }
}

/// The questions in groups, each for one request. A question that is larger than a
/// request goes alone.
fn batches<'a>(state: &Value, questions: &'a [Value]) -> Vec<&'a [Value]> {
    let tokens = |value: &Value| value.to_string().len().div_ceil(4);
    let budget = REQUEST_TOKENS.saturating_sub(tokens(state));
    let mut groups = Vec::new();
    let (mut start, mut used) = (0, 0);
    for (at, question) in questions.iter().enumerate() {
        let cost = tokens(question);
        if at > start && used + cost > budget {
            groups.push(&questions[start..at]);
            (start, used) = (at, 0);
        }
        used += cost;
    }
    if start < questions.len() {
        groups.push(&questions[start..]);
    }
    groups
}

fn question_id(index: usize) -> String {
    format!("q{index}")
}

fn request_body(model: &str, state: &Value, questions: &[Value]) -> Value {
    let questions: serde_json::Map<String, Value> = questions
        .iter()
        .enumerate()
        .map(|(index, question)| (question_id(index), question.clone()))
        .collect();
    json!({ "model": model, "state": state, "questions": questions })
}

/// The answers to the `count` questions of a request, in the order of the questions. An
/// answer from a different model than the pinned one is an error: it would go into the
/// cache under the wrong version.
fn answers(response: &str, model: &str, count: usize) -> Result<Vec<Value>, OracleError> {
    let body: Value = serde_json::from_str(response).map_err(invalid)?;
    let answered_by = body["model"].as_str().unwrap_or_default();
    if answered_by != model {
        return Err(invalid(format!(
            "model `{answered_by}` answered, not `{model}`"
        )));
    }
    (0..count)
        .map(|index| {
            body["answers"]
                .get(question_id(index))
                .cloned()
                .ok_or_else(|| invalid(format!("no answer to question {index}")))
        })
        .collect()
}

fn noul(answer: &Value) -> Result<f64, OracleError> {
    probability(&answer["noul"], "noul")
}

fn edge_classification(answer: &Value) -> Result<EdgeClassification, OracleError> {
    let of = |class: &str| probability(&answer["probabilities"][class], class);
    Ok(EdgeClassification {
        supports: of("supports")?,
        contradicts: of("contradicts")?,
        supersedes: of("supersedes")?,
        unrelated: of("unrelated")?,
    })
}

/// The score divided by the highest level, so that the result is in `[0, 1]`.
fn score(answer: &Value) -> Result<f64, OracleError> {
    let top = f64::from(u8::try_from(SCORE_LEVELS.len() - 1).expect("four levels"));
    match answer["score"].as_f64() {
        Some(score) if (0.0..=top).contains(&score) => Ok(score / top),
        _ => Err(invalid(format!("score is {}", answer["score"]))),
    }
}

fn probability(value: &Value, name: &str) -> Result<f64, OracleError> {
    match value.as_f64() {
        Some(probability) if (0.0..=1.0).contains(&probability) => Ok(probability),
        _ => Err(invalid(format!("{name} is {value}, not a probability"))),
    }
}

#[cfg(test)]
mod tests;
