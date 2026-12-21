use super::*;
use serde_json::json;
use std::fs;
use tempfile::tempdir;

fn order(path: &Path) -> LocalEngine {
    let mut db = LocalEngine::open_strict(path.join("db")).unwrap();
    db.ingest_document(
        "orders",
        serde_json::from_value(json!({"A":{"price":100,"secret":"unrelated"}})).unwrap(),
    )
    .unwrap();
    define(&mut db, 2);
    db
}
fn define(db: &mut LocalEngine, n: i64) {
    formula::define(db,&Key::output("total",None),json!({"op":"multiply","left":{"op":"field","document":"orders","record":"A","field":"price"},"right":{"op":"literal","value":n}})).unwrap();
}

#[test]
fn export_is_deterministic_and_scoped() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let db = order(root);
    let before = db.head_generation();
    let keys = [Key::output("total", None)];
    let a = db.capture_context(root.join("a"), Some(&keys)).unwrap();
    let b = db.capture_context(root.join("b"), Some(&keys)).unwrap();
    assert_eq!(a.id(), b.id());
    assert_eq!(a.nodes(), 3);
    assert_eq!(a.objects(), 7);
    assert!(db.capture_context(root.join("a"), None).is_err());
    assert_eq!(
        fs::read(root.join("a/context.lock")).unwrap(),
        fs::read(root.join("b/context.lock")).unwrap()
    );
    let bytes = fs::read(root.join("a/objects.pack")).unwrap();
    assert_eq!(bytes, fs::read(root.join("b/objects.pack")).unwrap());
    assert!(!String::from_utf8_lossy(&bytes).contains("unrelated"));
    let all = db.capture_context(root.join("full"), None).unwrap();
    assert_eq!(
        replay(root.join("full"), Some(all.id())).unwrap(),
        serde_json::to_vec(&db.build_context_lock().unwrap()).unwrap()
    );
    assert_eq!(db.head_generation(), before);
}

#[test]
fn refuse_legacy_private_and_dirty() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let old = LocalEngine::open(root.join("old")).unwrap();
    assert!(old.capture_context(root.join("bad"), None).is_err());
    let mut db = order(root);
    let key = Key::output("total", None);
    assert!(
        db.capture_context(
            root.join("bad"),
            Some(&[formula::definition(&key).unwrap()])
        )
        .is_err()
    );
    db.patch(
        "orders",
        "A",
        BTreeMap::from([("price".into(), json!(120))]),
    )
    .unwrap();
    assert!(matches!(
        db.capture_context(root.join("bad"), Some(&[key])),
        Err(LocalError::Dirty)
    ));
    assert!(!root.join("bad").exists());
}

#[test]
fn replay_after_removing_store_and_reject_damage() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let path = root.join("a");
    let db = order(root);
    let expected = serde_json::to_vec(&db.build_context_lock().unwrap()).unwrap();
    let a = db.capture_context(&path, None).unwrap();
    drop(db);
    fs::remove_file(root.join("db")).unwrap();
    assert_eq!(replay(&path, Some(a.id())).unwrap(), expected);
    assert!(verify(&path, Some("different")).is_err());
    let p = path.join("objects.pack");
    let mut bytes = fs::read(&p).unwrap();
    let mut offset = 4;
    for info in a.body.objects.values() {
        bytes[offset] ^= 1;
        fs::write(&p, &bytes).unwrap();
        assert!(verify(&path, None).is_err());
        bytes[offset] ^= 1;
        offset += info.bytes;
    }
    assert_eq!(offset, bytes.len());
    bytes.push(0);
    fs::write(&p, &bytes).unwrap();
    assert!(verify(&path, None).is_err());
    fs::write(&p, &bytes[..offset - 1]).unwrap();
    assert!(verify(&path, None).is_err());
    fs::remove_file(p).unwrap();
    assert!(replay(&path, None).is_err());
}

