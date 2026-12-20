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
    for id in a.body.objects.keys() {
        let data = fs::read(root.join("a/objects").join(id)).unwrap();
        assert_eq!(bundle::digest(&data), *id);
        assert!(!String::from_utf8_lossy(&data).contains("unrelated"));
    }
    let all = db.capture_context(root.join("full"), None).unwrap();
    assert_eq!(
        fs::read(root.join("full/objects").join(all.body.render)).unwrap(),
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
    for id in a.body.objects.keys() {
        let p = path.join("objects").join(id);
        let mut bytes = fs::read(&p).unwrap();
        bytes[0] ^= 1;
        fs::write(&p, &bytes).unwrap();
        assert!(verify(&path, None).is_err());
        bytes[0] ^= 1;
        fs::write(&p, bytes).unwrap();
    }
    fs::remove_file(path.join("objects").join(&a.body.render)).unwrap();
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
    let a = db.capture_context(&path, None).unwrap();
    let render = path.join("objects").join(a.body.render);
    let outside = dir.path().join("elsewhere");
    fs::rename(&render, &outside).unwrap();
    std::os::unix::fs::symlink(outside, render).unwrap();
    assert!(verify(&path, None).is_err());
}
