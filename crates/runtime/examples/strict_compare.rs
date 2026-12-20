//! Compare strict identities from trusted `local_scale` binaries on disposable files.

use elench_core::derivation::{RecordId, RevisionId, Value};
use elench_runtime::local::Key;
use elench_store::Store;
use std::{env, path::Path, process::Command};

const NODES: usize = 10_000;

#[derive(Default, PartialEq)]
struct Trace {
    revisions: Vec<RevisionId>,
    outputs: Vec<RecordId>,
}

fn verify(setup: &Path, writer: &Path) -> Trace {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("test.redb");
    for phase in ["setup", "edits", "verify"] {
        let worker = if phase == "setup" { setup } else { writer };
        let status = Command::new(worker)
            .arg(&path)
            .arg(NODES.to_string())
            .args([phase, "--atomic"])
            .env("ELENCH_SCALE_STRICT", "1")
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "{} {phase}", worker.display());
    }
    let history = Store::inspect_strict(&path).unwrap();
    let store = Store::open_strict(&path).unwrap();
    let mut trace = Trace::default();
    for (generation, revision, imported) in history {
        assert!(!imported);
        assert_eq!(store.revision(generation).unwrap().id, revision);
        assert_eq!(store.revision_header(generation).unwrap().id, revision);
        store.object("revision", revision.as_bytes()).unwrap();
        trace.revisions.push(revision);
        let reader = store.record_reader(generation).unwrap();
        for i in 0..(NODES / 5 - 1) {
            for name in ["subtotal", "bill"] {
                let key = Key::output(name, Some(&format!("R{i:06}")));
                let record = reader.get(&serde_json::to_string(&key).unwrap()).unwrap();
                if generation < 3 {
                    assert!(record.is_none());
                    continue;
                }
                let id = record.unwrap();
                let Value::Array(fields) = store.object("record", id.as_bytes()).unwrap() else {
                    panic!("expected a record")
                };
                let Value::Bytes(key) = &fields[0] else {
                    panic!("expected the build key")
                };
                store
                    .object("build", key.as_slice().try_into().unwrap())
                    .unwrap();
                trace.outputs.push(id);
            }
        }
    }
    assert_eq!(trace.revisions.len(), 7);
    assert_eq!(trace.outputs.len(), 5 * 2 * (NODES / 5 - 1));
    trace
}

fn main() {
    let workers: Vec<_> = env::args_os().skip(1).collect();
    assert!(
        workers.len() >= 2,
        "supply the baseline binary and one or more variants"
    );
    let mut baseline = None;
    let latest = Path::new(workers.last().unwrap());
    for worker in &workers {
        let path = Path::new(worker);
        let trace = verify(path, path);
        if path != latest {
            assert!(
                trace == verify(path, latest),
                "identities changed after upgrading {}",
                path.display()
            );
        }
        if let Some(expected) = &baseline {
            assert!(
                expected == &trace,
                "identities changed in {}",
                path.display()
            );
        }
        println!(
            "{}: {} revisions, {} record and build pairs, head {}",
            path.display(),
            trace.revisions.len(),
            trace.outputs.len(),
            trace.revisions.last().unwrap()
        );
        baseline.get_or_insert(trace);
    }
}
