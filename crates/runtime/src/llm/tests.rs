use super::*;

const MODEL: &str = "gpt-4o-2024-08-06";

fn response(message: &Value) -> String {
    json!({ "choices": [{ "message": { "role": "assistant", "content": message.to_string() } }] })
        .to_string()
}

fn deps() -> Vec<Dependency> {
    [1, 2]
        .into_iter()
        .map(|byte| Dependency {
            id: NodeId::from_bytes([byte; 32]),
            text: format!("evidence {byte}"),
        })
        .collect()
}

fn rules() -> Vec<RuleView> {
    vec![RuleView {
        id: NodeId::from_bytes([5; 32]),
        text: "Cite the source.".into(),
        trials: 3,
        lcb: 0.4,
    }]
}

#[test]
fn a_model_id_with_latest_or_preview_is_permitted() {
    for model in ["llama3:latest", "gemini-2.5-pro-preview-06-05"] {
        let client = OpenAiCompatClient::new(LlmConfig::new("key", model)).unwrap();
        assert!(client.version().starts_with(model));
    }
}

#[test]
fn the_version_has_the_model_and_the_prompt_set() {
    let client = OpenAiCompatClient::new(LlmConfig::new("key", MODEL)).unwrap();
    assert_eq!(
        client.version(),
        "gpt-4o-2024-08-06+prompts-5+https://api.openai.com/v1+t0.7"
    );
    assert_eq!(client.url, "https://api.openai.com/v1/chat/completions");
}

#[test]
fn the_extra_body_goes_into_the_request_and_the_version() {
    let mut config = LlmConfig::new("key", MODEL);
    let provider = json!({ "require_parameters": true });
    config
        .extra_body
        .insert("provider".into(), provider.clone());
    let client = OpenAiCompatClient::new(config).unwrap();

    let plain = OpenAiCompatClient::new(LlmConfig::new("key", MODEL)).unwrap();
    assert_ne!(client.version(), plain.version());
    assert!(client.version().contains("require_parameters"));

    let chat = Chat {
        system: "s",
        user: json!({}),
        schema_name: "n",
        schema: string(),
        temperature: 0.0,
        seed: 0,
    };
    let body = chat_body(MODEL, &client.extra_body, &chat);
    assert_eq!(body["provider"], provider);
    assert_eq!(body["model"], MODEL);
}

fn client_with(extra_body: &Value) -> OpenAiCompatClient {
    let mut config = LlmConfig::new("key", MODEL);
    config.extra_body = extra_body.as_object().unwrap().clone();
    OpenAiCompatClient::new(config).unwrap()
}

// The cache key has the version. If the key order of `extra_body` changed the version,
// the same options would not find their stored answers.
#[test]
fn the_cache_key_changes_with_the_provider_and_not_with_the_key_order() {
    let key = |extra_body: &Value| {
        elench_store::cache_key(client_with(extra_body).version(), b"the same call")
    };
    let fp8 = json!({ "provider": { "order": ["alibaba"], "quantizations": ["fp8"] } });
    let fp8_other_order: Value = serde_json::from_str(
        r#"{ "provider": { "quantizations": ["fp8"], "order": ["alibaba"] } }"#,
    )
    .unwrap();
    let fp4 = json!({ "provider": { "order": ["alibaba"], "quantizations": ["fp4"] } });
    let other_provider = json!({ "provider": { "order": ["makora"], "quantizations": ["fp8"] } });

    assert_eq!(key(&fp8), key(&fp8_other_order));
    assert_ne!(key(&fp8), key(&fp4));
    assert_ne!(key(&fp8), key(&other_provider));
    assert_ne!(key(&fp8), key(&json!({})));
}

#[test]
fn the_chat_body_has_a_strict_schema_and_the_seed() {
    let body = chat_body(
        MODEL,
        &serde_json::Map::new(),
        &Chat {
            system: "system text",
            user: json!({ "task": "x" }),
            schema_name: "task_result",
            schema: object(&[("answer", string())]),
            temperature: 0.7,
            seed: 3,
        },
    );

    assert_eq!(body["model"], MODEL);
    assert_eq!(body["seed"], 3);
    assert_eq!(body["messages"][0]["content"], "system text");
    assert_eq!(body["messages"][1]["content"], "{\"task\":\"x\"}");
    assert_eq!(
        body["response_format"],
        json!({
            "type": "json_schema",
            "json_schema": {
                "name": "task_result",
                "strict": true,
                "schema": {
                    "type": "object",
                    "properties": { "answer": { "type": "string" } },
                    "required": ["answer"],
                    "additionalProperties": false,
                },
            },
        })
    );
}

#[test]
fn a_rebuild_answer_gives_the_ids_of_the_cited_evidence() {
    let body = response(&json!({ "text": "new conclusion", "cited": [1] }));
    let rebuilt = recomputed(&content(&body).unwrap(), &deps()).unwrap();

    assert_eq!(rebuilt.text, "new conclusion");
    assert_eq!(rebuilt.cited_ids, vec![NodeId::from_bytes([2; 32])]);
}

