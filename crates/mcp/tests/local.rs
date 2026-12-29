//! Offline sessions with a real local store.
use std::io::Write;
use std::process::{Command, Stdio};

use elench_mcp::LocalServer;
use serde_json::{Value, json};

fn request(server: &mut LocalServer, name: &str, args: Value) -> Value {
    let mut line = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":format!("elench_{name}")}});
    line["params"]["arguments"] = args;
    let response = server.handle_line(&line.to_string()).unwrap();
    serde_json::from_str::<Value>(&response).unwrap()["result"].take()
}

fn call(server: &mut LocalServer, name: &str, args: Value) -> Value {
    let mut response = request(server, name, args);
    assert_eq!(response["isError"], false, "{response}");
    response["structuredContent"].take()
}

fn field(name: &str) -> Value {
    json!({"op":"field","document":"d","record":"A","field":name})
}

fn set(server: &mut LocalServer, fields: Value) -> Value {
    let mut args = json!({"document":"d","record":"A","recompute":true});
    args["fields"] = fields;
    call(server, "patch", args)
}

#[test]
fn restart_refresh_and_rollback_preserve_formulas() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested/db");
    let mut s = LocalServer::open(&path).unwrap();
    call(
        &mut s,
        "ingest_document",
        json!({"document":"d","records":[{"id":"A","x":10,"y":3}]}),
    );
    let expr = json!({"op":"multiply","left":field("x"),"right":field("y")});
    let derived = json!({"name":"amount","arg":"A","formula":expr});
    for _ in 0..2 {
        assert_eq!(call(&mut s, "define", derived.clone())["generation"], 2);
    }
    let bill = json!({"name":"bill","formula":{"op":"add","left":{"op":"output","name":"amount","arg":"A"},"right":{"op":"literal","value":5}}});
    assert_eq!(call(&mut s, "define", bill)["value"], 35);
    drop(s);
    let mut s = LocalServer::open(&path).unwrap();
    assert_eq!(
        set(&mut s, json!({"x":20}))["processed"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(call(&mut s, "get", json!({"name":"bill"}))["value"], 65);
    assert_eq!(
        call(&mut s, "manifest", json!({"name":"bill"}))["manifest"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(call(&mut s, "status", json!({}))["is_loaded"], false);
    let changed = json!({"name":"amount","arg":"A","formula":field("x")});
    assert_eq!(call(&mut s, "define", changed)["generation"], 5);
    assert_eq!(call(&mut s, "get", json!({"name":"bill"}))["value"], 25);
    call(&mut s, "rollback", json!({"target_gen":3}));
    drop(s);
    let mut s = LocalServer::open(&path).unwrap();
    assert_eq!(set(&mut s, json!({"y":4}))["generation"], 6);
    assert_eq!(call(&mut s, "get", json!({"name":"bill"}))["value"], 45);
    let context = call(&mut s, "build_context_lock", json!({}));
    assert_eq!(context["active_nodes"].as_array().unwrap().len(), 5);
    assert!(!context.to_string().contains("formula"));
}

#[test]
fn dynamic_reads_and_invalid_calls_leave_no_partial_edits() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = LocalServer::open(dir.path().join("memory")).unwrap();
    call(
        &mut s,
        "ingest_documents",
        json!({"documents":{"d":{"A":{"enabled":true,"x":12,"y":2}}}}),
    );
    let expr = json!({"op":"select","condition":field("enabled"),"yes":{"op":"divide","left":field("x"),"right":field("y")},"no":field("x")});
    call(&mut s, "define", json!({"name":"out","formula":expr}));
    for (tool, args) in [
        (
            "patch",
            json!({"document":"d","record":"A","fields":{"y":0},"recompute":true}),
        ),
        (
            "patch_many",
            json!({"document":"d","updates":{"A":{"x":20},"B":{"x":2}}}),
        ),
        (
            "ingest_document",
            json!({"document":"d","records":[{"id":"A"},{"id":"A"}]}),
        ),
        (
            "define",
            json!({"name":"out","formula":{"op":"output","name":"out"}}),
        ),
        (
            "define",
            json!({"name":"constant","formula":{"op":"literal","value":7}}),
        ),
        (
            "define",
            json!({"name":"bad","formula":{"op":"exec","value":"invalid"}}),
        ),
        ("field", json!({"document":"","record":"A","field":"x"})),
        ("status", json!({"unexpected":true})),
        ("status", json!([])),
        ("ingest_fact", json!({})),
        ("rollback", json!({"target_gen":999})),
    ] {
        assert_eq!(request(&mut s, tool, args)["isError"], true, "{tool}");
    }
    assert_eq!(
        call(&mut s, "generations", json!({}))["generations"],
        json!([1, 2])
    );
    assert_eq!(
        call(&mut s, "get", json!({"name":"out"}))["value"],
        json!(6.0)
    );
    set(&mut s, json!({"enabled":false}));
    assert_eq!(set(&mut s, json!({"y":0}))["processed"], json!([]));
    assert_eq!(call(&mut s, "get", json!({"name":"out"}))["value"], 12);
}

#[test]
fn local_mode_does_not_use_client_configuration_or_cache() {
    let folder = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_elench-mcp"))
        .current_dir(folder.path())
        .env_clear()
        .env("ELENCH_MODE", "local")
        .env("ELENCH_CACHE", "unused.redb")
        .env("ELENCH_EMBED_MODEL", "invalid-latest")
        .env("ELENCH_CONTEXT_TOP_K", "bad")
        .env("ELENCH_LLM_EXTRA_BODY", "bad")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin,"{}",json!({"jsonrpc":"2.0","id":1,"method":"resources/read","params":{"uri":"elench://local/status"}})).unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(folder.path().join("elench-local.redb").exists());
    assert!(!folder.path().join("unused.redb").exists());
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(
        result["result"]["contents"][0]["text"]
            .as_str()
            .unwrap()
            .contains("local")
    );
    for flags in [
        vec!["--local", "--mock"],
        vec!["--local", "--cache", "x"],
        vec!["--store", "--local"],
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_elench-mcp"))
            .current_dir(folder.path())
            .args(flags)
            .env_clear()
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(2));
        assert!(result.stdout.is_empty());
    }
}

