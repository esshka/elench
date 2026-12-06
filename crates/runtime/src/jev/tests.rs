use super::*;
use crate::oracle::EdgeClass;

const MODEL: &str = "jev-1.14.0";

fn response(answer: &Value) -> String {
    json!({
        "model": MODEL,
        "answers": { "q0": answer },
        "usage": { "input_tokens": 120, "output_tokens": 12 },
    })
    .to_string()
}

#[test]
fn the_default_model_is_a_versioned_id() {
    let config = JevConfig::new("key");
    assert_eq!(config.model, MODEL);
    assert!(!ALIASES.contains(&config.model.as_str()));
}

#[test]
fn an_alias_is_rejected() {
    for alias in ["jev-latest", "jev-preview"] {
        let mut config = JevConfig::new("key");
        config.model = alias.into();
        assert!(matches!(
            TypeSafeJevClient::new(config),
            Err(OracleError::UnpinnedModel(model)) if model == alias
        ));
    }
}

#[test]
fn a_slash_at_the_end_of_the_base_url_is_removed() {
    let mut config = JevConfig::new("key");
    config.base_url.push('/');
    let client = TypeSafeJevClient::new(config).unwrap();
    assert_eq!(client.url, "https://api.typesafe.ai/v1/systemone");
}

#[test]
fn the_version_has_the_model_and_the_prompt_set() {
    let client = TypeSafeJevClient::new(JevConfig::new("key")).unwrap();
    assert_eq!(client.version(), "jev-1.14.0+prompts-3");
}

#[test]
fn the_request_body_has_one_id_for_each_question() {
    let state = json!({ "a": 1 });
    let first = json!({ "type": "noul", "instructions": "Is it?" });
    let second = json!({ "type": "noul", "instructions": "Is it not?" });

    assert_eq!(
        request_body(MODEL, &state, &[first, second]),
        json!({
            "model": "jev-1.14.0",
            "state": { "a": 1 },
            "questions": {
                "q0": { "type": "noul", "instructions": "Is it?" },
                "q1": { "type": "noul", "instructions": "Is it not?" },
            },
        })
    );
}

fn answer(response: &str, model: &str) -> Result<Value, OracleError> {
    answers(response, model, 1).map(|mut answers| answers.remove(0))
}

#[test]
fn the_answers_come_back_in_the_order_of_the_questions() {
    let body = json!({
        "model": MODEL,
        "answers": { "q1": { "noul": 0.9 }, "q0": { "noul": 0.1 } },
    })
    .to_string();

    let both = answers(&body, MODEL, 2).unwrap();
    assert_eq!(both, vec![json!({ "noul": 0.1 }), json!({ "noul": 0.9 })]);
    // One answer is missing: the full batch is an error.
    assert!(answers(&body, MODEL, 3).is_err());
    assert!(answers(&body, MODEL, 0).unwrap().is_empty());
}

#[test]
fn a_noul_answer_gives_its_probability() {
    let body = response(&json!({ "type": "noul", "noul": 0.98 }));
    let answer = answer(&body, MODEL).unwrap();
    assert!((noul(&answer).unwrap() - 0.98).abs() < 1e-12);
}

#[test]
fn a_choice_answer_gives_one_probability_for_each_class() {
    let body = response(&json!({
        "type": "choice",
        "choice": "supersedes",
        "confidence": 0.7,
        "probabilities": {
            "supports": 0.1, "contradicts": 0.15, "supersedes": 0.7, "unrelated": 0.05,
        },
    }));
    let classification = edge_classification(&answer(&body, MODEL).unwrap()).unwrap();

    assert_eq!(classification.best(), (EdgeClass::Supersedes, 0.7));
    assert!((classification.contradicts - 0.15).abs() < 1e-12);
}

#[test]
fn a_score_answer_is_divided_by_the_highest_level() {
    let body = response(&json!({ "type": "score", "score": 1.5, "confidence": 0.5 }));
    let answer = answer(&body, MODEL).unwrap();
    assert!((score(&answer).unwrap() - 0.5).abs() < 1e-12);
}

#[test]
fn an_answer_from_a_different_model_is_an_error() {
    let body = response(&json!({ "type": "noul", "noul": 0.5 }));
    assert!(matches!(
        answer(&body, "jev-1.13.0"),
        Err(OracleError::InvalidAnswer(_))
    ));
}

