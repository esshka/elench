//! The protocol and the tools that change the memory, in a session with the server in
//! memory.

#![allow(
    clippy::needless_pass_by_value,
    reason = "a call site gives a `json!` value"
)]

mod common;

use std::io::Cursor;

use common::{BERLIN, CLOCK, PARIS, PLAN, PLAN_NEW, QUESTION, Session, names, texts};
use elench_mcp::{PROTOCOL_VERSION, open_store};
use elench_runtime::EdgeClass;
use elench_runtime::mock::{MockSystem1, MockSystem2};
use serde_json::{Value, json};

#[test]
fn the_handshake_lists_the_tools_and_the_resources() {
    let mut session = Session::office();

    // A client with a newer protocol gets the version of this server, not an error.
    let hello = session.result(
        "initialize",
        json!({ "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": "test", "version": "0" } }),
    );
    assert_eq!(hello["protocolVersion"], PROTOCOL_VERSION);
    assert_eq!(
        hello["capabilities"],
        json!({ "tools": {}, "resources": {} })
    );
    assert_eq!(hello["serverInfo"]["name"], "elench");
    assert!(
        hello["instructions"]
            .as_str()
            .unwrap()
            .contains("elench_build_context_lock")
    );

    let initialized = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    assert_eq!(session.server.handle_line(&initialized.to_string()), None);
    assert_eq!(session.result("ping", Value::Null), json!({}));

    let tools = session.result("tools/list", json!({}));
    assert_eq!(
        names(&tools["tools"], "name"),
        [
            "elench_begin_task",
            "elench_ingest_fact",
            "elench_ingest_batch",
            "elench_add_derived",
            "elench_recompute_dirty",
            "elench_build_context_lock",
            "elench_search",
            "elench_add_rule",
            "elench_rules",
            "elench_prune_rules",
            "elench_rollback",
            "elench_graph_stats",
            "elench_cache_stats",
            "elench_list_dirty",
            "elench_get_node",
            "elench_list_nodes",
        ]
    );
    for tool in tools["tools"].as_array().unwrap() {
        assert!(
            tool["description"]
                .as_str()
                .is_some_and(|text| !text.is_empty())
        );
        assert_eq!(tool["inputSchema"]["type"], "object");
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
    }

    let resources = session.result("resources/list", json!({}));
    assert_eq!(
        names(&resources["resources"], "uri"),
        [
            "elench://graph/stats",
            "elench://rules",
            "elench://graph/dirty"
        ]
    );
    assert_eq!(resources["resources"][0]["mimeType"], "application/json");
}