#[test]
fn a_citation_index_outside_the_evidence_is_an_error() {
    let answer = json!({ "text": "new", "cited": [2] });
    assert!(recomputed(&answer, &deps()).is_err());
    let answer = json!({ "text": "new", "cited": [-1] });
    assert!(recomputed(&answer, &deps()).is_err());
}

#[test]
fn a_task_answer_gives_the_steps_and_the_answer() {
    let body = response(&json!({ "steps": ["look", "count"], "answer": "42" }));
    let result = task_result(&content(&body).unwrap()).unwrap();

    assert_eq!(result.steps, vec!["look", "count"]);
    assert_eq!(result.answer, "42");
}

#[test]
fn an_edit_answer_gives_add_and_replace() {
    let answer = json!({ "edits": [
        { "op": "add", "rule": null, "text": "Use metric units." },
        { "op": "replace", "rule": 0, "text": "Cite the source and the page." },
        { "op": "retire", "rule": 0, "text": "" },
    ]});

    assert_eq!(
        rule_edits(&answer, &rules()).unwrap(),
        vec![
            RuleEdit::Add {
                text: "Use metric units.".into()
            },
            RuleEdit::Replace {
                rule: NodeId::from_bytes([5; 32]),
                text: "Cite the source and the page.".into()
            },
            RuleEdit::Retire {
                rule: NodeId::from_bytes([5; 32])
            },
        ]
    );
}

#[test]
fn a_bad_edit_is_an_error() {
    let unknown_rule = json!({ "edits": [{ "op": "replace", "rule": 7, "text": "x" }] });
    assert!(rule_edits(&unknown_rule, &rules()).is_err());
    let unknown_operation = json!({ "edits": [{ "op": "remove", "rule": 0, "text": "x" }] });
    assert!(rule_edits(&unknown_operation, &rules()).is_err());
    assert!(rule_edits(&json!({}), &rules()).is_err());
}

#[test]
fn a_response_without_json_text_is_an_error() {
    assert!(content("not json").is_err());
    assert!(content(&json!({ "choices": [] }).to_string()).is_err());
    let not_json = json!({ "choices": [{ "message": { "content": "plain words" } }] });
    assert!(content(&not_json.to_string()).is_err());
    assert!(task_result(&json!({ "steps": [1], "answer": "x" })).is_err());
}

#[test]
fn a_rebuild_answer_with_no_citation_is_an_error() {
    let answer = json!({ "text": "new", "cited": [] });
    assert!(matches!(
        recomputed(&answer, &deps()),
        Err(OracleError::InvalidAnswer(_))
    ));
}

/// Calls a real server. It makes three small paid requests. Run it with:
/// `cargo test -p elench-runtime -- --ignored --nocapture real_system_2`
#[tokio::test]
#[ignore = "calls the real OpenRouter API"]
async fn real_system_2_does_each_job() {
    let key = crate::http::env_key("OPEN_ROUTER_API_KEY");
    let mut config = LlmConfig::new(key, "qwen/qwen4-35b-a3b");
    config.base_url = "https://openrouter.ai/api/v1".into();
    // Not all providers of this model obey a JSON schema and a seed.
    config
        .extra_body
        .insert("provider".into(), json!({ "require_parameters": true }));
    let client = OpenAiCompatClient::new(config).unwrap();
    let start = std::time::Instant::now();

    let evidence = vec![
        Dependency {
            id: NodeId::from_bytes([1; 32]),
            text: "The office is in Paris.".into(),
        },
        Dependency {
            id: NodeId::from_bytes([2; 32]),
            text: "The office moved to Berlin in 2026.".into(),
        },
    ];
    let rebuilt = client
        .recompute_derived(
            "Evidence 1 is new. It replaces evidence 0.",
            "Book a train to Paris for the team.",
            &evidence,
        )
        .await
        .unwrap();
    assert!(!rebuilt.text.is_empty());
    println!("rebuilt: {rebuilt:?} ({:.1?})", start.elapsed());

    let task = client
        .execute_task(
            "Rules:\n- Answer with one word.\nFacts:\n- The office is in Berlin.",
            "Where is the office?",
            Decoding::Deterministic,
        )
        .await
        .unwrap();
    assert!(!task.answer.is_empty());
    println!("task: {task:?} ({:.1?})", start.elapsed());

    // No edit is a permitted answer.
    let edits = client
        .curate_rules(
            "Run A (score 1.0) gave the city and its source. Run B (score 0.0) gave a \
             long text with no city.",
            &rules(),
            &[],
        )
        .await
        .unwrap();
    println!("edits: {edits:?} ({:.1?})", start.elapsed());
}

