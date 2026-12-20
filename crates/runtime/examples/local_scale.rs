//! Release worker for `benchmarks/local_scale.py`. Each invocation is a fresh process.

use std::collections::BTreeMap;
use std::env;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

use elench_runtime::local::{Key, LocalBatch, LocalEngine, LocalError, Records};
use serde_json::{Value, json};

fn rss_kib() -> Option<u64> {
    let out = Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()?;
    String::from_utf8(out.stdout).ok()?.trim().parse().ok()
}

fn sample(path: &Path, engine: &LocalEngine, name: &str, elapsed: f64) -> Value {
    sample_at(
        path,
        engine.graph().len(),
        engine.head_generation(),
        name,
        elapsed,
    )
}

fn sample_at(path: &Path, nodes: usize, head: Option<u64>, name: &str, elapsed: f64) -> Value {
    let file = fs::metadata(path).unwrap();
    #[cfg(unix)]
    let allocated = file.blocks() * 512;
    #[cfg(not(unix))]
    let allocated = file.len();
    json!({
        "name":name, "ms":elapsed, "rss_kib":rss_kib(), "file_bytes":file.len(),
        "allocated_bytes":allocated, "nodes":nodes,
        "generation":head
    })
}

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn orders(n: usize, edited: usize) -> Records {
    (0..n)
        .map(|i| {
            let price = 100 + i % 100 + usize::from(i < edited);
            (
                format!("R{i:06}"),
                BTreeMap::from([
                    ("price".into(), json!(price)),
                    ("units".into(), json!(2)),
                    ("tag".into(), json!("standard")),
                ]),
            )
        })
        .collect()
}

fn settings(tag: usize, fee: usize) -> Records {
    BTreeMap::from([(
        "main".into(),
        BTreeMap::from([
            ("fee".into(), json!(fee)),
            ("unused".into(), json!(tag)),
            ("region".into(), json!("west")),
        ]),
    )])
}

fn output(name: &str, i: usize) -> Key {
    Key::output(name, Some(&format!("R{i:06}")))
}

fn number(v: Option<Value>) -> u64 {
    v.and_then(|x| x.as_u64()).unwrap()
}

fn value_for(batch: &mut LocalBatch, key: &Key) -> Result<Value, LocalError> {
    let Key::Output {
        name,
        arg: Some(row),
    } = key
    else {
        unreachable!()
    };
    let value = match name.as_str() {
        "subtotal" => {
            number(batch.field("orders", row, "price")?)
                * number(batch.field("orders", row, "units")?)
        }
        "bill" => {
            number(batch.output(&Key::output("subtotal", Some(row)))?)
                + number(batch.field("settings", "main", "fee")?)
        }
        _ => unreachable!(),
    };
    Ok(json!(value))
}

fn calculate(batch: &mut LocalBatch, key: &Key) {
    batch.begin(key.clone()).unwrap();
    let value = value_for(batch, key).unwrap();
    batch.finish(value).unwrap();
}

fn refresh(engine: &mut LocalEngine, keys: &[Key]) -> (f64, f64, f64) {
    let start = Instant::now();
    let mut batch = engine.batch();
    let clone = ms(start);
    let work = Instant::now();
    for key in keys {
        calculate(&mut batch, key);
    }
    let compute = ms(work);
    let write = Instant::now();
    engine.commit(batch).unwrap();
    (clone, compute, ms(write))
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Full,
    Patch,
    Atomic,
}

impl Mode {
    fn final_head(self) -> u64 {
        (if self == Self::Atomic { 6 } else { 9 }) + extra_generation()
    }
}

enum Edit {
    Snapshot(Records),
    Field(String, BTreeMap<String, Value>),
    Batch(Records),
}

impl Edit {
    fn atomic(self, engine: &mut LocalEngine, doc: &str) -> elench_runtime::local::Recomputed {
        match self {
            Self::Field(id, fields) => engine.patch_and_recompute(doc, &id, fields, value_for),
            Self::Batch(rows) => engine.patch_many_and_recompute(doc, rows, value_for),
            Self::Snapshot(_) => unreachable!(),
        }
        .unwrap()
    }

    fn write(self, engine: &mut LocalEngine, doc: &str) -> elench_runtime::local::Changes {
        match self {
            Self::Snapshot(rows) => engine.ingest_document(doc, rows),
            Self::Field(id, fields) => engine.patch(doc, &id, fields),
            Self::Batch(rows) => engine.patch_many(doc, rows),
        }
        .unwrap()
    }
}

