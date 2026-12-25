use super::*;
use crate::local::LazyLocalEngine;

fn field(name: &str) -> Value {
    json!({"op":"field","document":"orders","record":{"var":"arg"},"field":name})
}

fn subtotal() -> Value {
    json!({"op":"multiply","left":field("price"),"right":field("units")})
}

fn bill() -> Value {
    json!({"op":"add","left":{"op":"output","name":"subtotal","arg":{"var":"arg"}},"right":field("fee")})
}

fn run(db: &mut LazyLocalEngine, operation: &str, arguments: Value) -> Value {
    db.run_command(operation, arguments).unwrap()
}

fn fails(db: &mut LazyLocalEngine, operation: &str, arguments: Value) -> String {
    db.run_command(operation, arguments)
        .unwrap_err()
        .to_string()
}

fn define_rule(db: &mut LazyLocalEngine, name: &str, formula: &Value) -> Value {
    run(db, "define", json!({"name":name,"formula":formula}))
}

fn get(db: &mut LazyLocalEngine, name: &str, arg: &str) -> Value {
    run(db, "get", json!({"name":name,"arg":arg}))
}

fn ingest(db: &mut LazyLocalEngine, records: Value) {
    let mut arguments = json!({"document":"orders"});
    arguments["records"] = records;
    run(db, "ingest_document", arguments);
}

fn shop(path: &std::path::Path, strict: bool) -> LazyLocalEngine {
    let mut db = LocalEngine::open_lazy_with_mode(path, strict).unwrap();
    ingest(
        &mut db,
        json!({"A":{"price":100,"units":2,"fee":5},"B":{"price":60,"units":1,"fee":5}}),
    );
    // The consumer comes first: a rule is not calculated when it is saved.
    define_rule(&mut db, "bill", &bill());
    define_rule(&mut db, "subtotal", &subtotal());
    db
}

#[test]
fn one_rule_answers_for_each_record_after_a_restart() {
    for strict in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        drop(shop(&path, strict));
        let mut db = LocalEngine::open_lazy_with_mode(&path, strict).unwrap();
        assert_eq!(get(&mut db, "bill", "A"), json!({"found":true,"value":205}));
        assert_eq!(get(&mut db, "bill", "B")["value"], 65);
        let head = db.head_generation();
        assert_eq!(get(&mut db, "bill", "A")["value"], 205);
        assert_eq!(db.head_generation(), head, "a second read writes nothing");

        let change = run(
            &mut db,
            "patch",
            json!({"document":"orders","record":"A","fields":{"price":110},"recompute":true}),
        );
        assert_eq!(change["processed"].as_array().unwrap().len(), 2);
        assert_eq!(get(&mut db, "bill", "A")["value"], 225);
        assert_eq!(get(&mut db, "bill", "B")["value"], 65);
    }
}

#[test]
fn a_rule_answers_for_a_record_that_came_later() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = shop(&dir.path().join("db"), false);
    ingest(&mut db, json!({"C":{"price":7,"units":3,"fee":1}}));
    assert_eq!(get(&mut db, "bill", "C")["value"], 22);
}

#[test]
fn a_new_rule_changes_its_outputs_and_keeps_an_explicit_formula() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = shop(&dir.path().join("db"), false);
    get(&mut db, "bill", "A");
    let own = json!({"op":"field","document":"orders","record":"B","field":"price"});
    run(
        &mut db,
        "define",
        json!({"name":"subtotal","arg":"B","formula":own}),
    );
    assert_eq!(get(&mut db, "bill", "B")["value"], 65);
    let before = db.head_generation().unwrap();

    let result = define_rule(&mut db, "subtotal", &field("price"));
    assert_eq!(result["value"], Value::Null);
    assert_eq!(result["processed"].as_array().unwrap().len(), 2);
    assert_eq!(get(&mut db, "bill", "A")["value"], 105);
    ingest(
        &mut db,
        json!({"A":{"price":100,"units":2,"fee":5},"B":{"price":60,"units":9,"fee":5}}),
    );
    assert_eq!(get(&mut db, "subtotal", "B")["value"], 60);

    run(&mut db, "rollback", json!({"target_gen":before}));
    assert_eq!(get(&mut db, "bill", "A")["value"], 205);
    let head = db.head_generation();
    define_rule(&mut db, "subtotal", &subtotal());
    assert_eq!(db.head_generation(), head, "the same rule writes nothing");
}