#[test]
fn a_bad_answer_is_an_error() {
    let no_answers = json!({ "model": MODEL, "answers": {} }).to_string();
    assert!(answer(&no_answers, MODEL).is_err());
    assert!(answer("not json", MODEL).is_err());

    assert!(noul(&json!({ "noul": 1.5 })).is_err());
    assert!(noul(&json!({ "noul": "high" })).is_err());
    assert!(score(&json!({ "score": 3.5 })).is_err());
    assert!(edge_classification(&json!({ "probabilities": { "supports": 1.0 } })).is_err());
}

#[test]
fn the_questions_of_a_call_go_into_requests_of_a_limited_size() {
    let state = json!({ "goal": "g" });
    let small: Vec<Value> = (0..200).map(|number| json!({ "step": number })).collect();
    // No limit for the number of questions: 200 small questions are one request.
    assert_eq!(batches(&state, &small).len(), 1);
    assert!(batches(&state, &[]).is_empty());

    // About 30,000 tokens each: two do not fit in one request of 48,000 tokens.
    let large: Vec<Value> = (0..3).map(|_| json!("x".repeat(120_000))).collect();
    let groups = batches(&state, &large);
    assert_eq!(
        groups.iter().map(|group| group.len()).collect::<Vec<_>>(),
        [1, 1, 1]
    );
    // A question that is larger than a request goes alone.
    let huge = [json!("x".repeat(400_000)), json!("small")];
    assert_eq!(batches(&state, &huge).len(), 2);
}

fn texts(items: &[&str]) -> Vec<String> {
    items.iter().map(ToString::to_string).collect()
}

/// Calls the real API. It makes six small paid requests. Run it with:
/// `cargo test -p elench-runtime -- --ignored --nocapture real_jev`
#[tokio::test]
#[ignore = "calls the real TypeSafe API"]
async fn real_jev_answers_each_question_type() {
    let key = crate::http::env_key("TYPESAFE_API_KEY");
    let client = TypeSafeJevClient::new(JevConfig::new(key)).unwrap();

    let berlin = "The office moved to Berlin in 2026.";
    let candidates = texts(&[
        "The office is in Paris.",
        "The cafeteria in Rome sells pizza.",
        "The team has ten engineers.",
        "The office in Paris has a view of the river.",
        "Berlin is the capital of Germany.",
        "The lease of the office in Paris ends in 2025.",
        "The company plans to open a new office in Berlin.",
        "The CEO likes tea.",
    ]);
    let alone = client
        .classify_edges(berlin, &candidates[..1])
        .await
        .unwrap();
    let batch = client.classify_edges(berlin, &candidates).await.unwrap();
    assert_eq!(batch.len(), candidates.len());
    for edge in &batch {
        let sum = edge.supports + edge.contradicts + edge.supersedes + edge.unrelated;
        assert!((sum - 1.0).abs() < 0.05, "probabilities sum to {sum}");
    }
    for (candidate, edge) in candidates.iter().zip(&batch) {
        println!("{:?} for `{candidate}`", edge.best());
    }
    assert_eq!(batch[0].best().0, EdgeClass::Supersedes);
    // The cache has one entry for each candidate. That is correct only if the answer
    // for a candidate does not change with the other candidates of the request.
    let moved = (alone[0].supersedes - batch[0].supersedes).abs();
    println!(
        "supersedes alone {:.3}, in a batch {:.3}",
        alone[0].supersedes, batch[0].supersedes
    );
    assert!(moved < 0.05, "the answer moved by {moved} in a batch");

    let situation = "The user asks for a summary of a legal contract.";
    let rules = texts(&[
        "Cite the clause number for each claim about a contract.",
        "Use metric units for each distance.",
        "Answer in French if the user writes in French.",
        "Tell the user that a summary is not legal advice.",
    ]);
    let routed_alone = client.route_rules(situation, &rules[..1]).await.unwrap();
    let routed = client.route_rules(situation, &rules).await.unwrap();
    println!("routed alone {routed_alone:.3?}, in a batch {routed:.3?}");
    assert_eq!(routed.len(), rules.len());
    assert!(routed[0] > routed[1], "the contract rule must route first");
    let moved = (routed_alone[0] - routed[0]).abs();
    assert!(moved < 0.05, "the answer moved by {moved} in a batch");

    let same = client
        .semantic_equivalent("The meeting is at 3 pm.", "The meeting starts at 15:00.")
        .await
        .unwrap();
    let steps = client
        .score_steps(
            "Find the capital of France.",
            &texts(&["Search for the capital of France.", "Guess a city."]),
        )
        .await
        .unwrap();
    assert_eq!(steps.len(), 2);
    let step = steps[0];
    for value in routed.iter().chain([&same, &step, &steps[1]]) {
        assert!((0.0..=1.0).contains(value));
    }
    println!("equivalent: {same:.3}, step: {step:.3}");
}