#[test]
fn an_update_makes_the_plan_dirty_and_a_rebuild_replaces_it() {
    let mut session = Session::office();
    let (paris, plan, berlin) = session.stale_plan();

    assert_eq!(berlin["generation"], 3);
    assert_eq!(
        berlin["edges"],
        json!([{ "from": berlin["id"], "to": paris, "kind": "supersedes" }])
    );
    assert_eq!(berlin["dirtied"], json!([plan]));
    assert_eq!(
        session.tool("elench_graph_stats", json!({})),
        json!({
            "head_generation": 3, "nodes": 3, "facts": 2, "derived": 1, "rules": 0,
            "retired": 0, "edges": 2, "dirty": 1, "superseded": 1,
        })
    );

    // The superseded fact and the dirty plan are not in the context. The superseded
    // fact is the history of the fact that replaced it.
    let lock = session.lock(QUESTION);
    assert_eq!(lock["generation"], 3);
    assert_eq!(texts(&lock), [BERLIN]);
    assert_eq!(
        lock["active_nodes"][0]["replaces"],
        json!([{ "id": paris, "kind": "fact", "text": PARIS, "timestamp": 1 }])
    );
    assert_eq!(lock["dropped_conflicts"], json!([]));
    let no_history = session.tool(
        "elench_build_context_lock",
        json!({ "compact_state": "state", "query": QUESTION, "history_depth": 0, "max_tokens": null }),
    );
    assert_eq!(no_history["active_nodes"][0]["replaces"], json!([]));

    let report = session.tool("elench_recompute_dirty", json!({ "gen_time": 4 }));
    assert_eq!(report["generation"], 4);
    assert_eq!(
        (&report["kept"], &report["unchanged"]),
        (&json!([]), &json!([]))
    );
    assert_eq!(report["replaced"][0]["old"], plan.as_str());
    assert_eq!(session.tool("elench_graph_stats", json!({}))["dirty"], 0);

    // The new plan comes with the fact that it depends on.
    let lock = session.lock("train for the team");
    assert_eq!(texts(&lock), [PLAN_NEW, BERLIN]);
    let new_plan = lock["active_nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["kind"] == "derived")
        .unwrap();
    assert_eq!(new_plan["id"], report["replaced"][0]["new"]);
    assert_eq!(new_plan["replaces"][0]["text"], PLAN);

    assert_eq!(
        session.tool("elench_rollback", json!({ "target_gen": 2 })),
        json!({ "head_generation": 2 })
    );
    let stats = session.tool("elench_graph_stats", json!({}));
    assert_eq!(
        (&stats["head_generation"], &stats["nodes"], &stats["dirty"]),
        (&json!(2), &json!(2), &json!(0))
    );
    assert_eq!(texts(&session.lock("train for the team")), [PLAN, PARIS]);

    // No generation is erased: a rollback to a later generation is possible.
    session.tool("elench_rollback", json!({ "target_gen": 4 }));
    assert_eq!(
        texts(&session.lock("train for the team")),
        [PLAN_NEW, BERLIN]
    );
}

#[test]
fn a_rebuild_with_the_same_meaning_keeps_the_id() {
    let mut session = Session::new(
        MockSystem1::default()
            .edge(BERLIN, PARIS, EdgeClass::Supersedes)
            .equivalent(PLAN, PLAN_NEW, 0.9),
        MockSystem2::default().rewrite(PLAN, PLAN_NEW),
    );
    let (_, plan, _) = session.stale_plan();

    let report = session.tool("elench_recompute_dirty", json!({}));

    assert_eq!(report["kept"], json!([plan]));
    assert_eq!(report["replaced"], json!([]));
    assert_eq!(report["generation"], 4);
}

#[test]
fn a_call_with_no_time_uses_the_clock() {
    let fact =
        |arguments: Value| Session::office().tool("elench_ingest_fact", arguments)["id"].clone();

    let with_clock = fact(json!({ "text": PARIS, "source": "user" }));

    // The event time is a part of the id.
    assert_eq!(
        with_clock,
        fact(json!({ "text": PARIS, "source": "user", "event_time": CLOCK }))
    );
    assert_ne!(
        with_clock,
        fact(json!({ "text": PARIS, "source": "user", "event_time": 1 }))
    );
}

#[test]
fn a_batch_writes_one_generation() {
    let mut session = Session::office();

    let report = session.tool(
        "elench_ingest_batch",
        json!({ "facts": [
            { "text": PARIS, "source": "user", "event_time": 1, "trust": 0.5 },
            { "text": BERLIN, "source": "user", "event_time": 2, "relate": true },
        ], "gen_time": 7 }),
    );

    assert_eq!(report["generation"], 1);
    let facts = report["facts"].as_array().unwrap();
    assert_eq!(facts.len(), 2);
    assert_eq!(facts[1]["edges"][0]["kind"], "supersedes");
    assert_eq!(facts[1]["edges"][0]["to"], facts[0]["id"]);
    assert_eq!(
        session.tool("elench_graph_stats", json!({}))["head_generation"],
        1
    );

    let empty = session.tool("elench_ingest_batch", json!({ "facts": [] }));
    assert_eq!(empty, json!({ "generation": null, "facts": [] }));
}

#[test]
fn the_rules_have_a_tool_and_a_resource() {
    let mut session = Session::office();
    let cite = "Cite the source of each fact.";

    let first = session.tool("elench_add_rule", json!({ "text": cite }));
    let second = session.tool(
        "elench_add_rule",
        json!({ "text": "Give dates in ISO 8601.", "token_cost": 9, "gen_time": 5 }),
    );
    assert_eq!(
        (&first["generation"], &second["generation"]),
        (&json!(1), &json!(2))
    );

    let rules = session.tool("elench_rules", json!({}));
    let rules = rules["rules"].as_array().unwrap();
    assert_eq!(rules.len(), 2);
    let cost = |id: &Value| {
        let rule = rules.iter().find(|rule| &rule["id"] == id).unwrap();
        assert_eq!(rule["trials"], 0);
        rule["token_cost"].as_u64().unwrap()
    };
    // 29 characters: 8 tokens, with four characters for each token.
    assert_eq!((cost(&first["id"]), cost(&second["id"])), (8, 9));

    // A rule with no trial has a neutral mean, which is no evidence against it: it stays.
    for min_trials in [0, 1] {
        let report = session.tool(
            "elench_prune_rules",
            json!({ "max_rules": 5, "min_trials": min_trials, "gen_time": 6 }),
        );
        assert_eq!(report, json!({ "retired": [], "generation": null }));
    }

    let read = |session: &mut Session, uri: &str| {
        let result = session.result("resources/read", json!({ "uri": uri }));
        let content = &result["contents"][0];
        assert_eq!(
            (&content["uri"], &content["mimeType"]),
            (&json!(uri), &json!("application/json"))
        );
        serde_json::from_str::<Value>(content["text"].as_str().unwrap()).unwrap()
    };
    let rules = read(&mut session, "elench://rules");
    assert_eq!(rules, session.tool("elench_rules", json!({})));
    assert_eq!(rules["rules"].as_array().unwrap().len(), 2);
    let stats = read(&mut session, "elench://graph/stats");
    assert_eq!(stats, session.tool("elench_graph_stats", json!({})));
    assert_eq!((&stats["rules"], &stats["retired"]), (&json!(2), &json!(0)));

    assert_eq!(
        session.tool("elench_cache_stats", json!({})),
        json!({ "hits": 0, "misses": 0 })
    );
}

#[test]
fn a_bad_tool_call_is_a_result_with_an_error() {
    let mut session = Session::office();
    let fact = "elench_ingest_fact";

    assert_eq!(
        session.tool_error("elench_forget", json!({})),
        "unknown tool: elench_forget"
    );
    assert_eq!(
        session.tool_error(fact, json!({ "text": PARIS })),
        "`source` is necessary"
    );
    assert_eq!(
        session.tool_error(fact, json!({ "text": PARIS, "source": "user", "when": 1 })),
        "`when` is not a field of this tool"
    );
    assert_eq!(
        session.tool_error(fact, json!({ "text": 7, "source": "user" })),
        "`text` must be a string"
    );
    assert_eq!(
        session.tool_error(
            fact,
            json!({ "text": PARIS, "source": "user", "event_time": 1.5 })
        ),
        "`event_time` must be an integer"
    );
    assert_eq!(
        session.tool_error(fact, json!([])),
        "the arguments must be an object"
    );
    assert_eq!(
        session.tool_error(
            "elench_ingest_batch",
            json!({ "facts": [{ "text": PARIS }] })
        ),
        "`facts[0].source` is necessary"
    );
    assert_eq!(
        session.tool_error("elench_rollback", json!({ "target_gen": -1 })),
        "`target_gen` must be 0 or more"
    );
    assert_eq!(
        session.tool_error(
            "elench_add_derived",
            json!({ "text": PLAN, "manifest_ids": ["xyz"] })
        ),
        "`xyz` is not a node id"
    );
    // An error of the engine has the text of the engine.
    assert_eq!(
        session.tool_error("elench_rollback", json!({ "target_gen": 9 })),
        "generation 9 is not in the store"
    );
    let unknown = "0".repeat(64);
    assert!(
        !session
            .tool_error(
                "elench_add_derived",
                json!({ "text": PLAN, "manifest_ids": [unknown] })
            )
            .is_empty()
    );

    // No bad call changed the store.
    assert_eq!(
        session.tool("elench_graph_stats", json!({}))["head_generation"],
        Value::Null
    );
}

#[test]
fn a_bad_message_is_a_json_rpc_error() {
    let mut session = Session::office();
    let code = |answer: &Value| answer["error"]["code"].as_i64().unwrap();

    let answer: Value =
        serde_json::from_str(&session.server.handle_line("{not json").unwrap()).unwrap();
    assert_eq!((code(&answer), &answer["id"]), (-32700, &Value::Null));
    assert_eq!(
        answer["error"]["message"],
        "the message is not correct JSON"
    );

    assert_eq!(code(&session.send(&json!(7))), -32600);
    assert_eq!(code(&session.send(&json!([]))), -32600);
    assert_eq!(
        code(&session.send(&json!({ "jsonrpc": "2.0", "id": 1 }))),
        -32600
    );
    assert_eq!(code(&session.request("tools/forget", json!({}))), -32601);
    assert_eq!(
        code(&session.request("tools/call", json!({ "arguments": {} }))),
        -32602
    );
    assert_eq!(code(&session.request("resources/read", json!({}))), -32602);
    let unknown = session.request("resources/read", json!({ "uri": "elench://nodes" }));
    assert_eq!(code(&unknown), -32002);

    // A notification and an answer of the client get no answer.
    for silent in [
        json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": {} }),
        json!({ "jsonrpc": "2.0", "method": "tools/forget" }),
        json!({ "jsonrpc": "2.0", "id": 4, "result": {} }),
    ] {
        assert_eq!(session.server.handle_line(&silent.to_string()), None);
    }
}

#[test]
fn a_batch_of_messages_gets_one_array_of_answers() {
    let mut session = Session::office();

    let answers = session.send(&json!([
        { "jsonrpc": "2.0", "id": "a", "method": "ping" },
        { "jsonrpc": "2.0", "method": "notifications/initialized" },
        { "jsonrpc": "2.0", "id": "b", "method": "tools/forget" },
    ]));

    assert_eq!(answers.as_array().unwrap().len(), 2);
    assert_eq!(
        (&answers[0]["id"], &answers[0]["result"]),
        (&json!("a"), &json!({}))
    );
    assert_eq!(
        (&answers[1]["id"], &answers[1]["error"]["code"]),
        (&json!("b"), &json!(-32601))
    );

    let only_notifications = json!([{ "jsonrpc": "2.0", "method": "notifications/initialized" }]);
    assert_eq!(
        session.server.handle_line(&only_notifications.to_string()),
        None
    );
}

#[test]
fn serve_writes_one_line_for_each_request() {
    let mut session = Session::office();
    let input = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        "",
        "not json",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"elench_ingest_fact","arguments":{"text":"The office\nis in Paris.","source":"user"}}}"#,
    ]
    .join("\n");
    // A line that is not UTF-8 gets a parse error, and the server continues.
    let input = [b"\xff\xfe\n", input.as_bytes()].concat();
    let mut output = Vec::new();

    session
        .server
        .serve(Cursor::new(input), &mut output)
        .unwrap();

    let output = String::from_utf8(output).unwrap();
    assert!(output.ends_with('\n'));
    let answers: Vec<Value> = output
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(answers.len(), 4);
    assert_eq!(answers[0]["error"]["code"], -32700);
    assert_eq!(answers[1]["id"], 1);
    assert_eq!(answers[2]["error"]["code"], -32700);
    assert_eq!(answers[3]["result"]["structuredContent"]["generation"], 1);
}

