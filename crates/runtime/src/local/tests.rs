use super::*;
use serde_json::json;

fn rows(v: Value) -> Records {
    serde_json::from_value(v).unwrap()
}

#[test]
fn missing_and_null_and_membership_have_separate_versions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("local.redb");
    let mut local = LocalEngine::open(&path).unwrap();
    let keys = Key::output("keys", None);
    let value = Key::output("value", None);
    let mut batch = local.batch();
    batch.begin(keys.clone()).unwrap();
    assert!(batch.keys("orders").unwrap().is_empty());
    batch.finish(json!(0)).unwrap();
    batch.begin(value.clone()).unwrap();
    assert_eq!(batch.field("orders", "A", "price").unwrap(), None);
    batch.finish(json!("absent")).unwrap();
    local.commit(batch).unwrap();
    drop(local);
    let mut local = LocalEngine::open(&path).unwrap();
    let change = local
        .ingest_document("orders", rows(json!({"A": {}})))
        .unwrap();
    assert_eq!(change.dirty, [keys]);
    assert_eq!(local.get(&value).unwrap(), Some(json!("absent")));
    local
        .ingest_document("orders", rows(json!({"A": {"price":null}})))
        .unwrap();
    assert!(local.get(&value).is_err());
    let mut batch = local.batch();
    batch.begin(value.clone()).unwrap();
    assert_eq!(
        batch.field("orders", "A", "price").unwrap(),
        Some(Value::Null)
    );
    batch.finish(Value::Null).unwrap();
    local.commit(batch).unwrap();
    assert_eq!(local.get(&value).unwrap(), Some(Value::Null));
    local.ingest_document("orders", Records::new()).unwrap();
    assert!(local.get(&value).is_err());
    assert!(
        local
            .build_context_lock()
            .unwrap()
            .active_nodes
            .iter()
            .all(|node| !matches!(node.key, Key::Output { .. }))
    );
}

#[test]
fn a_stale_or_incomplete_batch_cannot_change_the_head() {
    let dir = tempfile::tempdir().unwrap();
    let mut local = LocalEngine::open(dir.path().join("store")).unwrap();
    let mut batch = local.batch();
    let key = Key::output("count", None);
    batch.begin(key.clone()).unwrap();
    assert!(batch.begin(key).is_err());
    assert!(matches!(
        batch.finish(json!(3)),
        Err(LocalError::Graph(elench_core::GraphError::EmptyManifest))
    ));
    assert!(local.commit(batch).is_err());
    assert_eq!(local.head_generation(), None);
    let old = local.batch();
    local.ingest_document("x", Records::new()).unwrap();
    assert!(matches!(local.commit(old), Err(LocalError::StaleBatch)));
    let old = local.batch();
    local.rollback(1).unwrap();
    assert!(matches!(local.commit(old), Err(LocalError::StaleBatch)));
    assert_eq!(local.head_generation(), Some(1));
}

#[test]
fn structural_diff_is_atomic_and_independent_of_order() {
    let dir = tempfile::tempdir().unwrap();
    let mut local = LocalEngine::open(dir.path().join("store")).unwrap();
    local
        .ingest_document("d", rows(json!({"a/b":{"c":1},"a":{"b/c":2}})))
        .unwrap();
    let original = local.graph().snapshot();
    let same = local
        .ingest_document("d", rows(json!({"a":{"b/c":2},"a/b":{"c":1}})))
        .unwrap();
    assert!(same.changed.is_empty());
    assert_eq!(same.generation, Some(1));
    let bad = BTreeMap::from([
        ("d".into(), Records::new()),
        ("z".into(), rows(json!({"":{"a":5}}))),
    ]);
    assert!(local.ingest_documents(bad).is_err());
    assert_eq!(local.graph().snapshot(), original);
    let changes = local
        .ingest_document("d", rows(json!({"a/b":{"c":2},"a":{"b/c":2}})))
        .unwrap();
    assert_eq!(changes.changed, [Key::field("d", "a/b", "c")]);
    local.rollback(1).unwrap();
    assert_eq!(local.graph().snapshot(), original);
    assert_eq!(
        local
            .ingest_document("d", Records::new())
            .unwrap()
            .generation,
        Some(3)
    );
}

#[test]
fn an_ordinary_graph_cannot_be_loaded_as_a_local_graph() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("normal");
    let mut graph = EvidenceGraph::new();
    graph.insert_fact("A", "one", 1, 1.0).unwrap();
    Store::open(&path)
        .unwrap()
        .commit_generation(&graph, None, 1)
        .unwrap();
    assert!(matches!(
        LocalEngine::open(path),
        Err(LocalError::InvalidStore)
    ));
}
