use std::num::NonZeroU32;
use std::sync::Arc;

use elench_store::Store;

use super::*;
use crate::cache::Cached;
use crate::http::TestServer;
use crate::llm::OpenAiCompatClient;
use crate::oracle::{EdgeClass, System2Oracle};

const MODEL: &str = "small-model-2026-01-01";
const PARIS: &str = "The office is in Paris.";
const BERLIN: &str = "The office moved to Berlin.";
const CAT: &str = "The cat sleeps on the sofa.";

/// A chat completion with `message` as the text of the model.
fn completion(message: &str) -> String {
    json!({
        "choices": [{ "message": { "role": "assistant", "content": message } }],
        "usage": { "prompt_tokens": 100, "completion_tokens": 8 },
    })
    .to_string()
}

/// A model for the tests: an item with `Paris` in it gets 0.9, each other item gets 0.1.
fn model(request: &Value) -> String {
    let value = if user(request).to_string().contains("Paris") {
        0.9
    } else {
        0.1
    };
    let answer = match request["response_format"]["json_schema"]["name"].as_str() {
        Some("edge") => json!({
            "supports": 0.0, "contradicts": 0.1, "supersedes": value, "unrelated": 0.9 - value,
        }),
        Some("probability") => json!({ "probability": value }),
        _ => json!({ "score": value }),
    };
    completion(&answer.to_string())
}

fn config(url: &str) -> LlmConfig {
    let mut config = LlmConfig::new("key", MODEL);
    config.base_url = format!("{url}/v1");
    config.requests_per_second = NonZeroU32::MAX;
    config.max_retries = 0;
    config
}

fn client(server: &TestServer) -> OpenAiSystem1Client {
    OpenAiSystem1Client::new(config(&server.url)).unwrap()
}

/// The JSON value that the model got as its user message.
fn user(request: &Value) -> Value {
    serde_json::from_str(request["messages"][1]["content"].as_str().unwrap()).unwrap()
}

fn texts(items: &[&str]) -> Vec<String> {
    items.iter().map(ToString::to_string).collect()
}

fn assert_is_strict_with_numbers(request: &Value, name: &str, fields: &[&str]) {
    assert_eq!(request["model"], MODEL);
    assert_eq!(request["temperature"], 0.0);
    let format = &request["response_format"];
    assert_eq!(format["type"], "json_schema");
    assert_eq!(format["json_schema"]["name"], name);
    assert_eq!(format["json_schema"]["strict"], true);
    let schema = &format["json_schema"]["schema"];
    assert_eq!(schema["required"], json!(fields));
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(
        schema["properties"].as_object().unwrap().len(),
        fields.len()
    );
    for field in fields {
        assert_eq!(schema["properties"][field], json!({ "type": "number" }));
    }
}

#[test]
fn the_version_has_the_kind_the_prompt_set_the_server_and_the_model() {
    let version = |change: fn(&mut LlmConfig)| {
        let mut config = LlmConfig::new("key", MODEL);
        change(&mut config);
        OpenAiSystem1Client::new(config)
            .unwrap()
            .version()
            .to_string()
    };
    let default = version(|_| {});

    assert_eq!(
        default,
        "openai-s1+prompts-1+https://api.openai.com/v1+small-model-2026-01-01"
    );
    assert_eq!(version(|config| config.base_url.push('/')), default);
    assert_ne!(
        version(|config| config.base_url = "http://localhost:8000/v1".into()),
        default
    );
    let with_provider = version(|config| {
        config
            .extra_body
            .insert("provider".into(), json!({ "only": ["a"] }));
    });
    assert_eq!(
        with_provider,
        format!("{default}+{{\"provider\":{{\"only\":[\"a\"]}}}}")
    );
    // No request uses the task temperature, so it changes no answer.
    assert_eq!(version(|config| config.task_temperature = 0.2), default);
    // The System 2 client of the same server and model has other cache entries.
    let system2 = OpenAiCompatClient::new(LlmConfig::new("key", MODEL)).unwrap();
    assert_ne!(system2.version(), default);
}

#[test]
fn a_bad_configuration_is_an_error() {
    assert!(matches!(
        OpenAiSystem1Client::new(LlmConfig::new("key", " ")),
        Err(OracleError::Config(_))
    ));
    let mut config = LlmConfig::new("key", MODEL);
    config.extra_body.insert("temperature".into(), json!(1));
    assert!(matches!(
        OpenAiSystem1Client::new(config),
        Err(OracleError::Config(message)) if message.contains("temperature")
    ));
}

