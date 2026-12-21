//! Time local all-current selection and the canonical JSON boundary.
use elench_core::derivation::{DerivationSpec, Value as Typed};
use elench_runtime::LocalEngine;
use serde_json::json;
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

fn main() {
    let args: Vec<_> = env::args().collect();
    let start = Instant::now();
    let mut engine = LocalEngine::open_strict(&args[1]).unwrap();
    for name in ["subtotal", "bill"] {
        engine.register_definition(definition(name)).unwrap();
    }
    let open_ms = start.elapsed().as_secs_f64() * 1000.;
    let start = Instant::now();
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
