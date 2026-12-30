use tempfile::TempDir;

use super::*;
use crate::local::LazyLocalEngine;

struct Memory {
    engine: LazyLocalEngine,
    _dir: TempDir,
}

impl Memory {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let engine = LocalEngine::open_lazy(dir.path().join("a.redb")).unwrap();
        Self { engine, _dir: dir }
    }

    fn run(&mut self, operation: &str, arguments: Value) -> Value {
        self.engine.run_command(operation, arguments).unwrap()
    }

    fn save(&mut self, title: &str, text: &str) -> Value {
        self.run(
            "save_note",
            json!({"title":title,"text":text,"kind":"decision"}),
        )
    }

    fn found(&mut self, query: &str) -> Vec<Value> {
        let mut result = self.run("search", json!({ "query": query }));
        serde_json::from_value(result["items"].take()).unwrap()
    }
}

#[test]
fn a_date_is_correct_at_the_ends_of_years_and_months() {
    for (days, text) in [
        (0, "1970-01-01"),
        (59, "1970-03-01"),
        (11_016, "2000-02-29"),
        (11_017, "2000-03-01"),
        (19_722, "2023-12-31"),
        (19_782, "2024-02-29"),
        (20_816, "2026-12-29"),
        (47_541, "2100-03-01"),
    ] {
        assert_eq!(date(days), text);
    }
}

#[test]
fn a_note_with_the_same_title_is_a_new_version() {
    let mut memory = Memory::new();
    let first = memory.save("Database for sessions", "Postgres, because it is there.");
    assert_eq!(
        (&first["note"], &first["is_new"]),
        (&json!("n1"), &json!(true))
    );
    let second = memory.save("database for Sessions!", "SQLite, because it is small.");
    assert_eq!(
        (&second["note"], &second["is_new"]),
        (&json!("n1"), &json!(false))
    );

    let found = memory.found("sessions database");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["fields"]["text"], "SQLite, because it is small.");
    assert!(memory.found("Postgres").is_empty());
    // The old version is in the earlier generation.
    memory.run("rollback", json!({"target_gen":first["generation"]}));
    assert_eq!(memory.found("Postgres").len(), 1);
}

#[test]
fn a_similar_note_is_named_and_can_be_replaced() {
    let mut memory = Memory::new();
    memory.save("Sessions are in Postgres", "The team knows it.");
    memory.save("Deploy on Friday", "The office is empty.");
    let new = memory.save(
        "Session store is Redis",
        "Postgres was too slow for sessions.",
    );
    assert_eq!(
        new["similar"],
        json!([{"note":"n1","title":"Sessions are in Postgres"}])
    );
    let again = json!({"title":"Session store is Redis","text":"Postgres was too slow.",
        "kind":"decision","replaces":"n1"});
    let saved = memory.run("save_note", again);
    assert_eq!(
        (&saved["note"], &saved["is_new"]),
        (&json!("n1"), &json!(false))
    );
    let ids = memory.run("keys", json!({"document":"notes"}));
    assert_eq!(ids["keys"], json!(["n1", "n2"]));
    let title = json!({"document":"notes","record":"n1","field":"title"});
    assert_eq!(
        memory.run("field", title)["value"],
        "Session store is Redis"
    );
}

#[test]
fn an_id_is_not_used_again_and_a_wrong_note_is_an_error() {
    let mut memory = Memory::new();
    memory.save("One", "First.");
    memory.save("Two", "Second.");
    memory.run("forget_note", json!({"note":"n2"}));
    assert_eq!(memory.save("Three", "Third.")["note"], "n3");
    for (operation, arguments) in [
        ("forget_note", json!({"note":"n2"})),
        ("save_note", json!({"title":" ? ","text":"x","kind":"fact"})),
        ("save_note", json!({"title":"x","text":" ","kind":"fact"})),
        ("save_note", json!({"title":"x","text":"y","kind":"idea"})),
        (
            "save_note",
            json!({"title":"x","text":"y","kind":"fact","replaces":"n2"}),
        ),
        ("search", json!({"query":"x","limit":0})),
    ] {
        assert!(memory.engine.run_command(operation, arguments).is_err());
    }
    assert_eq!(memory.engine.head_generation(), Some(4));
}

