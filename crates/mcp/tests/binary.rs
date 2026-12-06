//! The `elench-mcp` program with `--mock`: it makes no network call.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::Value;

fn run(store: &Path, input: &str) -> Output {
    let mut server = Command::new(env!("CARGO_BIN_EXE_elench-mcp"))
        .args(["--mock", "--store"])
        .arg(store)
        // A variable of the caller must not change the test.
        .env_remove("ELENCH_STORE")
        .env_remove("ELENCH_CACHE")
        .env_remove("ELENCH_EMBED_MODEL")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    server
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    server.wait_with_output().unwrap()
}

#[test]
fn stdout_has_only_the_answers() {
    let folder = tempfile::tempdir().unwrap();
    let input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"elench_ingest_fact","arguments":{"text":"The office is in Paris.","source":"user","event_time":1}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":3,"method":"resources/read","params":{"uri":"elench://graph/stats"}}"#,
        "\n",
    );

    let output = run(&folder.path().join("elench.redb"), input);

    assert!(output.status.success());
    let answers: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(answers.len(), 3);
    assert_eq!(answers[0]["result"]["serverInfo"]["name"], "elench");
    assert_eq!(answers[1]["result"]["structuredContent"]["generation"], 1);
    let stats = answers[2]["result"]["contents"][0]["text"]
        .as_str()
        .unwrap();
    assert_eq!(serde_json::from_str::<Value>(stats).unwrap()["facts"], 1);
    assert!(String::from_utf8_lossy(&output.stderr).contains("elench-mcp: ready"));
}

#[test]
fn a_store_of_a_different_process_stops_the_server_with_a_clear_error() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("elench.redb");
    let _open = elench_mcp::open_store(&path).unwrap();

    let output = run(&path, "");

    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("is open in a different process"), "{error}");
}

#[test]
fn a_bad_configuration_stops_the_server() {
    let fault = |arguments: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_elench-mcp"))
            .args(arguments)
            .env_remove("TYPESAFE_API_KEY")
            .env_remove("ELENCH_MODE")
            .env_remove("ELENCH_S1_MODE")
            .env_remove("ELENCH_S1_MODEL")
            .output()
            .unwrap();
        assert!(output.stdout.is_empty());
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).to_string(),
        )
    };

    let (code, error) = fault(&[]);
    assert_eq!(code, Some(2));
    assert!(error.contains("TYPESAFE_API_KEY is necessary"), "{error}");
    let (code, error) = fault(&["--mok"]);
    assert_eq!(code, Some(2));
    assert!(error.contains("`--mok` is not an argument"), "{error}");
    let (code, usage) = fault(&["--help"]);
    assert_eq!(code, Some(0));
    assert!(usage.starts_with("Usage: elench-mcp"), "{usage}");
}

