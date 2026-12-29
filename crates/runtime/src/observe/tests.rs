use elench_core::{EdgeKind, EvidenceGraph, NodeId, RewardEstimator};
use serde_json::{Value, json};

use super::{Filter, MemoryView};
use crate::local::LocalEngine;

fn of_type<'a>(list: &'a Value, name: &str) -> Vec<&'a Value> {
    let list = list.as_array().unwrap();
    list.iter().filter(|entry| entry["type"] == name).collect()
}

/// A price, a plan from the price, and a summary from the plan.
fn plan() -> (EvidenceGraph, [NodeId; 3]) {
    let mut graph = EvidenceGraph::new();
    let price = graph
        .insert_fact("The price is 100.", "shop", 1, 1.0)
        .unwrap();
    let plan = graph.insert_derived("Pay 100.", 2, &[price]).unwrap();
    let summary = graph
        .insert_derived("One payment of 100.", 3, &[plan])
        .unwrap();
    (graph, [price, plan, summary])
}

fn change_price(graph: &mut EvidenceGraph, old: NodeId) -> NodeId {
    let new = graph
        .insert_fact("The price is 110.", "shop", 4, 1.0)
        .unwrap();
    graph.add_edge(new, old, EdgeKind::Supersedes).unwrap();
    new
}

#[test]
fn a_memory_with_no_change_needs_no_attention() {
    let overview = MemoryView::new(plan().0).overview();
    assert_eq!(overview["attention"], json!([]));
    assert_eq!(overview["counts"]["conclusion"], json!({ "current": 2 }));
    assert_eq!(overview["local"], false);
}

#[test]
fn one_change_is_one_problem_with_all_its_results() {
    let (mut graph, [price, _, summary]) = plan();
    let new = change_price(&mut graph, price);
    let view = MemoryView::new(graph);
    let overview = view.overview();
    assert_eq!(overview["attention_total"], 1);
    let problem = &overview["attention"][0];
    assert_eq!(
        (&problem["type"], &problem["count"]),
        (&json!("stale"), &json!(2))
    );
    assert_eq!(problem["cause"]["old"]["id"], price.to_string());
    assert_eq!(problem["cause"]["new"][0]["id"], new.to_string());

    // The summary does not use the price itself, and it shows the price as the cause.
    let item = view.item(summary).unwrap();
    assert_eq!(item["state"], "stale");
    assert_eq!(item["causes"][0]["old"]["id"], price.to_string());
}

#[test]
fn a_newer_fact_that_contradicts_a_conclusion_is_a_problem() {
    let (mut graph, [_, plan, summary]) = plan();
    let fact = graph
        .insert_fact("The shop is closed.", "shop", 9, 1.0)
        .unwrap();
    graph.add_edge(fact, plan, EdgeKind::Contradicts).unwrap();
    let view = MemoryView::new(graph);
    let overview = view.overview();
    let problem = of_type(&overview["attention"], "contradicted")[0];
    assert_eq!(
        (&problem["count"], &problem["fact"]["id"]),
        (&json!(2), &json!(fact.to_string()))
    );
    assert_eq!(view.item(summary).unwrap()["state"], "contradicted");
}

#[test]
fn a_conflict_and_a_number_with_no_source_are_checks() {
    let (mut graph, [price, ..]) = plan();
    let other = graph
        .insert_fact("The price is 90.", "web", 1, 0.5)
        .unwrap();
    graph.add_edge(other, price, EdgeKind::Contradicts).unwrap();
    graph.add_edge(price, other, EdgeKind::Contradicts).unwrap();
    graph.insert_derived("Pay 777.", 5, &[price]).unwrap();
    let overview = MemoryView::new(graph).overview();
    assert_eq!(of_type(&overview["attention"], "conflict").len(), 1);
    assert_eq!(
        of_type(&overview["attention"], "number")[0]["numbers"],
        json!(["777"])
    );
}