// JSON text can change the last digit of a number each time that the store reads it.
#[test]
fn a_rule_finds_its_outputs_with_each_number() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = shop(&dir.path().join("db"), false);
    for (n, number) in [
        6.471_561_653_193_026e-21,
        1.234_567_890_123_456_7e-9,
        0.1,
        9.87e19,
    ]
    .into_iter()
    .enumerate()
    {
        let name = format!("scaled{n}");
        let scale = json!({"op":"literal","value":number});
        let scaled = json!({"op":"multiply","left":field("price"),"right":scale});
        define_rule(&mut db, &name, &scaled);
        get(&mut db, &name, "A");
        let head = db.head_generation();
        define_rule(&mut db, &name, &scaled);
        assert_eq!(db.head_generation(), head, "{number}");
        for units in ["units", "price"] {
            let next = json!({"op":"multiply","left":field(units),"right":scale});
            define_rule(&mut db, &name, &next);
        }
        define_rule(&mut db, &name, &field("fee"));
        assert_eq!(get(&mut db, &name, "A")["value"], 5, "{number}");
    }
}

#[test]
fn a_failed_answer_saves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = shop(&dir.path().join("db"), false);
    let output = |name: &str| json!({"op":"output","name":name,"arg":{"var":"arg"}});
    define_rule(&mut db, "left", &output("right"));
    define_rule(&mut db, "right", &output("left"));
    define_rule(&mut db, "open", &output("no such rule"));
    let head = db.head_generation();

    assert_eq!(get(&mut db, "bill", "Z"), no_value("Z", "price"));
    assert!(fails(&mut db, "get", json!({"name":"left","arg":"A"})).contains("cycle"));
    assert!(fails(&mut db, "get", json!({"name":"open","arg":"A"})).contains("missing or stale"));
    assert_eq!(get(&mut db, "no such rule", "A")["found"], false);
    assert_eq!(run(&mut db, "get", json!({"name":"bill"}))["found"], false);

    let bad = json!({"op":"add","left":field("price"),"right":{"op":"exec"}});
    fails(&mut db, "define", json!({"name":"bad","formula":bad}));
    fails(
        &mut db,
        "define",
        json!({"name":"bad","arg":"A","formula":field("price")}),
    );
    assert_eq!(db.head_generation(), head);
}

// Each level has a deep formula, so a recursion through the chain overflows the stack.
#[test]
fn a_long_chain_of_deep_rules_has_an_answer() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = shop(&dir.path().join("db"), false);
    define_rule(&mut db, "r0", &field("price"));
    for n in 1..=40 {
        let previous = format!("r{}", n - 1);
        let mut next = json!({"op":"output","name":previous,"arg":{"var":"arg"}});
        for _ in 0..100 {
            next = json!({"op":"add","left":next,"right":{"op":"literal","value":1}});
        }
        define_rule(&mut db, &format!("r{n}"), &next);
    }
    assert_eq!(get(&mut db, "r40", "A")["value"], 4_100);
}

#[test]
fn a_refresh_can_switch_to_a_long_stale_chain() {
    for strict in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut db = LocalEngine::open_lazy_with_mode(dir.path().join("db"), strict).unwrap();
        ingest(&mut db, json!({"A":{"full":false,"x":1}}));
        let read = |name: &str| json!({"op":"field","document":"orders","record":"A","field":name});
        define_rule(&mut db, "c0", &read("x"));
        for n in 1..=70 {
            let previous = json!({"op":"output","name":format!("c{}", n - 1)});
            let next = json!({"op":"add","left":previous,"right":{"op":"literal","value":1}});
            define_rule(&mut db, &format!("c{n}"), &next);
        }
        let choice = json!({"op":"select","condition":read("full"),
            "yes":{"op":"output","name":"c70"},"no":read("x")});
        define_rule(&mut db, "main", &choice);
        let report = run(
            &mut db,
            "patch",
            json!({"document":"orders","record":"A","fields":{"full":true,"x":5},"recompute":true}),
        );
        assert_eq!(report["processed"].as_array().unwrap().len(), 72);
        assert_eq!(run(&mut db, "get", json!({"name":"main"}))["value"], 75);
        assert_eq!(run(&mut db, "get", json!({"name":"c50"}))["value"], 55);
    }
}

#[test]
fn a_refresh_reports_an_output_that_it_makes() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = shop(&dir.path().join("db"), false);
    run(
        &mut db,
        "ingest_document",
        json!({"document":"flags","records":{"on":{"full":false}}}),
    );
    let choice = json!({"op":"select",
        "condition":{"op":"field","document":"flags","record":"on","field":"full"},
        "yes":{"op":"output","name":"subtotal","arg":"Z"},
        "no":{"op":"literal","value":0}});
    define_rule(&mut db, "main", &choice);
    let report = run(
        &mut db,
        "patch",
        json!({"document":"flags","record":"on","fields":{"full":true},"recompute":true}),
    );
    let both = json!([out("subtotal", Some("Z")), out("main", None)]);
    assert_eq!(report["processed"], both);
    assert_eq!(report["without_value"], both);
}