#[test]
fn a_store_that_is_open_gives_an_error_that_says_what_to_do() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("elench.redb");
    let first = open_store(&path).unwrap();

    let error = open_store(&path).err().unwrap();
    assert!(error.contains("is open in a different process"), "{error}");
    assert!(error.contains("--store"), "{error}");

    drop(first);
    assert!(open_store(&path).is_ok());

    // The folder of a new store is made. A file in the place of the folder is an error.
    assert!(open_store(&folder.path().join("new").join("elench.redb")).is_ok());
    let below_a_file = open_store(&path.join("elench.redb")).err().unwrap();
    assert!(
        below_a_file.starts_with("cannot open the store"),
        "{below_a_file}"
    );
}

const TEAM: &str = "The office team has six persons.";

fn id(value: &Value) -> String {
    value["id"].as_str().unwrap().to_string()
}

fn sorted(ids: &[&str]) -> Value {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    json!(ids)
}

fn add_fact(session: &mut Session, text: &str, time: i64, task: Option<&str>) -> Value {
    session.tool(
        "elench_ingest_fact",
        json!({ "text": text, "source": "user", "event_time": time, "task": task }),
    )
}

/// Paris and the team are in the memory, and the task has read the two.
fn read_two_facts(session: &mut Session) -> (String, String) {
    let paris = id(&add_fact(session, PARIS, 1, None));
    let team = id(&add_fact(session, TEAM, 1, None));
    session.tool("elench_begin_task", json!({ "task": "trip" }));
    let found = session.tool(
        "elench_search",
        json!({ "query": "office", "task": "trip" }),
    );
    let mut ids = names(&found["items"], "id");
    ids.sort_unstable();
    assert_eq!(json!(ids), sorted(&[&paris, &team]));
    assert_eq!(found["dirty_ids"], json!([]));
    (paris, team)
}