/// The clients of the default mode, with keys that are not real and URLs of a closed
/// local port: a call cannot leave the computer.
fn http_mode(store: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_elench-mcp"));
    command
        .arg("--store")
        .arg(store)
        .env_remove("ELENCH_MODE")
        .env_remove("ELENCH_CACHE")
        .env_remove("ELENCH_S1_MODE")
        .env_remove("ELENCH_S1_MODEL")
        .env_remove("ELENCH_S1_API_KEY")
        .env_remove("ELENCH_S1_BASE_URL")
        .env_remove("ELENCH_S1_EXTRA_BODY")
        .env_remove("ELENCH_EMBED_MIN_COSINE")
        .env_remove("ELENCH_EMBED_RRF_K")
        .env_remove("ELENCH_EMBED_MODEL")
        .env_remove("ELENCH_EMBED_API_KEY")
        .env_remove("ELENCH_EMBED_BASE_URL")
        .env_remove("ELENCH_EMBED_DIMENSIONS")
        .env("TYPESAFE_API_KEY", "not-a-key")
        .env("LLM_API_KEY", "not-a-key")
        .env("ELENCH_LLM_MODEL", "model-2026-01-01")
        .env("ELENCH_JEV_MODEL", "jev-1.14.0")
        .env("ELENCH_JEV_BASE_URL", "http://127.0.0.1:9")
        .env("ELENCH_LLM_BASE_URL", "http://127.0.0.1:9/v1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

#[test]
fn the_default_mode_starts_and_answers_with_no_model_call() {
    let folder = tempfile::tempdir().unwrap();
    let input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"elench_ingest_fact","arguments":{"text":"The office is in Paris.","source":"user","event_time":1,"relate":false}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"elench_add_rule","arguments":{"text":"Cite the source."}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"elench_cache_stats"}}"#,
        "\n",
    );
    let mut server = http_mode(&folder.path().join("store").join("elench.redb"))
        .arg("--cache")
        .arg(folder.path().join("cache.redb"))
        .spawn()
        .unwrap();
    server
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = server.wait_with_output().unwrap();

    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{error}");
    assert!(error.contains("System 1 jev-1.14.0"), "{error}");
    let answers: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(answers[0]["result"]["structuredContent"]["generation"], 1);
    assert_eq!(answers[1]["result"]["structuredContent"]["generation"], 2);
    assert_eq!(
        answers[2]["result"]["structuredContent"],
        serde_json::json!({ "hits": 0, "misses": 0 })
    );
    assert!(folder.path().join("cache.redb").exists());
}

#[test]
fn a_system_1_model_starts_the_server_with_no_jev_key() {
    let folder = tempfile::tempdir().unwrap();

    let output = http_mode(&folder.path().join("elench.redb"))
        .env_remove("TYPESAFE_API_KEY")
        .env("ELENCH_S1_MODEL", "small-2026-01-01")
        .stdin(Stdio::null())
        .output()
        .unwrap();

    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{error}");
    let system1 = "System 1 openai-s1+prompts-1+http://127.0.0.1:9/v1+small-2026-01-01";
    assert!(error.contains(system1), "{error}");
}

#[test]
fn an_embedding_model_starts_the_server_with_the_hybrid_retrieval() {
    let folder = tempfile::tempdir().unwrap();

    let output = http_mode(&folder.path().join("elench.redb"))
        .env("ELENCH_EMBED_MODEL", "embed-2026-01-01")
        .env("ELENCH_EMBED_DIMENSIONS", "256")
        .stdin(Stdio::null())
        .output()
        .unwrap();

    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{error}");
    let embeddings = "embeddings openai-embed+http://127.0.0.1:9/v1+embed-2026-01-01+d256";
    assert!(error.contains(embeddings), "{error}");

    // The mock mode makes no call for a vector.
    let input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"elench_ingest_batch","arguments":{"facts":[{"text":"The office is in Paris.","source":"user","event_time":1},{"text":"The office moved to Berlin.","source":"user","event_time":2}]}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"elench_build_context_lock","arguments":{"compact_state":"s","query":"office in Berlin"}}}"#,
        "\n",
    );
    let mut server = Command::new(env!("CARGO_BIN_EXE_elench-mcp"));
    server
        .args(["--mock", "--store"])
        .arg(folder.path().join("mock.redb"))
        .env("ELENCH_EMBED_MODEL", "embed-2026-01-01")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut server = server.spawn().unwrap();
    server
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = server.wait_with_output().unwrap();

    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("embeddings mock-embed"), "{error}");
    let answers: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    // The fact with the two words of the query is first, as with BM25 alone.
    let active = &answers[1]["result"]["structuredContent"]["active_nodes"];
    assert_eq!(active.as_array().unwrap().len(), 2);
    assert_eq!(active[0]["text"], "The office moved to Berlin.");
}

#[test]
fn a_model_alias_that_can_move_stops_the_server() {
    let folder = tempfile::tempdir().unwrap();

    let output = http_mode(&folder.path().join("elench.redb"))
        .env("ELENCH_JEV_MODEL", "jev-latest")
        .stdin(Stdio::null())
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("jev-latest"), "{error}");
}
