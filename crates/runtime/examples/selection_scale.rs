//! Time local all-current selection and the canonical JSON boundary.
use elench_core::derivation::{DerivationSpec, Value as Typed};
use elench_runtime::{
    LocalEngine,
    local::{Key, LocalBatch, LocalError},
    selection::{self, Scope},
};
use serde_json::Value;
use serde_json::json;
use std::path::Path;
use std::{env, time::Instant};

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

fn offline(path: &Path, mode: &str) {
    let start = Instant::now();
    let bundle = selection::open(path, None).unwrap();
    let verify_ms = start.elapsed().as_secs_f64() * 1000.;
    let start = Instant::now();
    let raw = match mode {
        "decision" => bundle.rebuild(Scope::Decision).unwrap(),
        "full" => {
            let approved: std::collections::BTreeMap<_, _> = ["bill", "subtotal"]
                .map(|name| (definition(name).id().unwrap(), name))
                .into();
            bundle
                .rebuild_with(Scope::Full, |spec, mut batch, key| {
                    let Key::Output { name, .. } = key else {
                        unreachable!()
                    };
                    assert_eq!(approved[&spec], name);
                    let value = calculate(&mut batch, key)?;
                    Ok((batch, value))
                })
                .unwrap()
        }
        _ => unreachable!(),
    };
    let rebuild_ms = start.elapsed().as_secs_f64() * 1000.;
    assert_eq!(raw, bundle.replay());
    println!(
        "{}",
        json!({"digest":blake3::hash(&raw).to_string(),"id":bundle.id(),"verify_ms":verify_ms,"rebuild_ms":rebuild_ms})
    );
}

// Repeat the decision from the snapshot without a database handle.
// This path does not run local derivations.
fn repeat_selection(engine: LocalEngine, reverse: bool) {
    let selection = engine.trace_context().unwrap();
    drop(engine);
    let mut scopes = [Scope::Decision, Scope::Full];
    if reverse {
        scopes.reverse();
    }
    let mut report = json!({
        "digest": blake3::hash(&selection.render.bytes).to_string(),
        "selected": selection.render.spans.len()
    });
    for scope in scopes {
        let start = Instant::now();
        let render = selection.reselect(scope).unwrap();
        let ms = start.elapsed().as_secs_f64() * 1000.;
        assert_eq!(render, selection.render);
        report[match scope {
            Scope::Decision => "decision_ms",
            Scope::Full => "full_ms",
        }] = json!(ms);
    }
    println!("{report}");
}

fn archive(mut engine: LocalEngine, path: &Path) {
    use elench_runtime::selection::SelectionArchive;
    let store = path.with_extension("archive");
    let mut archive = SelectionArchive::open(&store).unwrap();
    let start = Instant::now();
    let (a, initial) = archive.save(&engine).unwrap();
    let save_ms = start.elapsed().as_secs_f64() * 1000.;
    engine
        .patch_and_recompute(
            "orders",
            "R000000",
            std::collections::BTreeMap::from([("price".into(), json!(101))]),
            calculate,
        )
        .unwrap();
    let start = Instant::now();
    let (b, added) = archive.save(&engine).unwrap();
    let update_ms = start.elapsed().as_secs_f64() * 1000.;
    assert_ne!(a, b);
    let start = Instant::now();
    let (again, repeat) = archive.save(&engine).unwrap();
    let repeat_ms = start.elapsed().as_secs_f64() * 1000.;
    assert_eq!(again, b);
    assert_eq!(repeat.objects, 0);
    drop(archive);
    let digest = blake3::hash(&serde_json::to_vec(&engine.build_context_lock().unwrap()).unwrap());
    drop(engine);
    let start = Instant::now();
    SelectionArchive::open(store)
        .unwrap()
        .export(&b, path.with_extension("bundle"))
        .unwrap();
    let export_ms = start.elapsed().as_secs_f64() * 1000.;
    println!(
        "{}",
        json!({"a":a,"id":b,"initial":initial,"added":added,"repeat":repeat,"digest":digest.to_string(),"save_ms":save_ms,"update_ms":update_ms,"repeat_ms":repeat_ms,"export_ms":export_ms})
    );
}

fn main() {
    let args: Vec<_> = env::args().collect();
    if matches!(args[3].as_str(), "decision" | "full") {
        offline(Path::new(&args[1]), &args[3]);
        return;
    }
    let start = Instant::now();
    let mut engine = LocalEngine::open_strict(&args[1]).unwrap();
    for name in ["subtotal", "bill"] {
        engine.register_definition(definition(name)).unwrap();
    }
    let open_ms = start.elapsed().as_secs_f64() * 1000.;
    let start = Instant::now();
    if matches!(args[3].as_str(), "repeat" | "reverse") {
        repeat_selection(engine, args[3] == "reverse");
        return;
    }
    if args[3] == "archive" {
        archive(engine, Path::new(&args[1]));
        return;
    }
    if args[3] == "limit" {
        let path = Path::new(&args[1]).with_extension("limit");
        assert!(!path.exists());
        let error = engine.capture_selection(&path).unwrap_err();
        assert!(
            matches!(
                error,
                LocalError::Invalid(
                    "portable lock limit exceeded" | "selection exceeds portable limits"
                )
            ),
            "{error}"
        );
        assert!(!path.exists());
        println!("{}", json!({"refused":error.to_string()}));
        return;
    }
    if args[3] == "thin" {
        let id = engine
            .capture_decision(Path::new(&args[1]).with_extension("bundle"))
            .unwrap();
        println!(
            "{}",
            json!({"id":id,"save_ms":start.elapsed().as_secs_f64()*1000.})
        );
        return;
    }
    if args[3] == "export" {
        let id = engine
            .capture_selection(Path::new(&args[1]).with_extension("bundle"))
            .unwrap();
        println!(
            "{}",
            json!({"id":id,"save_ms":start.elapsed().as_secs_f64()*1000.})
        );
        return;
    }
    if args[3] == "render" {
        let selection = engine.trace_context().unwrap();
        let elapsed = start.elapsed().as_secs_f64() * 1000.;
        let render = selection.render;
        let count = render.spans.len();
        assert_eq!(count, args[2].parse::<usize>().unwrap());
        assert_eq!(selection.decision.lock.active_nodes.len(), count + 2);
        println!(
            "{}",
            json!({"selected":count,"bytes":render.bytes.len(),"digest":blake3::hash(&render.bytes).to_string(),"open_ms":open_ms,"select_ms":elapsed})
        );
        return;
    }
    let (context, trace) = match args[3].as_str() {
        "off" => (engine.build_context_lock().unwrap(), None),
        "solver" => {
            let (ctx, t) = engine.build_context_traced().unwrap();
            (ctx, Some(t))
        }
        _ => panic!("unknown mode"),
    };
    let count = context.active_nodes.len();
    let bytes = serde_json::to_vec(&context).unwrap();
    let elapsed = start.elapsed().as_secs_f64() * 1000.;
    if let Some(t) = trace {
        assert_eq!(t.lock.active_nodes.len(), count + 2);
    }
    assert_eq!(count, args[2].parse::<usize>().unwrap());
    println!(
        "{}",
        json!({"selected":count,"bytes":bytes.len(),"digest":blake3::hash(&bytes).to_string(),"open_ms":open_ms,"select_ms":elapsed})
    );
}