fn setting_edit(write_mode: Mode, tag: usize, fee: usize) -> Edit {
    if write_mode == Mode::Full {
        return Edit::Snapshot(settings(tag, fee));
    }
    let (field, value) = if fee == 5 {
        ("unused", tag)
    } else {
        ("fee", fee)
    };
    Edit::Field(
        "main".into(),
        BTreeMap::from([(field.into(), json!(value))]),
    )
}

fn price_edit(write_mode: Mode, n: usize, edited: usize) -> Edit {
    if write_mode == Mode::Full {
        return Edit::Snapshot(orders(n, edited));
    }
    let price = |i: usize| {
        BTreeMap::from([(
            "price".to_owned(),
            json!(100 + i % 100 + usize::from(i < edited)),
        )])
    };
    if edited <= 1 {
        Edit::Field("R000000".into(), price(0))
    } else {
        // The first order changed in the preceding single edit.
        Edit::Batch(
            (1..edited)
                .map(|i| (format!("R{i:06}"), price(i)))
                .collect(),
        )
    }
}

fn apply(
    engine: &mut LocalEngine,
    path: &Path,
    edit: Edit,
    doc: &str,
    name: &str,
    expected: (usize, usize),
    mode: Mode,
) -> Vec<Value> {
    let (changed, dirty) = expected;
    let head = engine.head_generation().unwrap_or(0);
    let start = Instant::now();
    if mode == Mode::Atomic {
        let report = edit.atomic(engine, doc);
        let elapsed = ms(start);
        assert_eq!(report.changed.len(), changed);
        assert_eq!(report.processed.len(), dirty);
        assert_eq!(report.generation, Some(head + u64::from(changed > 0)));
        assert!(engine.dirty().unwrap().is_empty());
        let mut row = sample(path, engine, name, elapsed);
        row["changed"] = json!(changed);
        row["processed"] = json!(dirty);
        return vec![row];
    }
    let report = edit.write(engine, doc);
    let elapsed = ms(start);
    assert_eq!(report.changed.len(), changed);
    assert_eq!(report.dirty.len(), dirty);
    assert_eq!(report.generation, Some(head + u64::from(changed > 0)));
    let mut row = sample(path, engine, name, elapsed);
    row["changed"] = json!(changed);
    row["dirty"] = json!(dirty);
    let mut samples = vec![row];
    if dirty > 0 {
        for key in &report.dirty {
            assert!(matches!(engine.get(key), Err(LocalError::Dirty)));
        }
        let (clone, compute, commit) = refresh(engine, &report.dirty);
        let mut result = sample(
            path,
            engine,
            &format!("{name}_refresh"),
            clone + compute + commit,
        );
        result["clone_ms"] = json!(clone);
        result["compute_ms"] = json!(compute);
        result["commit_ms"] = json!(commit);
        samples.push(result);
        assert!(engine.dirty().unwrap().is_empty());
    }
    samples
}

fn setup(engine: &mut LocalEngine, path: &Path, n: usize) -> Vec<Value> {
    let docs = BTreeMap::from([
        ("orders".to_owned(), orders(n, 0)),
        ("settings".to_owned(), settings(0, 5)),
    ]);
    let start = Instant::now();
    if strict() {
        engine.sync_definitions().unwrap();
    }
    let report = engine.ingest_documents(docs).unwrap();
    let ingest = sample(path, engine, "load", ms(start));
    assert_eq!(report.changed.len(), 3 * n + 5);
    drop(report);
    let outputs: Vec<_> = (0..n)
        .flat_map(|i| [output("subtotal", i), output("bill", i)])
        .collect();
    let (clone, compute, commit) = refresh(engine, &outputs);
    let mut built = sample(path, engine, "derive", clone + compute + commit);
    built["clone_ms"] = json!(clone);
    built["compute_ms"] = json!(compute);
    built["commit_ms"] = json!(commit);
    assert_eq!(engine.graph().len(), 5 * n + 5 + 2 * usize::from(strict()));
    assert_eq!(
        engine.graph().edges().len(),
        (4 + 2 * usize::from(strict())) * n
    );
    vec![ingest, built]
}

fn check_bills(engine: &LocalEngine, n: usize, edited: usize, fee: usize) {
    for i in 0..n {
        let total = 2 * (100 + i % 100 + usize::from(i < edited)) + fee;
        assert_eq!(engine.get(&output("bill", i)).unwrap(), Some(json!(total)));
    }
}