#[test]
fn the_rejected_edits_have_the_rule_index_that_the_model_got() {
    let rules = rules();
    let rejected = [RejectedEdits {
        edits: vec![
            RuleEdit::Add {
                text: "New.".into(),
            },
            RuleEdit::Replace {
                rule: rules[0].id,
                text: "Better.".into(),
            },
            RuleEdit::Retire {
                rule: NodeId::from_bytes([9; 32]),
            },
        ],
        reason: "the score did not go up".into(),
    }];

    assert_eq!(
        json!(rejected_edits(&rejected, &rules)),
        json!([{
            "edits": [
                { "op": "add", "text": "New." },
                { "op": "replace", "rule": 0, "text": "Better." },
                // A rule that the model did not get has no index.
                { "op": "retire", "rule": null },
            ],
            "reason": "the score did not go up",
        }])
    );
}

#[test]
fn the_version_changes_with_the_server_and_the_task_temperature() {
    let version = |change: fn(&mut LlmConfig)| {
        let mut config = LlmConfig::new("key", MODEL);
        change(&mut config);
        OpenAiCompatClient::new(config)
            .unwrap()
            .version()
            .to_string()
    };
    let default = version(|_| {});

    assert_ne!(version(|config| config.task_temperature = 0.2), default);
    assert_ne!(
        version(|config| config.base_url = "http://localhost:8000/v1".into()),
        default
    );
    // A `/` at the end of the URL is the same server.
    assert_eq!(version(|config| config.base_url.push('/')), default);
    let mut config = LlmConfig::new("key", MODEL);
    config.base_url.push('/');
    let client = OpenAiCompatClient::new(config).unwrap();
    assert_eq!(client.url, "https://api.openai.com/v1/chat/completions");
}

#[test]
fn a_bad_configuration_is_an_error() {
    assert!(matches!(
        OpenAiCompatClient::new(LlmConfig::new("key", "  ")),
        Err(OracleError::Config(_))
    ));
    for field in CLIENT_FIELDS {
        let mut config = LlmConfig::new("key", MODEL);
        config.extra_body.insert(field.into(), json!(1));
        assert!(matches!(
            OpenAiCompatClient::new(config),
            Err(OracleError::Config(message)) if message.contains(field)
        ));
    }
}

#[test]
fn the_usage_is_the_sum_of_the_answers() {
    let mut usage = LlmUsage::default();
    usage.add(
        &json!({ "usage": {
            "prompt_tokens": 100,
            "completion_tokens": 40,
            "completion_tokens_details": { "reasoning_tokens": 30 },
            "cost": 0.25,
        } })
        .to_string(),
    );
    // A server that gives no usage, and an answer that is not JSON: one call each.
    usage.add(&json!({ "choices": [] }).to_string());
    usage.add("not json");
    let expected = LlmUsage {
        calls: 3,
        prompt_tokens: 100,
        completion_tokens: 40,
        reasoning_tokens: 30,
        cost: 0.25,
    };
    assert_eq!(usage, expected);
    let client = OpenAiCompatClient::new(LlmConfig::new("key", MODEL)).unwrap();
    assert_eq!(client.usage(), LlmUsage::default());
}

#[test]
fn a_cut_answer_and_a_refusal_are_errors() {
    let answer = |finish_reason: &str, refusal: Value| {
        json!({ "choices": [{
            "finish_reason": finish_reason,
            "message": { "content": "{\"answer\":\"x\"}", "refusal": refusal },
        }] })
        .to_string()
    };
    assert!(content(&answer("stop", Value::Null)).is_ok());
    assert!(content(&answer("stop", json!(""))).is_ok());
    assert!(content(&answer("length", Value::Null)).is_err());
    assert!(content(&answer("content_filter", Value::Null)).is_err());
    assert!(content(&answer("stop", json!("I cannot help with that."))).is_err());
}

#[test]
fn a_new_rule_with_no_text_is_an_error() {
    let add = json!({ "edits": [{ "op": "add", "rule": null, "text": "  " }] });
    assert!(rule_edits(&add, &rules()).is_err());
    let replace = json!({ "edits": [{ "op": "replace", "rule": 0, "text": "" }] });
    assert!(rule_edits(&replace, &rules()).is_err());
    // A retire edit has no text.
    let retire = json!({ "edits": [{ "op": "retire", "rule": 0, "text": "" }] });
    assert!(rule_edits(&retire, &rules()).is_ok());
}

#[test]
fn a_rebuild_from_reads_has_one_index_for_the_two_lists() {
    let all = deps();
    let request = from_reads("changes", "old", &all[..1], &all[1..]);

    assert_eq!(
        request.user,
        json!({
            "changes": "changes",
            "old_conclusion": "old",
            "used": [{ "index": 0, "text": "evidence 1" }],
            "only_read": [{ "index": 1, "text": "evidence 2" }],
        })
    );
    let rebuilt = recomputed(&json!({ "text": "new", "cited": [1] }), &all).unwrap();
    assert_eq!(rebuilt.cited_ids, vec![all[1].id]);
}