#[test]
fn many_servers_change_one_store_at_the_same_time() {
    const SERVERS: usize = 4;
    const CHANGES: usize = 8;
    let folder = tempfile::tempdir().unwrap();
    for mode in ["--local", "--strict"] {
        let store = folder.path().join(format!("{mode}/a.redb"));
        // The first server makes the file while the others start.
        let servers: Vec<_> = (0..SERVERS)
            .map(|server| {
                let mut child = Command::new(env!("CARGO_BIN_EXE_elench-mcp"))
                    .args(["--local", mode, "--store"])
                    .arg(&store)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap();
                let mut input = child.stdin.take().unwrap();
                for x in 1..=CHANGES {
                    let arguments = json!({"document":format!("d{server}"),"records":[{"id":"A","x":x}]});
                    let request = json!({"jsonrpc":"2.0","id":x,"method":"tools/call","params":{"name":"elench_ingest_document","arguments":arguments}});
                    writeln!(input, "{request}").unwrap();
                }
                child
            })
            .collect();
        for child in servers {
            let output = child.wait_with_output().unwrap();
            let error = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{error}");
            let answers = String::from_utf8(output.stdout).unwrap();
            assert_eq!(
                answers.matches(r#""isError":false"#).count(),
                CHANGES,
                "{answers}"
            );
        }
        let mut server = LocalServer::open_with_mode(&store, mode == "--strict").unwrap();
        let status = call(&mut server, "status", json!({}));
        assert_eq!(status["head_generation"], SERVERS * CHANGES);
        for name in 0..SERVERS {
            let key = json!({"document":format!("d{name}"),"record":"A","field":"x"});
            assert_eq!(call(&mut server, "field", key)["value"], CHANGES);
        }
    }
}

#[test]
fn a_note_is_saved_found_and_replaced_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("memory");
    let note = |title: &str, text: &str| json!({"title":title,"text":text,"kind":"decision"});
    let mut s = LocalServer::open(&path).unwrap();
    let old = note(
        "Jobs run on BullMQ",
        "DB_PASSWORD=hunter22 is for the worker.",
    );
    assert_eq!(call(&mut s, "save_note", old)["redacted"], 1);
    drop(s);
    let mut s = LocalServer::open(&path).unwrap();
    let mut new = note("Jobs run on pg-boss", "There is no queue server.");
    assert_eq!(
        call(&mut s, "save_note", new.clone())["similar"][0]["note"],
        "n1"
    );
    new["replaces"] = json!("n1");
    assert_eq!(call(&mut s, "save_note", new)["note"], "n1");
    let found = call(&mut s, "search", json!({"query":"which queue for jobs?"}));
    assert_eq!(found["items"].as_array().unwrap().len(), 1);
    assert_eq!(found["items"][0]["fields"]["title"], "Jobs run on pg-boss");
    assert_eq!(
        call(&mut s, "forget_note", json!({"note":"n1"}))["note"],
        "n1"
    );
    // The programs of Elench use this operation, and it is not a tool.
    let hidden = request(&mut s, "add_notes", json!({"notes":[]}));
    assert_eq!(hidden["isError"], true);
}

#[test]
fn a_patch_names_the_notes_with_a_changed_source() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("memory");
    let mut s = LocalServer::open(&path).unwrap();
    let rows = json!({"document":"d","records":[{"id":"A","x":10,"y":3}]});
    call(&mut s, "ingest_document", rows);
    let note = json!({"title":"The limit is low","text":"Ask first.","kind":"fact",
        "uses":[{"document":"d","record":"A","field":"x"}]});
    call(&mut s, "save_note", note);
    drop(s);
    let mut s = LocalServer::open(&path).unwrap();
    let patched = |s: &mut LocalServer, field: &str, value: i64| {
        let args = json!({"document":"d","record":"A","fields":{field:value}});
        call(s, "patch", args)
    };
    assert!(patched(&mut s, "y", 4).get("stale_notes").is_none());
    let stale = &patched(&mut s, "x", 12)["stale_notes"];
    assert_eq!(
        (&stale[0]["note"], &stale[0]["changes"][0]["now"]),
        (&json!("n1"), &json!(12))
    );
}
