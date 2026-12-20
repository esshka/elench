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
