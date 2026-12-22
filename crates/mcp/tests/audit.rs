//! The tools that examine the memory, in a session with the server in memory.

mod common;

use common::{PARIS, PLAN, Session, names};
use serde_json::{Value, json};

/// Paris, a plan made from Paris, Berlin and a rule: the ids of the four.
fn stale_plan_and_rule(session: &mut Session) -> [String; 4] {
    let (paris, plan, berlin) = session.stale_plan();
    let berlin = berlin["id"].as_str().unwrap().to_string();
    let rule = session.tool("elench_add_rule", json!({ "text": "Cite the source." }));
    [
        paris,
        plan,
        berlin,
        rule["id"].as_str().unwrap().to_string(),
    ]
}

#[test]
fn the_audit_tools_show_a_stale_plan_and_each_node() {
    let mut session = Session::office();
    let [paris, plan, berlin, rule] = stale_plan_and_rule(&mut session);

    let dirty = session.tool("elench_list_dirty", json!({}));
    assert_eq!(
        dirty,
        json!({ "dirty": [{
            "id": plan, "text": PLAN, "timestamp": 2, "manifest_ids": [paris],
            "superseded_dependencies": [paris], "dirty_dependencies": [],
        }] })
    );
    let resource = session.result("resources/read", json!({ "uri": "elench://graph/dirty" }));
    assert_eq!(resource["contents"][0]["text"], dirty.to_string());

    let mut old_fact = session.tool("elench_get_node", json!({ "node_id": paris }));
    let edges = old_fact["edges"].take();
    assert_eq!(
        old_fact,
        json!({
            "id": paris, "kind": "fact", "text": PARIS, "source": "user", "timestamp": 1,
            "trust": 1.0, "superseded": true, "replaces": [], "edges": null,
        })
    );
    let edges = edges.as_array().unwrap();
    assert_eq!(edges.len(), 2);
    assert!(edges.contains(&json!({ "from": plan, "to": paris, "kind": "depends_on" })));
    assert!(edges.contains(&json!({ "from": berlin, "to": paris, "kind": "supersedes" })));

    let new_fact = session.tool("elench_get_node", json!({ "node_id": berlin }));
    assert_eq!(new_fact["superseded"], false);
    assert_eq!(
        new_fact["replaces"],
        json!([{ "id": paris, "kind": "fact", "text": PARIS, "timestamp": 1 }])
    );
    // A very large depth is not an error, and depth 0 gives no history.
    for (depth, replaced) in [(i64::MAX, 1), (0, 0)] {
        let arguments = json!({ "node_id": berlin, "history_depth": depth });
        let node = session.tool("elench_get_node", arguments);
        assert_eq!(node["replaces"].as_array().unwrap().len(), replaced);
    }
    let stale = session.tool("elench_get_node", json!({ "node_id": plan }));
    assert_eq!(
        (&stale["kind"], &stale["dirty"], &stale["manifest_ids"]),
        (&json!("derived"), &json!(true), &json!([paris]))
    );
    // A rule has the values that `elench_rules` gives.
    let listed = session.tool("elench_rules", json!({}))["rules"][0].clone();
    let node = session.tool("elench_get_node", json!({ "node_id": rule }));
    for key in ["id", "text", "trials", "mean", "lcb", "token_cost"] {
        assert_eq!(node[key], listed[key], "{key}");
    }
    assert_eq!(
        (&node["kind"], &node["retired"]),
        (&json!("rule"), &json!(false))
    );
}

#[test]
fn a_list_has_the_newest_node_first_and_a_bad_call_is_an_error() {
    let mut session = Session::office();
    let [paris, plan, berlin, rule] = stale_plan_and_rule(&mut session);

    // The rule has no time, so it is last.
    let listed = |session: &mut Session, arguments: Value| {
        let nodes = session.tool("elench_list_nodes", arguments)["nodes"].clone();
        names(&nodes, "id")
    };
    assert_eq!(
        listed(&mut session, json!({})),
        [berlin.clone(), plan, rule.clone()]
    );
    let all_facts = json!({ "kind": "fact", "include_superseded": true });
    assert_eq!(listed(&mut session, all_facts), [berlin.clone(), paris]);
    assert_eq!(
        listed(&mut session, json!({ "kind": "rule", "limit": 5 })),
        [rule]
    );
    assert_eq!(listed(&mut session, json!({ "limit": 1 })), [berlin]);
    assert!(listed(&mut session, json!({ "limit": 0 })).is_empty());
    let entry = &session.tool("elench_list_nodes", json!({ "limit": 1 }))["nodes"][0];
    assert_eq!(
        (&entry["kind"], &entry["timestamp"], &entry["superseded"]),
        (&json!("fact"), &json!(3), &json!(false))
    );

    let unknown = "0".repeat(64);
    assert_eq!(
        session.tool_error("elench_get_node", json!({ "node_id": unknown })),
        format!("node {unknown} is not in the graph")
    );
    assert_eq!(
        session.tool_error("elench_get_node", json!({ "node_id": "xyz" })),
        "`xyz` is not a node id"
    );
    assert_eq!(
        session.tool_error("elench_get_node", json!({})),
        "`node_id` is necessary"
    );
    assert_eq!(
        session.tool_error("elench_list_nodes", json!({ "kind": "plan" })),
        "`plan` is not a node kind: use `fact`, `derived` or `rule`"
    );
    assert_eq!(
        session.tool_error("elench_list_nodes", json!({ "limit": -1 })),
        "`limit` must be 0 or more"
    );

    // No audit tool wrote a generation: the rule was the last change.
    let stats = session.tool("elench_graph_stats", json!({}));
    assert_eq!(
        (&stats["head_generation"], &stats["dirty"]),
        (&json!(4), &json!(1))
    );
    // A fact accepts the time of its generation.
    let late = json!({ "text": "The team has ten persons.", "source": "user", "gen_time": 9 });
    assert_eq!(session.tool("elench_ingest_fact", late)["generation"], 5);
}
