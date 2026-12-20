//! Measure a fixed selection in a strict `local_scale` setup.
use elench_core::derivation::{DerivationSpec, Value as Typed};
use elench_runtime::local::{Key, LocalBatch, LocalEngine, LocalError};
use serde_json::{Value, json};
use std::{collections::BTreeMap, env, path::Path, time::Instant};

fn definition(name: &str) -> DerivationSpec {
    DerivationSpec {
        name: name.into(),
        kind: "rust".into(),
        version: "1".into(),
        interface: "json".into(),
        output_schema: "integer".into(),
        implementation: Typed::Bytes(include_bytes!("local_scale.rs").to_vec())
            .id()
            .unwrap(),
        configuration: Typed::Null,
        environment: Typed::Null,
        runtime: "local".into(),
        dependency_policy: "direct".into(),
        evaluator: "1".into(),
    }
}

fn calculate(batch: &mut LocalBatch, key: &Key) -> Result<Value, LocalError> {
    let Key::Output {
        name,
        arg: Some(row),
    } = key
    else {
        unreachable!()
    };
    let number = |v: Option<Value>| v.unwrap().as_u64().unwrap();
    Ok(json!(match name.as_str() {
        "subtotal" =>
            number(batch.field("orders", row, "price")?)
                * number(batch.field("orders", row, "units")?),
        "bill" =>
            number(batch.output(&Key::output("subtotal", Some(row)))?)
                + number(batch.field("settings", "main", "fee")?),
        _ => unreachable!(),
    }))
}

fn measure<T>(report: &mut Value, name: &str, f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = f();
    report[name] = json!(start.elapsed().as_secs_f64() * 1000.);
    result
}

fn capture(root: &Path, report: &mut Value) {
    let mut db = measure(report, "open_ms", || {
        LocalEngine::open_lazy_with_mode(root.join("graph.redb"), true).unwrap()
    });
    for name in ["subtotal", "bill"] {
        db.register_definition(definition(name)).unwrap();
    }
    let keys: Vec<_> = (0..10)
        .map(|i| Key::output("bill", Some(&format!("R{i:06}"))))
        .collect();
    let head = db.head_generation();
    let a = measure(report, "create_ms", || {
        db.capture_context(root.join("a"), Some(&keys)).unwrap()
    });
    assert_eq!(head, db.head_generation());
    assert_eq!(a.nodes(), 43);
    report["a"] = json!(a.id());
    db.patch_and_recompute(
        "orders",
        "R000000",
        BTreeMap::from([("price".into(), json!(101))]),
        calculate,
    )
    .unwrap();
    let b = measure(report, "next_ms", || {
        db.capture_context(root.join("b"), Some(&keys)).unwrap()
    });
    assert_ne!(a.id(), b.id());
    assert_eq!(db.get(&keys[0]).unwrap(), Some(json!(207)));
    report["b"] = json!(b.id());
    let old = elench_runtime::local::portable::verify(root.join("a"), Some(a.id())).unwrap();
    let new = elench_runtime::local::portable::verify(root.join("b"), Some(b.id())).unwrap();
    let current = db.head_generation();
    let difference = measure(report, "diff_ms", || old.diff(&new));
    assert_eq!(difference.changes[0].reason, "source");
    assert!(!old.check_current_lazy(&mut db).unwrap().current());
    assert!(
        measure(report, "current_ms", || new
            .check_current_lazy(&mut db)
            .unwrap())
        .current()
    );
    assert_eq!(db.head_generation(), current);
    assert!(!db.is_loaded());
}

fn main() {
    let args: Vec<_> = env::args().collect();
    let root = Path::new(&args[1]);
    let mut report = json!({});
    match args[3].as_str() {
        "capture" => capture(root, &mut report),
        "verify" => {
            let a = measure(&mut report, "verify_ms", || {
                elench_runtime::local::portable::verify(root.join("a"), None).unwrap()
            });
            assert_eq!(a.outputs(), 20);
            report["id"] = json!(a.manifest().id());
        }
        "replay" => {
            let raw = measure(&mut report, "replay_ms", || {
                elench_runtime::local::portable::replay(root.join("a"), None).unwrap()
            });
            let context: Value = serde_json::from_slice(&raw).unwrap();
            assert_eq!(context["active_nodes"][0]["value"], 205);
        }
        "rebuild" => {
            let approved: BTreeMap<_, _> = ["subtotal", "bill"]
                .map(|name| (definition(name).id().unwrap(), name))
                .into();
            let raw = measure(&mut report, "rebuild_ms", || {
                let a = elench_runtime::local::portable::verify(root.join("a"), None).unwrap();
                a.rebuild_with(|spec, mut batch, key| {
                    let Key::Output { name, .. } = key else {
                        unreachable!()
                    };
                    assert_eq!(approved[&spec], name);
                    let value = calculate(&mut batch, key)?;
                    Ok((batch, value))
                })
                .unwrap()
            });
            let context: Value = serde_json::from_slice(&raw).unwrap();
            assert_eq!(context["active_nodes"][0]["value"], 205);
        }
        _ => panic!("unknown phase"),
    }
    println!("{report}");
}