#[test]
fn a_change_tells_what_is_new_replaced_stale_rebuilt_and_confirmed() {
    let (graph, [price, plan, summary]) = plan();
    let first = MemoryView::new(graph.clone());
    let start = first.change(None);
    assert_eq!(start.as_array().unwrap().len(), 2);
    let added = of_type(&start, "added");
    assert_eq!(
        (&added[0]["kind"], &added[0]["count"]),
        (&json!("conclusion"), &json!(2))
    );

    let mut graph = graph;
    let new = change_price(&mut graph, price);
    let second = MemoryView::new(graph.clone());
    let change = second.change(Some(&first));
    assert_eq!(change.as_array().unwrap().len(), 2, "{change}");
    assert_eq!(
        of_type(&change, "replaced")[0]["items"][0]["new"][0]["id"],
        new.to_string()
    );
    assert_eq!(of_type(&change, "stale")[0]["count"], 2);

    // A conclusion that stays stale is not news.
    let mut later = graph.clone();
    later
        .insert_fact("The shop is open.", "shop", 5, 1.0)
        .unwrap();
    let change = MemoryView::new(later).change(Some(&second));
    assert_eq!(change.as_array().unwrap().len(), 1, "{change}");

    let rebuilt = graph.insert_derived("Pay 110.", 5, &[new]).unwrap();
    graph.add_edge(rebuilt, plan, EdgeKind::Supersedes).unwrap();
    graph.replace_manifest(summary, &[rebuilt]).unwrap();
    graph.clear_dirty(summary).unwrap();
    let change = MemoryView::new(graph).change(Some(&second));
    assert_eq!(change.as_array().unwrap().len(), 2, "{change}");
    assert_eq!(
        of_type(&change, "rebuilt")[0]["items"][0]["new"][0]["text"],
        "Pay 110."
    );
    assert_eq!(
        of_type(&change, "confirmed")[0]["items"][0]["id"],
        summary.to_string()
    );
}

#[test]
fn a_fact_and_its_update_in_one_generation_are_two_new_facts() {
    let (mut graph, [price, ..]) = plan();
    change_price(&mut graph, price);
    let change = MemoryView::new(graph).change(None);
    let added = of_type(&change, "added");
    let facts = added.iter().find(|event| event["kind"] == "fact").unwrap();
    assert_eq!(facts["count"], 2);
}

#[test]
fn the_counts_include_what_the_lists_leave_out() {
    let mut graph = EvidenceGraph::new();
    let prices: Vec<NodeId> = (0..40)
        .map(|n| {
            graph
                .insert_fact(format!("price {n}"), "shop", n, 1.0)
                .unwrap()
        })
        .collect();
    let total = graph.insert_derived("the total", 50, &prices).unwrap();
    for (n, &old) in prices.iter().enumerate() {
        graph
            .insert_derived(format!("bill {n}"), 50, &[old])
            .unwrap();
        let new = graph
            .insert_fact(format!("new price {n}"), "shop", 99, 1.0)
            .unwrap();
        graph.add_edge(new, old, EdgeKind::Supersedes).unwrap();
    }
    let view = MemoryView::new(graph);
    let overview = view.overview();
    assert_eq!(
        (&overview["changes"], &overview["checks"]),
        (&json!(40), &json!(0))
    );
    let shown = overview["attention"].as_array().unwrap();
    assert_eq!(shown.len(), super::GROUPS);
    assert!(shown.iter().all(|problem| problem["count"] == 2));
    let item = view.item(total).unwrap();
    assert_eq!(item["cause_count"], 40);
    assert_eq!(item["causes"].as_array().unwrap().len(), super::GROUPS);
}

#[test]
fn a_change_of_a_rule_is_in_the_history() {
    let mut graph = EvidenceGraph::new();
    let rule = graph.insert_rule("Cite the source.", 4).unwrap();
    let first = MemoryView::new(graph.clone());
    graph
        .record_reward(rule, 1.0, RewardEstimator::SampleMean)
        .unwrap();
    let second = MemoryView::new(graph.clone());
    assert_eq!(of_type(&second.change(Some(&first)), "scored").len(), 1);
    graph.retire_rule(rule).unwrap();
    let third = MemoryView::new(graph);
    assert_eq!(of_type(&third.change(Some(&second)), "retired").len(), 1);
}

