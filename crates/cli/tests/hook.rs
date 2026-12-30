//! The hook, the import and the doctor as separate processes, as an agent starts them.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use elench_runtime::local::SharedLocalEngine;
use serde_json::{Value, json};
use tempfile::TempDir;

fn elench(folder: &Path, arguments: &[&str], input: &str, variables: &[(&str, &str)]) -> Output {
    let mut process = Command::new(env!("CARGO_BIN_EXE_elench"))
        .args(arguments)
        .current_dir(folder)
        .env_remove("ELENCH_AUTO_SAVE")
        .envs(variables.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A process that does not read its input closes the pipe.
    let _ = process.stdin.take().unwrap().write_all(input.as_bytes());
    process.wait_with_output().unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

/// A project with the folder that the server makes.
fn project() -> TempDir {
    let folder = tempfile::tempdir().unwrap();
    fs::create_dir(folder.path().join(".elench")).unwrap();
    folder
}

fn hook(folder: &Path, event: &str, mut fields: Value) -> String {
    fields["hook_event_name"] = json!(event);
    fields["session_id"] = json!("s-1");
    let done = elench(folder, &["hook"], &fields.to_string(), &[]);
    assert!(done.status.success() && done.stderr.is_empty(), "{done:?}");
    text(&done.stdout)
}

fn command(command: &str, output: &str) -> Value {
    json!({"tool_name":"Bash","tool_input":{"command":command},"tool_response":{"stdout":output}})
}

fn notes(folder: &Path) -> Vec<Value> {
    let store = SharedLocalEngine::open(folder.join(".elench/local.redb"), false).unwrap();
    let mut found = store.run_command("overview", json!({})).unwrap();
    serde_json::from_value(found["notes"].take()).unwrap()
}

#[test]
fn a_session_makes_notes_and_the_next_session_reads_them() {
    let folder = project();
    let folder = folder.path();
    assert_eq!(hook(folder, "SessionStart", json!({})), "");
    let prompt = json!({"prompt":"Always use pnpm. Repair the build with API_KEY=abc123def."});
    hook(folder, "UserPromptSubmit", prompt);
    hook(folder, "PostToolUse", command("make", "error: no rule"));
    let edit = json!({"tool_name":"Edit","tool_input":{"file_path":"Makefile"}});
    hook(folder, "PostToolUse", edit);
    hook(folder, "PostToolUse", command("make", "done"));
    // A hook of a turn prints nothing: Codex does not accept a text here.
    let stop = json!({"last_assistant_message":"I added the rule."});
    assert_eq!(hook(folder, "Stop", stop.clone()), "");
    hook(folder, "Stop", stop);

    let found = notes(folder);
    let titles: Vec<&str> = found
        .iter()
        .map(|note| note["title"].as_str().unwrap())
        .collect();
    let task = "Repair the build with API_KEY=[REDACTED]";
    assert_eq!(
        titles,
        ["Always use pnpm", "`make` failed: error: no rule", task]
    );
    // The next turn continues the task, so its summary is a new version.
    hook(folder, "UserPromptSubmit", json!({"prompt":"go on"}));
    hook(folder, "PostToolUse", command("make test", "done"));
    hook(
        folder,
        "Stop",
        json!({"last_assistant_message":"It passes."}),
    );
    assert_eq!(notes(folder).len(), 3);
    let store = SharedLocalEngine::open(folder.join(".elench/local.redb"), false).unwrap();
    let read = json!({"document":"notes","record":"n3","field":"text"});
    let summary = store.run_command("field", read).unwrap();
    assert_eq!(
        summary["value"],
        "Request: Always use pnpm. Repair the build with API_KEY=[REDACTED]\n\
         Result: I added the rule.\nThen: It passes.\nFiles changed: Makefile."
    );
    let start = hook(folder, "SessionStart", json!({}));
    assert!(start.contains("automatic): Always use pnpm\n") && !start.contains("no rule"));
    let journal = fs::read_to_string(folder.join(".elench/journal/s-1.jsonl")).unwrap();
    assert!(!journal.contains("abc123def"));
}

#[test]
fn a_note_of_the_agent_and_a_note_of_the_hook_name_their_session() {
    let folder = project();
    let folder = folder.path();
    let store = SharedLocalEngine::open(folder.join(".elench/local.redb"), false).unwrap();
    let note = json!({"title":"Carts are in Redis","text":"It is fast.","kind":"decision"});
    let answer = store.run_command("save_note", note).unwrap();
    hook(
        folder,
        "UserPromptSubmit",
        json!({"prompt":"Add the cart now"}),
    );
    let call = json!({"tool_name":"mcp__elench__elench_save_note","tool_input":{},
        "tool_response":[{"type":"text","text":answer.to_string()}]});
    hook(folder, "PostToolUse", call);
    let edit = json!({"tool_name":"Edit","tool_input":{"file_path":"cart.rs"}});
    hook(folder, "PostToolUse", edit);
    hook(folder, "Stop", json!({"last_assistant_message":"Done."}));
    let found = notes(folder);
    let sessions: Vec<_> = found.iter().map(|note| &note["session"]).collect();
    assert_eq!(sessions, ["s-1", "s-1"]);
}

#[test]
fn a_session_gets_its_task_again_after_a_compaction() {
    let folder = project();
    let folder = folder.path();
    let start = |source: &str| {
        let fields = json!({"source":source,"transcript_path":"/chats/s-1.jsonl"});
        hook(folder, "SessionStart", fields)
    };
    assert_eq!(start("compact"), "");
    hook(
        folder,
        "UserPromptSubmit",
        json!({"prompt":"Add the cart now"}),
    );
    let edit = json!({"tool_name":"Edit","tool_input":{"file_path":"cart.rs"}});
    hook(folder, "PostToolUse", edit);
    let text = start("compact");
    assert!(
        text.contains("Request: Add the cart now\nFiles changed: cart.rs.\n")
            && text.contains("did not complete")
            && text.ends_with("/chats/s-1.jsonl\n"),
        "{text}"
    );
    assert_eq!(start("startup"), "");
    let event = json!({"hook_event_name":"SessionStart","session_id":"s-1","source":"compact"});
    let off = [("ELENCH_AUTO_SAVE", "off")];
    let done = elench(folder, &["hook"], &event.to_string(), &off);
    assert!(done.stdout.is_empty());
}

#[test]
fn a_removed_note_does_not_come_back() {
    let folder = project();
    let folder = folder.path();
    for _ in 0..2 {
        hook(
            folder,
            "UserPromptSubmit",
            json!({"prompt":"Never use tabs."}),
        );
        hook(folder, "Stop", json!({}));
        let store = SharedLocalEngine::open(folder.join(".elench/local.redb"), false).unwrap();
        let _ = store.run_command("forget_note", json!({"note":"n1"}));
        assert!(notes(folder).is_empty());
    }
}

#[test]
fn parallel_hooks_lose_no_event() {
    let folder = project();
    std::thread::scope(|scope| {
        for i in 0..24 {
            let folder = folder.path();
            scope.spawn(move || hook(folder, "PostToolUse", command(&format!("make {i}"), "")));
        }
    });
    let journal = fs::read_to_string(folder.path().join(".elench/journal/s-1.jsonl")).unwrap();
    let events = journal
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    assert_eq!(events.count(), 24);
}

#[test]
fn a_fault_does_not_stop_the_agent_and_the_doctor_shows_it() {
    let folder = project();
    let store = folder.path().join(".elench/local.redb");
    drop(SharedLocalEngine::open(&store, false).unwrap());
    let home = folder.path().to_str().unwrap();
    let doctor = || {
        let variables = [("CLAUDE_CONFIG_DIR", "absent"), ("CODEX_HOME", home)];
        text(&elench(folder.path(), &["doctor"], "", &variables).stdout)
    };
    assert!(doctor().contains("generation 0, 0 notes"));
    assert!(doctor().contains("no event yet") && doctor().contains("the plugin is not installed"));

    let done = elench(folder.path(), &["hook"], "not JSON", &[]);
    assert!(done.status.success() && done.stdout.is_empty());
    let done = elench(folder.path(), &["doctor"], "", &[("CODEX_HOME", home)]);
    assert_eq!(done.status.code(), Some(1));
    assert!(text(&done.stdout).contains("FAULT  Auto save"));
    // The next complete turn removes the fault.
    hook(
        folder.path(),
        "UserPromptSubmit",
        json!({"prompt":"Never use tabs."}),
    );
    hook(folder.path(), "Stop", json!({}));
    assert!(doctor().contains("0 minutes ago") && doctor().contains("1 notes"));
}

#[test]
fn the_hook_writes_nothing_without_permission() {
    let prompt =
        json!({"hook_event_name":"UserPromptSubmit","session_id":"s","prompt":"Never use tabs."});
    let write = |folder: &Path, prompt: &Value, variables: &[(&str, &str)]| {
        let done = elench(folder, &["hook"], &prompt.to_string(), variables);
        assert!(done.status.success());
    };
    let folder = project();
    write(folder.path(), &prompt, &[("ELENCH_AUTO_SAVE", "off")]);
    // An ID of a session is a file name here.
    let mut bad = prompt.clone();
    bad["session_id"] = json!("../s");
    write(folder.path(), &bad, &[]);
    assert_eq!(
        fs::read_dir(folder.path().join(".elench")).unwrap().count(),
        0
    );
    let empty = tempfile::tempdir().unwrap();
    write(empty.path(), &prompt, &[]);
    assert_eq!(fs::read_dir(empty.path()).unwrap().count(), 0);
}

#[test]
fn claude_mem_notes_are_imported_one_time() {
    if Command::new("sqlite3").arg("--version").output().is_err() {
        eprintln!("skipped: this test needs the program `sqlite3`");
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    let sql = "CREATE TABLE observations (id INTEGER PRIMARY KEY, project TEXT, type TEXT, title TEXT,
        subtitle TEXT, narrative TEXT, text TEXT, facts TEXT, created_at TEXT, created_at_epoch INTEGER);
        INSERT INTO observations (project,type,title,narrative,facts,created_at,created_at_epoch) VALUES
        ('it''s','decision','Use Redis','Old.','[]','2026-01-01T10:00:00Z',1),
        ('it''s','decision','Use Redis','Postgres is slow.','[\"The limit is 5 ms.\"]','2026-01-02T10:00:00Z',2),
        ('it''s','bugfix','Repair the build','A path\nwas wrong. PASSWORD=hunter22',NULL,'2026-01-03T10:00:00Z',3),
        ('it''s','sensitive','Private','Private.','[]','2026-01-04T10:00:00Z',4),
        ('it''s','discovery','Empty',NULL,NULL,'2026-01-04T10:00:00Z',5),
        ('other','decision','Not here','Other.','[]','2026-01-05T10:00:00Z',6);";
    let made = Command::new("sqlite3")
        .arg(folder.join("mem.db"))
        .arg(sql)
        .status()
        .unwrap();
    assert!(made.success());
    let import = |project: &str| {
        let arguments = [
            "import",
            "claude-mem",
            "--from",
            "mem.db",
            "--project",
            project,
        ];
        elench(folder, &arguments, "", &[])
    };
    let wrong = import("its");
    assert_eq!(wrong.status.code(), Some(2));
    assert!(text(&wrong.stderr).contains("--project: it's, other"));
    let first = text(&import("it's").stdout);
    assert!(
        first.contains("2 notes added") && first.contains("Secrets removed: 1."),
        "{first}"
    );
    assert!(text(&import("it's").stdout).contains("0 notes added"));

    let found = notes(folder);
    let expected = json!([
        {"note":"n1","title":"Use Redis","kind":"decision","source":"import","saved":"2026-01-02"},
        {"note":"n2","title":"Repair the build","kind":"fix","source":"import","saved":"2026-01-03"},
    ]);
    assert_eq!(json!(found), expected);
    let store = SharedLocalEngine::open(folder.join(".elench/local.redb"), false).unwrap();
    let read = json!({"document":"notes","record":"n1","field":"text"});
    let value = store.run_command("field", read).unwrap();
    assert_eq!(value["value"], "Postgres is slow.\nThe limit is 5 ms.");
    assert_eq!(
        fs::read_to_string(folder.join(".elench/.gitignore")).unwrap(),
        "*\n"
    );
}