#[test]
fn a_task_records_a_source_that_the_agent_does_not_name() {
    let mut session = Session::office();
    let (paris, team) = read_two_facts(&mut session);

    let plan = session.tool(
        "elench_add_derived",
        json!({ "text": PLAN, "task": "trip", "cited_ids": [team], "event_time": 2 }),
    );
    assert_eq!(plan["manifest_ids"], sorted(&[&paris, &team]));
    assert_eq!(plan["cited_ids"], json!([team]));
    assert_eq!(plan["dirty"], false);

    // The agent did not name Paris, and the change of Paris makes the plan dirty.
    let berlin = add_fact(&mut session, BERLIN, 3, None);
    assert_eq!(berlin["dirtied"], json!([plan["id"]]));
    let found = session.tool("elench_search", json!({ "query": "Paris train team" }));
    assert_eq!(found["dirty_ids"], json!([plan["id"]]));
    assert!(!names(&found["items"], "text").contains(&PLAN.to_string()));
}

#[test]
fn a_fact_that_was_replaced_after_the_read_makes_the_conclusion_dirty() {
    let mut session = Session::office();
    let (paris, team) = read_two_facts(&mut session);
    // Not in the task: the agent did not see the new fact.
    let berlin = id(&add_fact(&mut session, BERLIN, 2, None));

    let plan = session.tool(
        "elench_add_derived",
        json!({ "text": PLAN, "task": "trip", "event_time": 3 }),
    );
    assert_eq!(plan["dirty"], true);
    assert_eq!(plan["manifest_ids"], sorted(&[&paris, &team]));

    // Now the agent reads the new fact too.
    session.tool(
        "elench_get_node",
        json!({ "node_id": berlin, "task": "trip" }),
    );
    let plan = session.tool(
        "elench_add_derived",
        json!({ "text": PLAN_NEW, "task": "trip", "cited_ids": [paris], "event_time": 3 }),
    );
    assert_eq!(plan["dirty"], false);
    assert_eq!(plan["manifest_ids"], sorted(&[&berlin, &team]));
    assert_eq!(plan["cited_ids"], json!([berlin]));
}