#[test]
fn reject_rehashed_disconnected_or_cyclic_evidence() {
    let dir = tempdir().unwrap();
    let db = order(dir.path());
    let path = dir.path().join("a");
    let mut a = db
        .capture_context(&path, Some(&[Key::output("total", None)]))
        .unwrap();
    let id = a.body.selected[0].clone();
    for inputs in [vec![id.clone()], vec![], vec!["../test".into()]] {
        a.body.evidence.get_mut(&id).unwrap().inputs = inputs;
        a.id = a.body.identity().unwrap();
        fs::write(path.join("context.lock"), serde_json::to_vec(&a).unwrap()).unwrap();
        assert!(verify(&path, Some(a.id())).is_err());
    }
}

#[cfg(unix)]
#[test]
fn refuse_link_to_valid_data_outside_bundle() {
    let dir = tempdir().unwrap();
    let db = order(dir.path());
    let path = dir.path().join("a");
    db.capture_context(&path, None).unwrap();
    let render = path.join("objects.pack");
    let outside = dir.path().join("elsewhere");
    fs::rename(&render, &outside).unwrap();
    std::os::unix::fs::symlink(outside, render).unwrap();
    assert!(verify(&path, None).is_err());
}

#[test]
fn historical_200_and_current_300() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let mut db = order(root);
    let keys = [Key::output("total", None)];
    let a = db.capture_context(root.join("a"), Some(&keys)).unwrap();
    define(&mut db, 3);
    let b = db.capture_context(root.join("b"), Some(&keys)).unwrap();
    let head = db.head_generation();
    let old = verify(root.join("a"), Some(a.id())).unwrap();
    let new = verify(root.join("b"), Some(b.id())).unwrap();
    assert!(!old.check_current(&db).unwrap().current());
    assert!(new.check_current(&db).unwrap().current());
    let delta = old.diff(&new);
    assert_eq!(delta.changes[0].reason, "definition");
    assert!(delta.changes.iter().all(|c| c.key == keys[0]));
    assert_eq!(db.head_generation(), head);
    assert_eq!(db.get(&keys[0]).unwrap(), Some(json!(300)));
    drop(db);
    fs::remove_file(root.join("db")).unwrap();
    for (lock, value) in [(old, 200), (new, 300)] {
        let raw = lock.rebuild().unwrap();
        assert_eq!(raw, lock.rendered());
        let ctx: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(ctx["active_nodes"][0]["value"], value);
    }
}

#[test]
fn rebuild_missing_and_collection_with_nested_output() {
    let dir = tempdir().unwrap();
    let mut db = order(dir.path());
    let key = Key::output("bill", None);
    formula::define(
        &mut db,
        &key,
        json!({"op":"add","left":{"op":"output","name":"total"},
      "right":{"op":"add","left":{"op":"count","document":"orders"},
      "right":{"op":"field","document":"orders","record":"A","field":"fee","default":5}}}),
    )
    .unwrap();
    let path = dir.path().join("full");
    let lock = db.capture_context(&path, None).unwrap();
    let verified = verify(&path, Some(lock.id())).unwrap();
    assert_eq!(verified.outputs(), 2);
    check_scopes(&db, dir.path());
    assert_eq!(verified.rebuild().unwrap(), verified.rendered());
}

#[test]
fn equal_output_records_the_new_definition_and_reused_consumer() {
    let dir = tempdir().unwrap();
    let mut db = order(dir.path());
    let key = Key::output("bill", None);
    formula::define(&mut db, &key, json!({"op":"output","name":"total"})).unwrap();
    let export = |db: &LocalEngine, name: &str| {
        let path = dir.path().join(name);
        db.capture_context(&path, Some(std::slice::from_ref(&key)))
            .unwrap();
        verify(&path, None).unwrap()
    };
    let a = export(&db, "a");
    let field = json!({"op":"field","document":"orders","record":"A","field":"price"});
    formula::define(
        &mut db,
        &Key::output("total", None),
        json!({"op":"add","left":field,"right":field}),
    )
    .unwrap();
    let b = export(&db, "b");
    check_scopes(&db, dir.path());
    assert_eq!(b.rebuild().unwrap(), b.rendered());
    let diff = a.diff(&b);
    assert!(!diff.current());
    assert_eq!(diff.changes[0].reason, "definition");
    assert!(diff.changes.iter().all(|c| c.reason != "output"));
    assert!(
        diff.changes
            .iter()
            .any(|c| c.key == key && c.reason == "evidence")
    );
}