#[test]
fn a_program_does_not_add_a_title_that_the_store_had() {
    let mut memory = Memory::new();
    memory.save("Use pnpm", "The lock file is for pnpm.");
    memory.save("Old", "Not correct.");
    memory.run("forget_note", json!({"note":"n2"}));
    let note = |title: &str| json!({"title":title,"text":"t","kind":"fix","source":"auto"});
    let notes = json!({"notes":[note("use PNPM"), note("old"), note("New"), note("new")]});
    let result = memory.run("add_notes", notes.clone());
    assert_eq!(
        (&result["added"], &result["skipped"]),
        (&json!(["n3"]), &json!(3))
    );
    let again = memory.run("add_notes", notes);
    assert_eq!(
        (&again["added"], &again["skipped"]),
        (&json!([]), &json!(4))
    );
    assert_eq!(again["generation"], result["generation"]);
}

#[test]
fn a_command_saves_no_secret_and_says_so() {
    let mut memory = Memory::new();
    let saved = memory.save("Staging login", "Use DB_PASSWORD=hunter22 on staging.");
    assert_eq!(saved["redacted"], 1);
    let rows = json!({"document":"d","records":[{"id":"A","password":"abc","price":2}]});
    assert_eq!(memory.run("ingest_document", rows)["redacted"], 1);
    let patch = json!({"document":"d","record":"A","fields":{"price":3}});
    assert!(memory.run("patch", patch).get("redacted").is_none());
    for (_, node) in memory.engine.load().unwrap().graph().nodes() {
        assert!(!node.text.contains("hunter22") && !node.text.contains("\"abc\""));
    }
}

#[test]
fn search_finds_records_and_outputs() {
    let mut memory = Memory::new();
    let rows = json!({"document":"orders","records":[
        {"id":"A","customer":"Acme","price":100,"about":"x".repeat(1500)},
        {"id":"B","customer":"Borealis","price":60}]});
    memory.run("ingest_document", rows);
    let price = json!({"op":"field","document":"orders","record":"B","field":"price"});
    memory.run(
        "define",
        json!({"name":"invoice","arg":"B","formula":price}),
    );

    let found = memory.found("which prices has acme");
    assert_eq!(
        (&found[0]["document"], &found[0]["record"]),
        (&json!("orders"), &json!("A"))
    );
    assert_eq!(found[0]["fields"]["price"], 100);
    let about = found[0]["fields"]["about"].as_str().unwrap();
    assert!(about.ends_with('…') && about.chars().count() == 1001);

    let output = json!({"kind":"output","name":"invoice","arg":"B"});
    assert_eq!(
        memory.found("invoices")[0],
        json!({"output":output,"value":60})
    );
    let patch = json!({"document":"orders","record":"B","fields":{"price":61}});
    memory.run("patch", patch);
    assert_eq!(
        memory.found("invoices")[0],
        json!({"output":output,"dirty":true})
    );

    let overview = memory.run("overview", json!({}));
    assert_eq!(overview["documents"], json!({"orders":2}));
    assert_eq!(overview["dirty"], json!([output]));
}

#[test]
fn a_summary_is_updated_while_its_task_continues() {
    let mut memory = Memory::new();
    let mut add = |text: &str| {
        let note = json!({"title":"Repair the build","text":text,"kind":"summary","source":"auto"});
        let mut result = memory.run("add_notes", json!({ "notes": [note] }));
        (
            result["added"].take(),
            result["updated"].take(),
            result["generation"].take(),
        )
    };
    assert_eq!(add("Started."), (json!(["n1"]), json!([]), json!(1)));
    assert_eq!(add("Done."), (json!([]), json!(["n1"]), json!(2)));
    assert_eq!(add("Done."), (json!([]), json!([]), json!(2)));
    assert_eq!(memory.found("build")[0]["fields"]["text"], "Done.");
    // A summary is history, so it is not an old version of a decision.
    let new = memory.save("Repair the build first", "Before each release.");
    assert!(new.get("similar").is_none());
    // A decision with the title of a task is a note of its own.
    assert_eq!(memory.save("Repair the build", "Today.")["note"], "n3");
    memory.run("forget_note", json!({"note":"n1"}));
    let note = json!({"title":"Repair the build","text":"Again.","kind":"summary","source":"auto"});
    let result = memory.run("add_notes", json!({ "notes": [note] }));
    assert_eq!(result["skipped"], 1);
}