#[tokio::test]
async fn each_candidate_gets_one_strict_request_with_the_extra_body() {
    let server = TestServer::start(model);
    let mut config = config(&server.url);
    let provider = json!({ "require_parameters": true });
    config
        .extra_body
        .insert("provider".into(), provider.clone());
    let client = OpenAiSystem1Client::new(config).unwrap();

    let edges = client
        .classify_edges(BERLIN, &texts(&[PARIS, CAT]))
        .await
        .unwrap();

    assert_eq!(edges[0].best().0, EdgeClass::Supersedes);
    assert_eq!(edges[1].best().0, EdgeClass::Unrelated);
    let requests = server.requests();
    // The requests go at the same time, so the order of their arrival is not fixed.
    let mut candidates: Vec<String> = requests
        .iter()
        .map(|request| user(request)["existing_statement"].to_string())
        .collect();
    candidates.sort_unstable();
    assert_eq!(candidates, [format!("{CAT:?}"), format!("{PARIS:?}")]);
    for request in &requests {
        assert_is_strict_with_numbers(request, "edge", &EDGE_CLASSES);
        assert_eq!(request["provider"], provider);
        assert_eq!(request["messages"][0]["content"], EDGE);
        assert_eq!(user(request)["new_statement"], BERLIN);
    }
}

#[tokio::test]
async fn the_other_methods_send_their_texts_and_read_one_number() {
    let server = TestServer::start(model);
    let client = client(&server);

    let same = client.semantic_equivalent(PARIS, CAT).await.unwrap();
    assert!((same - 0.9).abs() < 1e-12);
    let request = &server.requests()[0];
    assert_is_strict_with_numbers(request, "probability", &["probability"]);
    assert_eq!(
        user(request),
        json!({ "first_text": PARIS, "second_text": CAT })
    );

    let rules = texts(&["Use metric units.", "Book a train to Paris early."]);
    let routed = client.route_rules("a trip", &rules).await.unwrap();
    assert_eq!(routed, vec![0.1, 0.9]);
    let steps = texts(&["Search for Paris.", "Guess a city."]);
    let scores = client
        .score_steps("Find the office.", &steps)
        .await
        .unwrap();
    assert_eq!(scores, vec![0.9, 0.1]);

    let requests = server.requests();
    assert_eq!(requests.len(), 5);
    for request in &requests[1..3] {
        assert_is_strict_with_numbers(request, "probability", &["probability"]);
        assert_eq!(user(request)["situation"], "a trip");
        assert!(rules.contains(&user(request)["rule"].as_str().unwrap().to_string()));
    }
    for request in &requests[3..] {
        assert_is_strict_with_numbers(request, "score", &["score"]);
        assert_eq!(user(request)["goal"], "Find the office.");
        assert!(steps.contains(&user(request)["step"].as_str().unwrap().to_string()));
    }

    let usage = client.usage();
    assert_eq!(
        (usage.calls, usage.prompt_tokens, usage.completion_tokens),
        (5, 500, 40)
    );
}

#[tokio::test]
async fn the_request_for_an_item_does_not_change_with_the_other_items() {
    let server = TestServer::start(model);
    let client = client(&server);

    let alone = client
        .route_rules("a trip", &texts(&[PARIS]))
        .await
        .unwrap();
    let last = client
        .route_rules("a trip", &texts(&[CAT, BERLIN, PARIS]))
        .await
        .unwrap();

    assert_eq!(last, vec![0.1, 0.1, alone[0]]);
    let requests = server.requests();
    let for_paris: Vec<&Value> = requests
        .iter()
        .filter(|request| user(request)["rule"] == PARIS)
        .collect();
    assert_eq!(for_paris.len(), 2);
    assert_eq!(for_paris[0], for_paris[1]);
    assert!(client.route_rules("a trip", &[]).await.unwrap().is_empty());
    assert_eq!(server.requests().len(), 4);
}