#[test]
fn a_fact_that_the_task_records_is_a_source() {
    let mut session = Session::office();
    let (_, team) = read_two_facts(&mut session);
    let berlin = id(&add_fact(&mut session, BERLIN, 2, Some("trip")));
    let given = id(&add_fact(&mut session, "Trains are slow.", 2, None));

    // `manifest_ids` adds a source. It does not remove one.
    let plan = session.tool(
        "elench_add_derived",
        json!({ "text": PLAN_NEW, "task": "trip", "manifest_ids": [given], "event_time": 3 }),
    );
    assert_eq!(plan["dirty"], false);
    assert_eq!(plan["manifest_ids"], sorted(&[&berlin, &team, &given]));
}

#[test]
fn an_old_value_and_a_rule_are_not_sources() {
    let mut session = Session::office();
    let (_, team) = read_two_facts(&mut session);
    session.tool("elench_begin_task", json!({ "task": "other" }));
    let rule = session.tool("elench_add_rule", json!({ "text": "Cite the source." }));
    let berlin = id(&add_fact(&mut session, BERLIN, 5, None));
    let paris = names(
        &session.tool("elench_get_node", json!({ "node_id": berlin }))["replaces"],
        "id",
    );
    for node in [&id(&rule), &paris[0]] {
        session.tool(
            "elench_get_node",
            json!({ "node_id": node, "task": "other" }),
        );
    }
    session.tool(
        "elench_list_nodes",
        json!({ "include_superseded": true, "task": "other" }),
    );

    let plan = session.tool(
        "elench_add_derived",
        json!({ "text": PLAN_NEW, "task": "other", "event_time": 6 }),
    );
    assert_eq!(plan["manifest_ids"], sorted(&[&berlin, &team]));
}

