//! The dashboard is a separate process, and this test is the server that writes.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};

use elench_runtime::LocalEngine;
use serde_json::{Value, json};

struct Dashboard {
    process: Child,
    address: String,
}

impl Drop for Dashboard {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Dashboard {
    fn start(store: &Path) -> Self {
        let mut process = Command::new(env!("CARGO_BIN_EXE_elench"))
            .args(["dashboard", "--port", "0", "--store"])
            .arg(store)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        let mut out = BufReader::new(process.stdout.take().unwrap());
        out.read_line(&mut line).unwrap();
        let address = line.trim().split("http://").nth(1).unwrap();
        let address = address.trim_end_matches('/').to_string();
        Self { process, address }
    }

    fn send(&self, request: &str, host: &str) -> (String, String) {
        let mut stream = TcpStream::connect(&self.address).unwrap();
        write!(stream, "{request} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        let (head, body) = reply.split_once("\r\n\r\n").unwrap();
        (head.to_string(), body.to_string())
    }

    fn get(&self, path: &str) -> Value {
        let (_, body) = self.send(&format!("GET {path}"), &self.address);
        serde_json::from_str(&body).unwrap()
    }
}

#[test]
fn the_dashboard_follows_a_server_that_writes() {
    for strict in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("a.redb");
        let page = Dashboard::start(&store);
        assert_eq!(page.get("/api/state")["status"], "missing");
        assert!(!store.exists());

        let mut server = LocalEngine::open_lazy_shared(&store, strict).unwrap();
        let mut call = |name: &str, arguments: Value| server.run_command(name, arguments).unwrap();
        assert_eq!(page.get("/api/state")["status"], "empty");
        call(
            "ingest_document",
            json!({"document":"orders","records":[{"id":"A","price":100}]}),
        );
        let formula = json!({"op":"field","document":"orders","record":"A","field":"price"});
        call("define", json!({"name":"total","formula":formula}));
        let state = page.get("/api/state");
        assert_eq!(
            (&state["status"], &state["generation"]),
            (&json!("ready"), &json!(2))
        );
        assert_eq!(state["overview"]["attention_total"], 0);

        // The page that has this version gets no more data.
        let version = state["version"].as_str().unwrap();
        let same = page.get(&format!("/api/state?version={version}"));
        assert_eq!(same, json!({ "version": version }));

        call(
            "patch",
            json!({"document":"orders","record":"A","fields":{"price":110}}),
        );
        let state = page.get(&format!("/api/state?version={version}"));
        assert_eq!(state["overview"]["attention"][0]["type"], "stale");

        let found = page.get("/api/items?q=orders+%2F+A&kind=fact");
        assert_eq!(
            (&found["total"], &found["items"][0]["text"]),
            (&json!(1), &json!("110"))
        );
        let id = found["items"][0]["id"].as_str().unwrap();
        assert_eq!(
            page.get(&format!("/api/item?id={id}"))["earlier"][0]["text"],
            "100"
        );
        assert!(page.get("/api/item?id=x")["error"].is_string());

        let last = page.get("/api/history?limit=1");
        assert_eq!(
            (&last["entries"][0]["generation"], &last["more"]),
            (&json!(3), &json!(true))
        );
        assert_eq!(
            page.get("/api/history?before=3")["entries"]
                .as_array()
                .unwrap()
                .len(),
            2
        );

        // After a rollback and a write, generation 3 is on a different line.
        call("rollback", json!({"target_gen":2}));
        call(
            "patch",
            json!({"document":"orders","record":"A","fields":{"price":120}}),
        );
        let entries = page.get("/api/history")["entries"].clone();
        let marks: Vec<_> = entries
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| (entry["is_head"] == true, entry["is_undone"] == true))
            .collect();
        assert_eq!(
            marks,
            [(true, false), (false, true), (false, false), (false, false)]
        );
    }
}

#[test]
fn a_store_that_is_not_shared_shows_what_to_do() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("a.redb");
    let engine = LocalEngine::open(&store).unwrap();
    let page = Dashboard::start(&store);
    let state = page.get("/api/state");
    assert_eq!(state["status"], "locked");
    assert!(state["message"].as_str().unwrap().contains("elench-mcp"));
    drop(engine);
    assert_eq!(page.get("/api/state")["status"], "empty");
}