fn edits(
    engine: &mut LocalEngine,
    path: &Path,
    n: usize,
    bulk: usize,
    write_mode: Mode,
) -> Vec<Value> {
    let mut samples = vec![];
    check_bills(engine, n, 0, 5);
    samples.extend(apply(
        engine,
        path,
        price_edit(write_mode, n, 0),
        "orders",
        "noop",
        (0, 0),
        write_mode,
    ));
    samples.extend(apply(
        engine,
        path,
        setting_edit(write_mode, 1, 5),
        "settings",
        "small",
        (1, 0),
        write_mode,
    ));
    samples.extend(apply(
        engine,
        path,
        price_edit(write_mode, n, 1),
        "orders",
        "one",
        (1, 2),
        write_mode,
    ));
    check_bills(engine, n, 1, 5);
    samples.extend(apply(
        engine,
        path,
        price_edit(write_mode, n, bulk + 1),
        "orders",
        "bulk",
        (bulk, 2 * bulk),
        write_mode,
    ));
    check_bills(engine, n, bulk + 1, 5);
    samples.extend(apply(
        engine,
        path,
        setting_edit(write_mode, 1, 7),
        "settings",
        "shared",
        (1, n),
        write_mode,
    ));
    check_bills(engine, n, bulk + 1, 7);
    assert_eq!(engine.head_generation(), Some(write_mode.final_head()));

    samples
}

fn strict() -> bool {
    env::var_os("ELENCH_SCALE_STRICT").is_some()
}

fn extra_generation() -> u64 {
    u64::from(strict())
}

fn open(path: &Path) -> elench_runtime::local::LazyLocalEngine {
    use elench_core::derivation::{DerivationSpec, Value as Typed};
    let mut handle = LocalEngine::open_lazy_with_mode(path, strict()).unwrap();
    if strict() {
        let artifact = Typed::Bytes(include_bytes!("local_scale.rs").to_vec())
            .id()
            .unwrap();
        for name in ["subtotal", "bill"] {
            handle
                .register_definition(DerivationSpec {
                    name: name.into(),
                    kind: "rust".into(),
                    version: "1".into(),
                    interface: "json".into(),
                    output_schema: "integer".into(),
                    implementation: artifact,
                    configuration: Typed::Null,
                    environment: Typed::Null,
                    runtime: "local".into(),
                    dependency_policy: "direct".into(),
                    evaluator: "1".into(),
                })
                .unwrap();
        }
        if handle.head_generation().is_some() {
            handle.sync_definitions().unwrap();
        }
    }
    handle
}

fn cold(path: &Path, nodes: usize, mode: &str) {
    let start = Instant::now();
    let mut handle = open(path);
    assert!(!handle.is_loaded());
    let row = if mode == "manifest" {
        let inputs = handle.manifest(&output("bill", 0)).unwrap();
        let elapsed = ms(start);
        assert!(!handle.is_loaded());
        assert_eq!(inputs.len(), 2);
        assert!(inputs.contains(&output("subtotal", 0)));
        sample_at(
            path,
            nodes,
            handle.head_generation(),
            "cold_manifest",
            elapsed,
        )
    } else {
        let fields = BTreeMap::from([("price".into(), json!(101))]);
        let report = handle
            .patch_and_recompute("orders", "R000000", fields, value_for)
            .unwrap();
        let elapsed = ms(start);
        assert!(!handle.is_loaded());
        assert_eq!(report.changed.len(), 1);
        assert_eq!(report.processed.len(), 2);
        assert_eq!(report.generation, Some(3 + extra_generation()));
        assert_eq!(number(handle.get(&output("bill", 0)).unwrap()), 207);
        sample_at(path, nodes + 3, report.generation, "cold_one", elapsed)
    };
    println!("{}", json!([row]));
}

