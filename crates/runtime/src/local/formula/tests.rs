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

#[test]
fn a_failed_answer_saves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = shop(&dir.path().join("db"), false);
    let output = |name: &str| json!({"op":"output","name":name,"arg":{"var":"arg"}});
    define_rule(&mut db, "left", &output("right"));
    define_rule(&mut db, "right", &output("left"));
    define_rule(&mut db, "open", &output("no such rule"));
    let head = db.head_generation();

    assert!(fails(&mut db, "get", json!({"name":"bill","arg":"Z"})).contains("missing field"));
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

#[test]
fn a_long_chain_of_rules_is_an_error_and_not_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = shop(&dir.path().join("db"), false);
    define_rule(&mut db, "r0", &field("price"));
    for n in 1..=DEPTH {
        let previous = format!("r{}", n - 1);
        let next = json!({"op":"output","name":previous,"arg":{"var":"arg"}});
        define_rule(&mut db, &format!("r{n}"), &next);
    }
    let last = format!("r{DEPTH}");
    assert!(fails(&mut db, "get", json!({"name":last,"arg":"A"})).contains("chain"));
    // An answer that is saved makes the chain shorter.
    assert_eq!(get(&mut db, "r1", "A")["value"], 100);
    assert_eq!(get(&mut db, &last, "A")["value"], 100);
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