#[test]
fn indexed_selection_matches_eager_and_falls_back_for_dirty_outputs() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let db = order(root);
    let keys = [Key::output("total", None)];
    let a = db.capture_context(root.join("a"), Some(&keys)).unwrap();
    drop(db);
    let mut db = LocalEngine::open_lazy_with_mode(root.join("db"), true).unwrap();
    let b = db.capture_context(root.join("b"), Some(&keys)).unwrap();
    assert_eq!(a.id(), b.id());
    let lock = verify(root.join("b"), Some(a.id())).unwrap();
    assert!(lock.check_current_lazy(&mut db).unwrap().current());
    assert!(!db.is_loaded());
    db.patch(
        "orders",
        "A",
        BTreeMap::from([("price".into(), json!(120))]),
    )
    .unwrap();
    assert!(matches!(
        db.capture_context(root.join("bad"), Some(&keys)),
        Err(LocalError::Dirty)
    ));
    assert!(!root.join("bad").exists());
}

#[test]
fn incremental_save_checks_records_when_values_stay_equal() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let mut db = LocalEngine::open_lazy_with_mode(root.join("graph"), true).unwrap();
    db.run_command(
        "ingest_document",
        json!({"document":"d","records":[{"id":"r","x":1,"y":1}]}),
    )
    .unwrap();
    let keys = [Key::output("pick", None)];
    let mut archive = SharedLocks::open(root.join("archive")).unwrap();
    let mut ids = Vec::new();
    for field in ["x", "y"] {
        db.run_command("define",json!({"name":"pick","formula":{"op":"field","document":"d","record":"r","field":field}})).unwrap();
        let (lock, added) = archive.save(&mut db, Some(&keys)).unwrap();
        assert_eq!(
            db.capture_context(root.join(field), Some(&keys))
                .unwrap()
                .id(),
            lock.id()
        );
        assert!(added.objects > 0);
        assert_eq!(archive.save(&mut db, Some(&keys)).unwrap().1.objects, 0);
        ids.push(lock.id().to_string());
    }
    let a = archive.read(&ids[0]).unwrap();
    let b = archive.read(&ids[1]).unwrap();
    assert_eq!(a.manifest().body.selected, b.manifest().body.selected);
    assert!(
        a.diff(&b)
            .changes
            .iter()
            .any(|c| c.reason == "direct_reads")
    );
    assert_eq!(b.rebuild().unwrap(), b.rendered());
    db.run_command("rollback", json!({"target_gen":2})).unwrap();
    let (again, added) = archive.save(&mut db, Some(&keys)).unwrap();
    assert_eq!(again.id(), ids[0]);
    assert_eq!(added.objects, 0);
}

#[test]
fn traced_json_has_exact_public_spans_and_uniform_weights() {
    let dir = tempdir().unwrap();
    let db = order(dir.path());
    let selected = db.trace_context().unwrap();
    let original = db.build_context_lock().unwrap();
    assert_eq!(
        serde_json::to_vec(&original).unwrap(),
        selected.render.bytes
    );
    assert!(
        selected
            .decision
            .candidates
            .iter()
            .all(|c| c.units == 10000)
    );
    assert_eq!(original.active_nodes.len(), selected.render.spans.len());
    for (node, span) in original.active_nodes.iter().zip(selected.render.spans) {
        assert_eq!(node.id, span.id.to_string());
        assert_eq!(
            serde_json::to_vec(node).unwrap(),
            selected.render.bytes[span.start..span.end]
        );
    }
}