fn main() {
    let args: Vec<_> = env::args().collect();
    let path = Path::new(&args[1]);
    let nodes: usize = args[2].parse().unwrap();
    assert!(nodes >= 1000 && nodes.is_multiple_of(5));
    let n = nodes / 5 - 1;
    let nodes = nodes + 2 * usize::from(strict());
    let bulk = (nodes / 5) / 100;
    let mode = args[3].as_str();
    let write_mode = match args.get(4).map(String::as_str) {
        None => Mode::Full,
        Some("--patch") => Mode::Patch,
        Some("--atomic") => Mode::Atomic,
        _ => panic!("unknown edit mode"),
    };
    assert_eq!(path.exists(), mode != "setup");
    if matches!(mode, "cold" | "manifest") {
        return cold(path, nodes, mode);
    }
    let mut samples = vec![];
    let start = Instant::now();
    let mut handle = open(path);
    let open_ms = ms(start);
    if mode != "setup" {
        let (name, count, expected) = match mode {
            "verify" => ("reopen", nodes + 5 + 3 * bulk + n, 209),
            "diagnose" => ("reopen", nodes + 20, 205),
            _ => ("open", nodes, 205),
        };
        let head = handle.head_generation();
        samples.push(sample_at(path, count, head, name, open_ms));
        assert!(!handle.is_loaded());
        let first = Instant::now();
        let value = handle.get(&output("bill", 0)).unwrap();
        let first_ms = ms(first);
        assert_eq!(value, Some(json!(expected)));
        assert!(!handle.is_loaded());
        samples.push(sample_at(
            path,
            count,
            head,
            &format!("{name}_first"),
            first_ms,
        ));
        let load = Instant::now();
        let actual = handle.load().unwrap().graph().len();
        let full_ms = ms(load);
        assert_eq!(count, actual);
        samples.push(sample_at(
            path,
            count,
            head,
            &format!("{name}_graph"),
            full_ms,
        ));
    }
    let engine = handle.load().unwrap();
    match mode {
        "setup" => samples = setup(engine, path, n),
        "edits" => {
            assert_eq!(engine.graph().len(), nodes);
            samples.extend(edits(engine, path, n, bulk, write_mode));
        }
        "verify" => {
            assert_eq!(engine.head_generation(), Some(write_mode.final_head()));
            assert_eq!(engine.graph().len(), nodes + 5 + 3 * bulk + n);
            check_bills(engine, n, bulk + 1, 7);
        }
        "history" => {
            assert_eq!(engine.head_generation(), Some(2 + extra_generation()));
            for i in 1..=20 {
                samples.extend(apply(
                    engine,
                    path,
                    setting_edit(write_mode, i, 5),
                    "settings",
                    &format!("write_{i}"),
                    (1, 0),
                    write_mode,
                ));
            }
            check_bills(engine, n, 0, 5);
        }
        "diagnose" => {
            assert_eq!(engine.head_generation(), Some(22 + extra_generation()));
            assert_eq!(engine.graph().len(), nodes + 20);
            check_bills(engine, n, 0, 5);
            // Compare the cost of finding the dirty set with the full shared update.
            let input = setting_edit(write_mode, 20, 7);
            let start = Instant::now();
            let update = input.write(engine, "settings");
            samples.push(sample(path, engine, "shared", ms(start)));
            let start = Instant::now();
            let dirty = engine.graph().recompute_order();
            samples.push(sample(path, engine, "order", ms(start)));
            assert_eq!(dirty.len(), n);
            assert_eq!(update.dirty.len(), n);
        }
        _ => panic!("unknown phase"),
    }
    println!("{}", json!(samples));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_stage_checks_real_changes_and_reopens_the_last_generation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.redb");
        let mut engine = LocalEngine::open(&path).unwrap();
        setup(&mut engine, &path, 199);
        assert_eq!(engine.graph().len(), 1000);
        let rows = edits(&mut engine, &path, 199, 2, Mode::Full);
        assert_eq!(rows[0]["generation"], 2);
        assert_eq!(rows.last().unwrap()["generation"], 9);
        drop(engine);
        let engine = LocalEngine::open(path).unwrap();
        assert_eq!(engine.graph().len(), 1210);
        check_bills(&engine, 199, 3, 7);
    }

    #[test]
    fn patches_and_full_snapshots_give_the_same_generations() {
        let dir = tempfile::tempdir().unwrap();
        let run = |file: &str, write_mode| {
            let path = dir.path().join(file);
            let mut engine = LocalEngine::open(&path).unwrap();
            setup(&mut engine, &path, 199);
            edits(&mut engine, &path, 199, 2, write_mode);
            drop(engine);
            let store = elench_store::Store::open(path).unwrap();
            store
                .generation_ids()
                .unwrap()
                .into_iter()
                .map(|id| {
                    let generation = store.generation(id).unwrap();
                    (id, generation.parent, generation.graph.snapshot())
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(run("full", Mode::Full), run("partial", Mode::Patch));
    }

    #[test]
    fn atomic_edits_keep_the_same_values_and_dependencies_after_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let run = |file: &str, mode| {
            let path = dir.path().join(file);
            let mut engine = LocalEngine::open(&path).unwrap();
            setup(&mut engine, &path, 199);
            edits(&mut engine, &path, 199, 2, mode);
            drop(engine);
            let engine = LocalEngine::open(path).unwrap();
            assert_eq!(engine.head_generation(), Some(mode.final_head()));
            assert!(engine.dirty().unwrap().is_empty());
            assert_eq!(engine.graph().len(), 1210);
            check_bills(&engine, 199, 3, 7);
            engine
                .build_context_lock()
                .unwrap()
                .active_nodes
                .into_iter()
                .map(|mut node| {
                    node.manifest.sort();
                    (node.key, (node.value, node.manifest))
                })
                .collect::<BTreeMap<_, _>>()
        };
        assert_eq!(run("patch", Mode::Patch), run("atomic", Mode::Atomic));
    }
}