fn uses(memory: &mut Memory, title: &str, sources: Value) -> Value {
    let note = json!({"title":title,"text":"The text.","kind":"fact","uses":sources});
    memory.run("save_note", note)
}

fn limits(memory: &mut Memory, timeout: i64) -> Value {
    let rows = json!({"document":"limits","records":{"api":{"timeout":timeout,"retries":3}}});
    memory.run("ingest_document", rows)
}

fn timeout() -> Value {
    json!({"document":"limits","record":"api","field":"timeout"})
}

#[test]
fn a_changed_source_marks_a_note_until_a_new_version() {
    let mut memory = Memory::new();
    limits(&mut memory, 5);
    let saved = uses(&mut memory, "The timeout is short", json!([timeout()]));
    assert!(saved.get("stale_notes").is_none());
    assert!(memory.found("timeout short")[0].get("changes").is_none());

    let change = limits(&mut memory, 8);
    let source = json!({"kind":"field","document":"limits","record":"api","field":"timeout"});
    let changes = json!([{"source":source,"was":5,"now":8}]);
    let stale = json!([{"note":"n1","title":"The timeout is short","changes":changes}]);
    assert_eq!(change["stale_notes"], stale);
    assert_eq!(memory.run("list_dirty", json!({}))["stale_notes"], stale);
    assert_eq!(
        memory.run("build_context_lock", json!({}))["stale_notes"],
        stale
    );
    let found = memory.found("timeout short");
    assert_eq!(
        (&found[0]["uses"], &found[0]["changes"]),
        (&json!([source]), &changes)
    );
    assert!(found[0]["fields"].get("uses").is_none());
    assert_eq!(
        memory.run("overview", json!({}))["notes"][0]["changes"],
        changes
    );

    // The old value makes the note current again, with no write to the note.
    assert!(limits(&mut memory, 5).get("stale_notes").is_none());
    limits(&mut memory, 8);
    // A new version keeps the source and compares with the present value from now on.
    let title = "The timeout is short";
    let again = json!({"title":title,"text":"It is 8 now.","kind":"fact"});
    assert!(memory.run("save_note", again).get("stale_notes").is_none());
    assert_eq!(
        limits(&mut memory, 9)["stale_notes"][0]["changes"][0]["was"],
        8
    );
    // An empty list removes the sources.
    assert!(
        uses(&mut memory, title, json!([]))
            .get("stale_notes")
            .is_none()
    );
    assert!(memory.found("timeout short")[0].get("uses").is_none());
}