#[test]
fn a_call_with_a_task_that_is_not_open_changes_nothing() {
    let mut session = Session::office();
    let arguments = json!({ "text": PARIS, "source": "user", "task": "trip" });
    let error = session.tool_error("elench_ingest_fact", arguments);
    assert!(error.contains("`trip` is not open"), "{error}");
    let stats = session.tool("elench_graph_stats", json!({}));
    assert_eq!(stats["nodes"], 0);

    session.tool("elench_begin_task", json!({ "task": "trip" }));
    let error = session.tool_error("elench_begin_task", json!({ "task": "trip" }));
    assert_eq!(error, "the task `trip` is already open");
    // The task read nothing.
    session.tool_error(
        "elench_add_derived",
        json!({ "text": PLAN, "task": "trip" }),
    );
    let error = session.tool_error("elench_add_derived", json!({ "text": PLAN }));
    assert_eq!(error, "`manifest_ids` is necessary if you give no `task`");

    // After a rollback, an item that the task read can be out of the graph.
    add_fact(&mut session, PARIS, 1, Some("trip"));
    add_fact(&mut session, TEAM, 1, Some("trip"));
    session.tool("elench_rollback", json!({ "target_gen": 1 }));
    let error = session.tool_error("elench_search", json!({ "query": "x", "task": "trip" }));
    assert!(error.contains("`trip` is not open"), "{error}");
}

#[test]
fn a_failed_rebuild_is_in_the_result() {
    let mut system2 = MockSystem2::default();
    system2.broken.insert(PLAN.into());
    let system1 = MockSystem1::default().edge(BERLIN, PARIS, EdgeClass::Supersedes);
    let mut session = Session::new(system1, system2);
    let (_, plan, _) = session.stale_plan();

    let result = session.tool("elench_recompute_dirty", json!({}));

    assert_eq!(result["generation"], Value::Null);
    assert_eq!(result["failed"][0]["id"], json!(plan));
    assert!(result["failed"][0]["error"].is_string());
    assert_eq!(result["blocked"], json!([]));
}

#[test]
fn a_rebuild_names_a_number_that_no_source_has() {
    let system1 = MockSystem1::default().edge(BERLIN, PARIS, EdgeClass::Supersedes);
    let system2 = MockSystem2::default().rewrite(PLAN, "Book 12 seats to Berlin.");
    let mut session = Session::new(system1, system2);
    session.stale_plan();

    let result = session.tool("elench_recompute_dirty", json!({}));

    let new = &result["replaced"][0]["new"];
    let expected = json!([{ "id": new, "numbers": ["12"] }]);
    assert_eq!(result["unsourced_numbers"], expected);
}

#[test]
fn a_rebuild_of_the_dirty_items_of_a_context_leaves_the_others() {
    let mut session = Session::office();
    let (paris, plan, _) = session.stale_plan();
    // Its text has no word of the query, so the context does not name it.
    let other = session.tool(
        "elench_add_derived",
        json!({ "text": "Order lunch.", "manifest_ids": [paris], "event_time": 5 }),
    );
    let other = id(&other);
    let query = json!({ "compact_state": "s", "query": "train for the team" });
    let context = session.tool("elench_build_context_lock", query.clone());
    assert_eq!(context["dirty_ids"], json!([plan]));

    let nothing = session.tool("elench_recompute_dirty", json!({ "ids": [] }));
    assert_eq!(nothing["generation"], Value::Null);
    let rebuilt = session.tool(
        "elench_recompute_dirty",
        json!({ "ids": context["dirty_ids"] }),
    );
    assert_eq!(names(&rebuilt["replaced"], "old"), [plan]);

    let context = session.tool("elench_build_context_lock", query);
    assert_eq!(context["dirty_ids"], json!([]));
    assert!(
        names(&context["active_nodes"], "text")
            .iter()
            .any(|text| *text == PLAN_NEW)
    );
    let waiting = session.tool("elench_list_dirty", json!({}));
    assert!(waiting.to_string().contains(&other));

    session.tool("elench_recompute_dirty", json!({ "ids": null }));
    let waiting = session.tool("elench_list_dirty", json!({}));
    assert!(!waiting.to_string().contains(&other));
}