#[test]
fn a_search_obeys_the_words_the_kind_and_the_state() {
    let (mut graph, [price, ..]) = plan();
    change_price(&mut graph, price);
    let view = MemoryView::new(graph);
    let total = |query, kind, state| {
        view.items(Filter { query, kind, state }, 1)["total"]
            .as_u64()
            .unwrap()
    };
    // The replaced price is history.
    assert_eq!(total("", "", ""), 3);
    assert_eq!(total("", "", "replaced"), 1);
    assert_eq!(total("PRICE", "fact", ""), 1);
    assert_eq!(total("shop", "", ""), 1);
    assert_eq!(total("", "conclusion", "stale"), 2);
    assert_eq!(
        view.items(Filter::default(), 1)["items"][0]["text"],
        "The price is 110."
    );
}

#[test]
fn a_long_text_is_cut_in_a_list_and_full_in_the_item() {
    let mut graph = EvidenceGraph::new();
    let text = "é".repeat(900);
    let id = graph.insert_fact(text.as_str(), "user", 1, 1.0).unwrap();
    let view = MemoryView::new(graph);
    let shown = view.items(Filter::default(), 1)["items"][0]["text"].clone();
    assert_eq!(shown.as_str().unwrap().chars().count(), 401);
    assert_eq!(view.item(id).unwrap()["text"], text);
}

#[test]
fn a_local_store_shows_names_values_and_absent_fields() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = LocalEngine::open_lazy(dir.path().join("a.redb")).unwrap();
    let mut call = |name: &str, arguments: Value| engine.run_command(name, arguments).unwrap();
    let price = json!({"op":"field","document":"orders","record":"A","field":"price"});
    let records = |fields: Value| json!({"document":"orders","records":{"A":fields}});
    call(
        "ingest_document",
        records(json!({"price":100,"note":"new"})),
    );
    call("define", json!({"name":"total","arg":"A","formula":price}));
    call(
        "patch",
        json!({"document":"orders","record":"A","fields":{"price":110}}),
    );

    let view = MemoryView::new(engine.load().unwrap().graph().clone());
    let overview = view.overview();
    assert_eq!(overview["local"], true);
    assert_eq!(overview["counts"]["formula"], json!({ "current": 1 }));
    // The formula is in the memory, and a list of all items leaves it out.
    assert_eq!(view.items(Filter::default(), 9)["total"], 3);
    let problem = &overview["attention"][0];
    assert_eq!(problem["cause"]["old"]["title"], "orders / A / price");
    assert_eq!(problem["cause"]["old"]["text"], "100");
    assert_eq!(problem["cause"]["new"][0]["text"], "110");
    assert_eq!(problem["items"][0]["title"], "total(A)");
    assert_eq!(problem["items"][0]["time"], Value::Null);

    engine
        .run_command("ingest_document", records(json!({"note":"new"})))
        .unwrap();
    engine.run_command("recompute_dirty", json!({})).unwrap();
    let view = MemoryView::new(engine.load().unwrap().graph().clone());
    let overview = view.overview();
    let problem = of_type(&overview["attention"], "no_value")[0];
    assert_eq!(problem["items"][0]["text"], "needs orders / A / price");
    assert_eq!(overview["counts"]["fact"]["removed"], 1);
    // The replaced formula is in the list of its state.
    let count = |state: &str| {
        let kinds = overview["counts"].as_object().unwrap().values();
        kinds.filter_map(|kind| kind[state].as_u64()).sum::<u64>()
    };
    let filter = Filter {
        state: "replaced",
        ..Filter::default()
    };
    assert_eq!(view.items(filter, 9)["total"], count("replaced"));
}