#[test]
fn compact_proof_tracks_formula_replacement_and_keeps_old_lock() {
    use crate::selection::{Scope, open};
    let dir = tempdir().unwrap();
    let root = dir.path();
    let mut db = order(root);
    for n in [2, 3] {
        if n == 3 {
            define(&mut db, 3);
        }
        let path = root.join(n.to_string());
        let id = db.capture_selection(&path).unwrap();
        let other = db
            .capture_selection(root.join(format!("copy-{n}")))
            .unwrap();
        assert_eq!(id, other);
        assert!(open(&path, Some("wrong")).is_err());
        let bundle = open(path, Some(&id)).unwrap();
        assert_eq!(
            bundle.replay(),
            serde_json::to_vec(&db.build_context_lock().unwrap()).unwrap()
        );
    }
    drop(db);
    fs::remove_file(root.join("db")).unwrap();
    for n in [2, 3] {
        let bundle = open(root.join(n.to_string()), None).unwrap();
        for scope in [Scope::Decision, Scope::Full] {
            assert_eq!(bundle.rebuild(scope).unwrap(), bundle.replay());
        }
    }
}

#[test]
fn streamed_selection_rejects_incomplete_or_extra_pages() {
    let dir = tempdir().unwrap();
    let db = order(dir.path());
    let path = dir.path().join("trace");
    let id = db.capture_selection(&path).unwrap();
    let pack = path.join("objects.pack");
    let mut bytes = fs::read(&pack).unwrap();
    for delta in [-1, 1] {
        let mut altered = bytes.clone();
        if delta < 0 {
            altered.pop();
        } else {
            altered.push(1);
        }
        fs::write(&pack, altered).unwrap();
        assert!(crate::selection::open(&path, Some(&id)).is_err());
    }
    bytes[5] ^= 1;
    fs::write(&pack, bytes).unwrap();
    assert!(crate::selection::open(&path, None).is_err());
}

#[test]
fn selection_archive_reuses_pages_and_exports_both_generations() {
    use crate::selection::{Scope, SelectionArchive, open};
    let dir = tempdir().unwrap();
    let root = dir.path();
    let mut db = order(root);
    let path = root.join("history");
    let mut archive = SelectionArchive::open(&path).unwrap();
    let mut ids = vec![];
    for n in [2, 3] {
        if n == 3 {
            define(&mut db, 3);
        }
        let (id, added) = archive.save(&db).unwrap();
        assert!(added.bytes > 0);
        assert_eq!(archive.save(&db).unwrap().1.bytes, 0);
        let direct = root.join(n.to_string());
        assert_eq!(db.capture_selection(&direct).unwrap(), id);
        ids.push((direct, id));
    }
    drop(archive);
    drop(db);
    fs::remove_file(root.join("db")).unwrap();
    let archive = SelectionArchive::open(path).unwrap();
    for (direct, id) in ids {
        let out = root.join(&id);
        archive.export(&id, &out).unwrap();
        for name in ["context.lock", "objects.pack"] {
            assert_eq!(
                fs::read(direct.join(name)).unwrap(),
                fs::read(out.join(name)).unwrap()
            );
        }
        let lock = open(out, Some(&id)).unwrap();
        assert_eq!(lock.replay(), lock.rebuild(Scope::Full).unwrap());
    }
}

fn check_scopes(db: &LocalEngine, root: &Path) {
    use crate::selection::{Scope, open};
    let full = root.join("pages");
    let decision = root.join("decision");
    let id = db.capture_selection(&full).unwrap();
    let thin = db.capture_decision(&decision).unwrap();
    let a = open(full, Some(&id)).unwrap();
    let b = open(decision, Some(&thin)).unwrap();
    assert_eq!(a.selection().decision, b.selection().decision);
    assert_eq!(
        a.rebuild(Scope::Full).unwrap(),
        b.rebuild(Scope::Decision).unwrap()
    );
    assert_eq!(a.replay(), b.replay());
}