#[test]
fn a_blank_is_data_in_a_literal_and_in_a_default() {
    let blank = json!({"var":"arg"});
    let mut formula = json!({"op":"select",
        "condition":{"op":"literal","value":blank},
        "yes":{"op":"field","document":"d","record":"r","field":"f","default":blank},
        "no":{"op":"literal","value":1}});
    let before = formula.clone();
    assert!(!bind(&mut formula, "A"));
    assert_eq!(formula, before);
}

#[test]
fn a_patch_can_need_a_rule_that_has_no_answer_yet() {
    for strict in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let mut db = shop(&path, strict);
        let output = |name: &str| json!({"op":"output","name":name,"arg":{"var":"arg"}});
        run(
            &mut db,
            "ingest_document",
            json!({"document":"flags","records":{"on":{"full":false}}}),
        );
        let choice = json!({"op":"select",
            "condition":{"op":"field","document":"flags","record":"on","field":"full"},
            "yes":output("bill"),"no":field("fee")});
        define_rule(&mut db, "due", &choice);
        assert_eq!(get(&mut db, "due", "A")["value"], 5);
        drop(db);

        let mut db = LocalEngine::open_lazy_with_mode(&path, strict).unwrap();
        run(
            &mut db,
            "patch",
            json!({"document":"flags","record":"on","fields":{"full":true},"recompute":true}),
        );
        assert!(!db.is_loaded());
        assert_eq!(get(&mut db, "due", "A")["value"], 205);
        assert_eq!(get(&mut db, "bill", "A")["value"], 205);
        drop(db);
        let mut db = LocalEngine::open_lazy_with_mode(&path, strict).unwrap();
        assert_eq!(db.load().unwrap().dirty().unwrap(), []);
        assert_eq!(get(&mut db, "due", "A")["value"], 205);
    }
}

#[test]
fn rules_are_listed_and_stay_out_of_the_context() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = shop(&dir.path().join("db"), false);
    get(&mut db, "bill", "A");
    let list = run(&mut db, "list_outputs", json!({}));
    assert_eq!(
        list["rules"],
        json!([{"name":"bill","formula":bill()},{"name":"subtotal","formula":subtotal()}])
    );
    assert_eq!(list["total"], 2);
    let context = run(&mut db, "build_context_lock", json!({})).to_string();
    assert!(!context.contains("rule") && !context.contains("var"));
    let documents = run(&mut db, "list_documents", json!({}));
    assert_eq!(documents["documents"], json!(["orders"]));
}

#[test]
fn a_lock_of_an_answer_verifies_and_rebuilds() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = shop(&dir.path().join("db"), true);
    get(&mut db, "bill", "A");
    let lock = run(
        &mut db,
        "capture_context",
        json!({"keys":[{"kind":"output","name":"bill","arg":"A"}]}),
    );
    let id = &lock["id"];
    assert_eq!(run(&mut db, "verify_lock", json!({"id":id}))["id"], *id);
    let rebuilt = run(&mut db, "rebuild_lock", json!({"id":id,"scope":"local"}));
    assert!(rebuilt["text"].as_str().unwrap().contains("205"));
}

fn no_value(record: &str, field: &str) -> Value {
    json!({"found":false,"value":null,"missing":
        {"kind":"field","document":"orders","record":record,"field":field}})
}

fn out(name: &str, arg: Option<&str>) -> Value {
    json!({"kind":"output","name":name,"arg":arg})
}

fn total() -> Value {
    json!({"name":"total","formula":{"op":"add",
        "left":{"op":"output","name":"bill","arg":"A"},
        "right":{"op":"output","name":"bill","arg":"B"}}})
}