#[test]
fn a_field_that_never_had_a_value_is_not_removed() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = LocalEngine::open_lazy(dir.path().join("a.redb")).unwrap();
    let records = json!({"document":"orders","records":{"A":{"price":100}}});
    engine.run_command("ingest_document", records).unwrap();
    let before = MemoryView::new(engine.load().unwrap().graph().clone());
    let formula =
        json!({"op":"field","document":"orders","record":"A","field":"discount","default":0});
    engine
        .run_command("define", json!({"name":"discount","formula":formula}))
        .unwrap();
    let view = MemoryView::new(engine.load().unwrap().graph().clone());
    assert_eq!(
        view.overview()["counts"]["fact"],
        json!({"absent":1,"current":1})
    );
    let change = view.change(Some(&before));
    assert!(
        of_type(&change, "added")
            .iter()
            .all(|event| event["kind"] != "fact")
    );
}

#[test]
fn a_local_list_keeps_a_document_together_after_a_change() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = LocalEngine::open_lazy(dir.path().join("a.redb")).unwrap();
    let mut call = |name: &str, arguments: Value| engine.run_command(name, arguments).unwrap();
    for document in ["a", "b"] {
        let records = json!({"X":{"m":1,"n":1},"Y":{"m":1}});
        call(
            "ingest_document",
            json!({"document":document,"records":records}),
        );
    }
    let sum = json!({"op":"sum_field","document":"a","field":"m"});
    call("define", json!({"name":"total","formula":sum}));
    call(
        "patch",
        json!({"document":"b","record":"X","fields":{"n":2}}),
    );
    let view = MemoryView::new(engine.load().unwrap().graph().clone());
    let found = view.items(Filter::default(), 9);
    let items = found["items"].as_array().unwrap();
    assert_eq!(items[0]["title"], "total");
    assert_eq!(items[0].get("cell"), None);
    let cells: Vec<Value> = items[1..].iter().map(|item| item["cell"].clone()).collect();
    assert_eq!(
        json!(cells),
        json!([
            ["a", "X", "m"],
            ["a", "X", "n"],
            ["a", "Y", "m"],
            ["b", "X", "m"],
            ["b", "X", "n"],
            ["b", "Y", "m"]
        ])
    );
    let text = |kind| {
        let filter = Filter {
            kind,
            ..Filter::default()
        };
        view.items(filter, 1)["items"][0]["text"].clone()
    };
    assert_eq!(text("formula"), "sum(a.m)");
    assert_eq!(text("list"), "X, Y");
}

#[test]
fn a_note_with_a_changed_source_is_a_check() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = LocalEngine::open_lazy(dir.path().join("a.redb")).unwrap();
    let mut run = |operation: &str, arguments: Value| {
        engine.run_command(operation, arguments).unwrap();
        MemoryView::new(engine.load().unwrap().graph().clone())
    };
    let limits = |timeout: i64| json!({"document":"limits","records":{"api":{"timeout":timeout}}});
    run("ingest_document", limits(5));
    let source = json!({"document":"limits","record":"api","field":"timeout"});
    let note = json!({"title":"The timeout is short","text":"x","kind":"fact","uses":[source]});
    let view = run("save_note", note);
    assert_eq!(view.overview()["attention"], json!([]));
    // The list shows the name of the source, not its digest.
    let items = view.items(
        Filter {
            query: "limits",
            ..Filter::default()
        },
        10,
    );
    let texts: Vec<&Value> = items["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| &i["text"])
        .collect();
    assert!(
        texts.contains(&&json!("limits / api / timeout")),
        "{texts:?}"
    );

    let overview = run("ingest_document", limits(8)).overview();
    let problem = &overview["attention"][0];
    assert_eq!(
        (&problem["type"], &overview["checks"]),
        (&json!("note"), &json!(1))
    );
    let change = json!([{"source":"limits / api / timeout","was":5,"now":8}]);
    assert_eq!(problem["changes"], change);
    let item = &problem["items"][0];
    assert_eq!(
        (&item["text"], &item["state"]),
        (&json!("The timeout is short"), &json!("stale"))
    );
    assert_eq!(
        run("ingest_document", limits(5)).overview()["attention"],
        json!([])
    );
}