#[test]
fn a_value_that_is_not_in_the_unit_range_is_an_error() {
    for bad in [json!(1.5), json!(-0.1), json!("high"), Value::Null] {
        assert!(matches!(
            unit(&json!({ "probability": bad }), "probability"),
            Err(OracleError::InvalidAnswer(_))
        ));
    }
    assert!(unit(&json!({ "score": 0.5 }), "probability").is_err());
    assert!(unit(&json!([0.5]), "probability").is_err());
    assert!((unit(&json!({ "score": 1 }), "score").unwrap() - 1.0).abs() < 1e-12);

    let no_class = json!({ "supports": 0.5, "contradicts": 0.5, "supersedes": 0.0 });
    assert!(edge_classification(&no_class).is_err());
    let too_high = json!({ "supports": 0.5, "contradicts": 0.5, "supersedes": 2, "unrelated": 0 });
    assert!(edge_classification(&too_high).is_err());
    let all_zero = json!({ "supports": 0, "contradicts": 0, "supersedes": 0, "unrelated": 0 });
    assert!(edge_classification(&all_zero).is_err());
}

fn edge(supports: f64, contradicts: f64, supersedes: f64, unrelated: f64) -> Value {
    json!({
        "supports": supports, "contradicts": contradicts, "supersedes": supersedes,
        "unrelated": unrelated,
    })
}

#[test]
fn edge_probabilities_with_a_low_sum_are_an_error() {
    // A division by the sum 0.1 would give `contradicts` the probability 1.
    for low in [edge(0.0, 0.1, 0.0, 0.0), edge(0.1, 0.1, 0.1, 0.19)] {
        assert!(matches!(
            edge_classification(&low),
            Err(OracleError::InvalidAnswer(message)) if message.contains("below 0.5")
        ));
    }
    assert!(edge_classification(&edge(0.0, 0.5, 0.0, 0.0)).is_ok());
}

#[test]
fn the_edge_probabilities_become_a_distribution() {
    // The sums are 0.9, 1.2 and 2.
    for (answer, supersedes) in [
        (edge(0.1, 0.2, 0.45, 0.15), 0.5),
        (edge(0.1, 0.2, 0.6, 0.3), 0.5),
        (edge(0.2, 0.8, 0.8, 0.2), 0.4),
    ] {
        let found = edge_classification(&answer).unwrap();

        let sum = found.supports + found.contradicts + found.supersedes + found.unrelated;
        assert!((sum - 1.0).abs() < 1e-12, "{answer}");
        assert!((found.supersedes - supersedes).abs() < 1e-12, "{answer}");
        // The division keeps the ratio of two classes.
        let ratio = answer["contradicts"].as_f64().unwrap() / answer["supports"].as_f64().unwrap();
        assert!(
            (found.contradicts / found.supports - ratio).abs() < 1e-9,
            "{answer}"
        );
    }
}

#[tokio::test]
async fn an_answer_with_a_number_that_is_not_finite_is_an_error() {
    for text in [
        r#"{"probability": NaN}"#,
        r#"{"probability": Infinity}"#,
        r#"{"probability": 1e999}"#,
        r#"{"probability": 2}"#,
        "0.5",
    ] {
        let server = TestServer::start(move |_| completion(text));
        let client = client(&server);

        let same = client.semantic_equivalent("a", "b").await;
        assert!(matches!(same, Err(OracleError::InvalidAnswer(_))), "{text}");
        let routed = client.route_rules("state", &texts(&["a", "b"])).await;
        assert!(
            matches!(routed, Err(OracleError::InvalidAnswer(_))),
            "{text}"
        );
        let edges = client.classify_edges("new", &texts(&["old"])).await;
        assert!(
            matches!(edges, Err(OracleError::InvalidAnswer(_))),
            "{text}"
        );
        let scores = client.score_steps("goal", &texts(&["step"])).await;
        assert!(
            matches!(scores, Err(OracleError::InvalidAnswer(_))),
            "{text}"
        );
    }
}

#[tokio::test]
async fn a_cached_client_asks_the_server_one_time_for_each_item() {
    let server = TestServer::start(model);
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path().join("elench.redb")).unwrap());
    let oracle = Cached::new(client(&server), store);

    let first = oracle
        .classify_edges(BERLIN, &texts(&[PARIS]))
        .await
        .unwrap();
    // Only the cat is new. The stored answer for Paris comes back in its position.
    let both = oracle
        .classify_edges(BERLIN, &texts(&[CAT, PARIS]))
        .await
        .unwrap();
    assert_eq!(both[1], first[0]);
    assert_eq!(server.requests().len(), 2);

    for _ in 0..2 {
        oracle.semantic_equivalent(PARIS, CAT).await.unwrap();
        oracle.route_rules("state", &texts(&[CAT])).await.unwrap();
        oracle.score_steps("goal", &texts(&[CAT])).await.unwrap();
    }
    assert_eq!(server.requests().len(), 5);
    assert_eq!(oracle.inner().usage().calls, 5);
}