#[test]
fn a_removed_record_does_not_stop_the_refresh() {
    for strict in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let mut db = shop(&path, strict);
        run(&mut db, "define", total());
        assert_eq!(run(&mut db, "get", json!({"name":"total"}))["value"], 270);
        let before = db.head_generation().unwrap();

        ingest(&mut db, json!({"B":{"price":60,"units":2,"fee":5}}));
        let report = run(&mut db, "recompute_dirty", json!({}));
        let lost = report["without_value"].as_array().unwrap();
        assert_eq!(lost.len(), 3, "{report}");
        assert!(lost.contains(&out("bill", Some("A"))) && lost.contains(&out("total", None)));
        assert_eq!(get(&mut db, "bill", "A"), no_value("A", "price"));
        assert_eq!(
            run(&mut db, "get", json!({"name":"total"})),
            no_value("A", "price")
        );
        assert_eq!(get(&mut db, "bill", "B")["value"], 125);
        define_error(&mut db, total());
        let after = db.head_generation().unwrap();
        let context = run(&mut db, "build_context_lock", json!({})).to_string();
        assert!(context.contains(MISSING));
        drop(db);

        // The output is clean, so a small patch does not load the graph.
        let mut db = LocalEngine::open_lazy_with_mode(&path, strict).unwrap();
        run(
            &mut db,
            "patch",
            json!({"document":"orders","record":"B","fields":{"fee":6},"recompute":true}),
        );
        assert!(!db.is_loaded());
        assert_eq!(get(&mut db, "bill", "B")["value"], 126);

        // A definition is possible, also of a rule with an output that has no value.
        let half = json!({"op":"divide","left":field("price"),"right":{"op":"literal","value":2}});
        define_rule(&mut db, "subtotal", &half);
        assert_eq!(get(&mut db, "bill", "B")["value"], 36.0);
        assert_eq!(get(&mut db, "bill", "A"), no_value("A", "price"));

        ingest(
            &mut db,
            json!({"A":{"price":10,"units":1},"B":{"price":60,"units":2,"fee":6}}),
        );
        run(&mut db, "recompute_dirty", json!({}));
        assert_eq!(get(&mut db, "bill", "A"), no_value("A", "fee"));
        ingest(
            &mut db,
            json!({"A":{"price":10,"units":1,"fee":0},"B":{"price":60,"units":2,"fee":6}}),
        );
        let report = run(&mut db, "recompute_dirty", json!({}));
        assert_eq!(report["without_value"], json!([]));
        assert_eq!(get(&mut db, "bill", "A")["value"], 5.0);
        assert_eq!(run(&mut db, "get", json!({"name":"total"}))["value"], 41.0);

        run(&mut db, "rollback", json!({"target_gen":before}));
        assert_eq!(get(&mut db, "bill", "A")["value"], 205);
        run(&mut db, "rollback", json!({"target_gen":after}));
        assert_eq!(get(&mut db, "bill", "A"), no_value("A", "price"));
    }
}

#[test]
fn a_removed_field_has_the_same_effect_and_null_is_a_value() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = shop(&dir.path().join("db"), false);
    run(
        &mut db,
        "define",
        json!({"name":"fees","formula":{"op":"sum_field","document":"orders","field":"fee"}}),
    );
    define_rule(&mut db, "copy", &field("price"));
    get(&mut db, "copy", "A");
    ingest(&mut db, json!({"A":{"price":null},"B":{"fee":5}}));
    run(&mut db, "recompute_dirty", json!({}));
    assert_eq!(
        run(&mut db, "get", json!({"name":"fees"})),
        no_value("A", "fee")
    );
    assert_eq!(
        get(&mut db, "copy", "A"),
        json!({"found":true,"value":null})
    );
}

#[test]
fn a_definition_does_not_take_a_value_away() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = shop(&dir.path().join("db"), false);
    get(&mut db, "bill", "A");
    let head = db.head_generation();
    define_error(&mut db, json!({"name":"subtotal","formula":field("prize")}));
    let typo = json!({"op":"field","document":"orders","record":"Q","field":"price"});
    define_error(&mut db, json!({"name":"new","formula":typo}));
    define_error(&mut db, json!({"name":"subtotal","arg":"A","formula":typo}));
    assert_eq!(db.head_generation(), head);
    assert_eq!(get(&mut db, "bill", "A")["value"], 205);
}

fn define_error(db: &mut LazyLocalEngine, arguments: Value) {
    assert!(fails(db, "define", arguments).contains("missing field"));
}

#[test]
fn a_marker_goes_through_each_operation() {
    let gap = lack("d", "r", "f");
    let literal = |value: Value| json!({"op":"literal","value":value});
    let text = literal(json!("x"));
    let dir = tempfile::tempdir().unwrap();
    let mut db = shop(&dir.path().join("db"), false);
    for op in ["add", "subtract", "multiply", "divide", "concat"] {
        for (left, right) in [
            (literal(gap.clone()), &text),
            (text.clone(), &literal(gap.clone())),
        ] {
            let expr = json!({"op":op,"left":left,"right":right});
            let expr: Expr = serde_json::from_value(expr).unwrap();
            assert_eq!(expr.eval(&mut db.load().unwrap().batch()).unwrap(), gap);
        }
    }
    let expr = json!({"op":"select","condition":literal(gap.clone()),"yes":text,"no":text});
    let expr: Expr = serde_json::from_value(expr).unwrap();
    assert_eq!(expr.eval(&mut db.load().unwrap().batch()).unwrap(), gap);
    assert!(missing(&json!({(MISSING):1,"other":2})).is_none());
}