#[test]
fn a_new_file_at_the_same_path_is_a_new_memory() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("a.redb");
    let write = |price: u32| {
        let mut engine = LocalEngine::open_lazy_shared(&store, false).unwrap();
        let records = json!([{ "id": "A", "price": price }]);
        engine
            .run_command(
                "ingest_document",
                json!({"document":"orders","records":records}),
            )
            .unwrap();
    };
    write(1);
    let page = Dashboard::start(&store);
    page.get("/api/state");
    page.get("/api/history");
    std::fs::remove_file(&store).unwrap();
    assert_eq!(page.get("/api/state")["overview"], Value::Null);
    write(2);
    assert_eq!(page.get("/api/items?kind=fact")["items"][0]["text"], "2");
    let text = page.get("/api/history")["entries"][0]["events"].to_string();
    assert!(
        text.contains(r#""text":"2""#) && !text.contains(r#""text":"1""#),
        "{text}"
    );
}

#[test]
fn an_old_copy_of_the_file_replaces_the_memory() {
    let dir = tempfile::tempdir().unwrap();
    let (store, copy) = (dir.path().join("a.redb"), dir.path().join("copy.redb"));
    let write = |price: u32| {
        let mut engine = LocalEngine::open_lazy_shared(&store, false).unwrap();
        let records = json!([{ "id": "A", "price": price }]);
        engine
            .run_command(
                "ingest_document",
                json!({"document":"orders","records":records}),
            )
            .unwrap();
    };
    write(100);
    std::fs::copy(&store, &copy).unwrap();
    write(222);
    let page = Dashboard::start(&store);
    page.get("/api/state");
    page.get("/api/history");
    // The page does not see the file between these two steps. The number is 2 again.
    std::fs::copy(&copy, &store).unwrap();
    write(333);
    assert_eq!(page.get("/api/items?kind=fact")["items"][0]["text"], "333");
    let text = page.get("/api/history")["entries"][0].to_string();
    assert!(text.contains("333") && !text.contains("222"), "{text}");
}

#[test]
fn a_damaged_file_is_an_error_and_not_the_old_memory() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("a.redb");
    let mut engine = LocalEngine::open_lazy_shared(&store, false).unwrap();
    engine
        .run_command(
            "ingest_document",
            json!({"document":"a","records":[{"id":"A","n":1}]}),
        )
        .unwrap();
    drop(engine);
    let page = Dashboard::start(&store);
    assert_eq!(page.get("/api/state")["status"], "ready");
    let mut bytes = std::fs::read(&store).unwrap();
    bytes[4096..].fill(0xA5);
    std::fs::write(&store, bytes).unwrap();
    let state = page.get("/api/state");
    assert_eq!(state["status"], "error");
    assert_eq!(state["generation"], 1);
    assert_eq!(page.get("/api/state")["status"], "error");
}

#[test]
fn a_request_can_have_large_and_strange_cookies() {
    let dir = tempfile::tempdir().unwrap();
    let page = Dashboard::start(&dir.path().join("a.redb"));
    let mut stream = TcpStream::connect(&page.address).unwrap();
    let mut request = b"GET /api/state HTTP/1.1\r\nCookie: a=caf\xe9;".to_vec();
    request.extend(vec![b'x'; 60_000]);
    request.extend(format!("\r\nHost: {}\r\n\r\n", page.address).bytes());
    stream.write_all(&request).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
}

#[test]
fn only_a_page_of_this_computer_can_read() {
    let dir = tempfile::tempdir().unwrap();
    let page = Dashboard::start(&dir.path().join("a.redb"));
    let status = |request: &str, host: &str| page.send(request, host).0;
    assert!(status("GET /", &page.address).starts_with("HTTP/1.1 200"));
    assert!(status("GET /api/state", "evil.example").starts_with("HTTP/1.1 403"));
    assert!(status("POST /api/state", &page.address).starts_with("HTTP/1.1 405"));
    assert!(status("GET /none", &page.address).starts_with("HTTP/1.1 404"));
    assert!(!status("GET /", &page.address).contains("Access-Control-Allow-Origin"));
}