#[test]
fn a_note_can_use_a_record_an_output_and_a_note() {
    let mut memory = Memory::new();
    limits(&mut memory, 5);
    let total = json!({"op":"add","left":{"op":"field","document":"limits","record":"api","field":"timeout"},
        "right":{"op":"literal","value":1}});
    memory.run("define", json!({"name":"total","formula":total}));
    uses(
        &mut memory,
        "One",
        json!([{"document":"limits","record":"api"}]),
    );
    uses(&mut memory, "Two", json!([{"output":"total"}]));
    uses(
        &mut memory,
        "Three",
        json!([{"document":"notes","record":"n1","field":"text"}]),
    );

    let names = |result: &Value| -> Vec<(String, Value)> {
        let stale = result["stale_notes"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let read = |note: &Value| {
            let mut change = note["changes"][0].clone();
            change.as_object_mut().unwrap().remove("source");
            (note["note"].as_str().unwrap().to_string(), change)
        };
        stale.iter().map(read).collect()
    };
    let named = |note: &str, change: Value| (note.to_string(), change);
    let changed = limits(&mut memory, 6);
    assert_eq!(
        names(&changed),
        [
            named("n1", json!({"was":5,"now":6})),
            named("n2", json!({"was":6,"dirty":true})),
            named("n3", json!({"was":"The text.","dirty":true})),
        ]
    );
    let refreshed = memory.run("recompute_dirty", json!({}));
    assert_eq!(names(&refreshed)[1], named("n2", json!({"was":6,"now":7})));

    let rows = json!({"document":"limits","records":{"api":{"retries":3}}});
    memory.run("ingest_document", rows);
    let removed = memory.run("recompute_dirty", json!({}));
    assert_eq!(
        names(&removed)[0],
        named("n1", json!({"was":5,"removed":true}))
    );
    assert_eq!(
        names(&removed)[1],
        named("n2", json!({"was":6,"removed":true}))
    );
    // A new version of the first note drops the removed source. The third one is good again.
    let again = json!({"title":"One","text":"The text.","kind":"fact"});
    let left = memory.run("save_note", again);
    assert_eq!(names(&left).len(), 1);
}

#[test]
fn a_wrong_source_is_an_error_and_saves_nothing() {
    let mut memory = Memory::new();
    limits(&mut memory, 5);
    let field = json!({"op":"field","document":"limits","record":"api","field":"timeout"});
    memory.run("define", json!({"name":"out","formula":field}));
    limits(&mut memory, 6);
    let head = memory.engine.head_generation();
    for source in [
        json!({"document":"limits","record":"web"}),
        json!({"document":"limits","record":"api","field":"port"}),
        json!({"document":"","record":"out","field":"formula"}),
        json!({"document":"notes","record":"n1"}),
        json!({"output":"none"}),
        json!({"output":"out"}),
        json!({"output":"out","field":"x"}),
        json!("limits"),
    ] {
        let note = json!({"title":"A","text":"B","kind":"fact","uses":[source]});
        assert!(
            memory.engine.run_command("save_note", note).is_err(),
            "{source}"
        );
    }
    assert_eq!(memory.engine.head_generation(), head);
    // Two notes that use each other do not stop the read.
    uses(&mut memory, "A", json!([timeout()]));
    uses(
        &mut memory,
        "B",
        json!([{"document":"notes","record":"n1","field":"text"}]),
    );
    uses(
        &mut memory,
        "A",
        json!([{"document":"notes","record":"n2","field":"text"}]),
    );
    assert_eq!(memory.found("text").len(), 2);
}

#[test]
fn the_check_of_the_notes_does_not_load_the_graph() {
    let mut memory = Memory::new();
    limits(&mut memory, 5);
    uses(&mut memory, "One", json!([timeout()]));
    let path = memory._dir.path().join("a.redb");
    drop(memory.engine);
    let mut engine = LocalEngine::open_lazy(path).unwrap();
    let patch = json!({"document":"limits","record":"api","fields":{"timeout":6}});
    let result = engine.run_command("patch", patch).unwrap();
    assert_eq!(result["stale_notes"][0]["note"], "n1");
    assert!(!engine.is_loaded());
}

#[test]
fn a_search_ignores_empty_words_and_usual_endings() {
    let mut memory = Memory::new();
    memory.save(
        "Pages are cached for one hour",
        "The status of Redis is good.",
    );
    memory.save("Deploy on Friday", "What we do is in the runbook.");
    for query in ["caching", "How is the page cache?", "redis", "status"] {
        let found = memory.found(query);
        assert_eq!(
            (found.len(), &found[0]["record"]),
            (1, &json!("n1")),
            "{query}"
        );
    }
    for query in ["What is our vacation policy?", "how do we do this", "?"] {
        assert!(memory.found(query).is_empty(), "{query}");
    }
}

#[test]
fn a_note_names_the_session_that_made_it() {
    let mut memory = Memory::new();
    memory.save("Redis has the carts", "Postgres was too slow.");
    let auto = json!({"title":"Use pnpm","text":"Use pnpm.","kind":"preference","source":"auto"});
    let add = json!({"notes":[auto],"session":"s-1","saved":["n1","n9"]});
    let result = memory.run("add_notes", add.clone());
    let sessions = |memory: &mut Memory| -> Vec<Value> {
        let notes = memory.run("overview", json!({}))["notes"].take();
        let notes: Vec<Value> = serde_json::from_value(notes).unwrap();
        notes.iter().map(|note| note["session"].clone()).collect()
    };
    assert_eq!(sessions(&mut memory), ["s-1", "s-1"]);
    assert_eq!(memory.found("carts")[0]["fields"]["session"], "s-1");
    // The name of the field is not a word of the note.
    assert!(memory.found("session").is_empty());
    let again = memory.run("add_notes", add);
    assert_eq!(again["generation"], result["generation"]);
    // Nobody knows the session of the new version until its hook runs.
    memory.save("Redis has the carts", "Postgres was too slow for them.");
    assert_eq!(sessions(&mut memory), [Value::Null, json!("s-1")]);
    memory.run(
        "add_notes",
        json!({"notes":[],"session":"s-2","saved":["n1"]}),
    );
    assert_eq!(sessions(&mut memory), ["s-2", "s-1"]);
}