// The order of a refresh comes from node ids, so one name does not show the defect.
#[test]
fn a_refresh_can_switch_to_an_output_that_is_still_stale() {
    for strict in [false, true] {
        for n in 0..12 {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("db");
            let mut db = LocalEngine::open_lazy_with_mode(&path, strict).unwrap();
            ingest(&mut db, json!({"A":{"full":false,"x":1,"y":2,"z":1}}));
            let read =
                |name: &str| json!({"op":"field","document":"orders","record":"A","field":name});
            let (deep, late, main) = (format!("deep{n}"), format!("late{n}"), format!("main{n}"));
            // `deep` gets an equal value, so it keeps its id.
            let same = json!({"op":"multiply","left":read("x"),"right":read("z")});
            let next = json!({"op":"add","left":{"op":"output","name":deep},"right":read("y")});
            let choice = json!({"op":"select","condition":read("full"),
                "yes":{"op":"output","name":late},"no":read("y")});
            for (name, formula) in [(&deep, same), (&late, next), (&main, choice)] {
                run(&mut db, "define", json!({"name":name,"formula":formula}));
            }
            let fields = json!({"full":true,"x":-1,"z":-1,"y":7});
            run(
                &mut db,
                "patch",
                json!({"document":"orders","record":"A","fields":fields,"recompute":true}),
            );
            assert_eq!(run(&mut db, "get", json!({"name":main}))["value"], 8);
            assert_eq!(run(&mut db, "get", json!({"name":late}))["value"], 8);
            drop(db);
            let mut db = LocalEngine::open_lazy_with_mode(&path, strict).unwrap();
            assert_eq!(db.load().unwrap().dirty().unwrap(), []);
        }
    }
}

#[test]
fn a_lock_with_a_missing_field_verifies_and_rebuilds() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = shop(&dir.path().join("db"), true);
    run(&mut db, "define", total());
    ingest(&mut db, json!({"B":{"price":60,"units":1,"fee":5}}));
    run(&mut db, "recompute_dirty", json!({}));
    for keys in [Some(json!([out("total", None)])), None] {
        let mut arguments = json!({});
        if let Some(keys) = keys {
            arguments["keys"] = keys;
        }
        let lock = run(&mut db, "capture_context", arguments);
        let id = &lock["id"];
        assert_eq!(run(&mut db, "verify_lock", json!({"id":id}))["id"], *id);
        let rebuilt = run(&mut db, "rebuild_lock", json!({"id":id,"scope":"local"}));
        assert!(rebuilt["text"].as_str().unwrap().contains(MISSING));
    }
}

#[test]
fn a_stale_output_does_not_stop_the_first_read_of_a_different_one() {
    for strict in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut db = shop(&dir.path().join("db"), strict);
        get(&mut db, "bill", "A");
        ingest(&mut db, json!({"B":{"price":60,"units":1,"fee":5}}));
        assert!(fails(&mut db, "get", json!({"name":"bill","arg":"A"})).contains("recompute"));
        assert_eq!(get(&mut db, "bill", "B")["value"], 65);
        let stale = run(&mut db, "list_dirty", json!({}));
        assert_eq!(stale["dirty"].as_array().unwrap().len(), 2);
    }
}

#[test]
fn a_callback_cannot_take_the_name_of_a_rule() {
    use elench_core::derivation::{DerivationSpec, Value as Typed};
    let dir = tempfile::tempdir().unwrap();
    let mut db = shop(&dir.path().join("db"), true);
    let implementation = Typed::Text("code".into());
    db.register_definition(DerivationSpec {
        name: "bill".into(),
        kind: "callback".into(),
        version: "1".into(),
        interface: "json".into(),
        output_schema: "json".into(),
        implementation: implementation.id().unwrap(),
        configuration: Typed::Null,
        environment: Typed::Null,
        runtime: "test".into(),
        dependency_policy: "direct".into(),
        evaluator: "1".into(),
    })
    .unwrap();
    let error = db.sync_definitions().unwrap_err().to_string();
    assert!(error.contains("stored formula"), "{error}");
}
