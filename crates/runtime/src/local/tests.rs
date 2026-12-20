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

#[test]
fn patches_preserve_other_values_and_only_commit_actual_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("patch");
    let mut local = LocalEngine::open(&path).unwrap();
    local
        .ingest_document("d", rows(json!({"a":{"x":0,"y":2},"b":{},"c":{"z":1}})))
        .unwrap();
    let updates = rows(json!({"a":{"x":1},"b":{"value":null}}));
    let changes = local.patch_many("d", updates.clone()).unwrap();
    assert_eq!(changes.generation, Some(2));
    assert_eq!(
        changes.changed,
        [Key::field("d", "a", "x"), Key::field("d", "b", "value")]
    );
    assert!(local.patch_many("d", updates).unwrap().changed.is_empty());
    assert_eq!(local.head_generation(), Some(2));
    drop(local);
    let mut local = LocalEngine::open(path).unwrap();
    assert_eq!(
        local.get(&Key::field("d", "a", "y")).unwrap(),
        Some(json!(2))
    );
    assert_eq!(
        local.get(&Key::field("d", "c", "z")).unwrap(),
        Some(json!(1))
    );
    assert_eq!(
        local.get(&Key::field("d", "b", "value")).unwrap(),
        Some(Value::Null)
    );
    assert_eq!(
        local.get(&Key::rows("d")).unwrap(),
        Some(json!(["a", "b", "c"]))
    );
    local.rollback(1).unwrap();
    assert_eq!(
        local.get(&Key::field("d", "a", "x")).unwrap(),
        Some(json!(0))
    );
    assert_eq!(local.get(&Key::field("d", "b", "value")).unwrap(), None);
}

#[test]
fn a_patch_cannot_resurrect_a_removed_record() {
    let dir = tempfile::tempdir().unwrap();
    let mut local = LocalEngine::open(dir.path().join("patch")).unwrap();
    local
        .ingest_document("d", rows(json!({"a":{"x":1},"b":{"x":1}})))
        .unwrap();
    local
        .ingest_document("d", rows(json!({"a":{"x":1}})))
        .unwrap();
    let before = local.graph().snapshot();
    for bad in [
        json!({"a":{"x":2},"b":{"x":2}}),
        json!({"a":{"id":3}}),
        json!({"a":{}}),
    ] {
        assert!(local.patch_many("d", rows(bad)).is_err());
    }
    assert_eq!(local.graph().snapshot(), before);
    assert_eq!(local.head_generation(), Some(2));
}

#[test]
fn atomic_patch_discards_partial_results_and_commits_once_on_retry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("atomic.redb");
    let mut engine = LocalEngine::open(&path).unwrap();
    engine
        .ingest_document("d", rows(json!({"a":{"x":1},"b":{"x":2}})))
        .unwrap();
    let first = Key::output("sum", None);
    let last = Key::output("double", None);
    let mut batch = engine.batch();
    batch.begin(first.clone()).unwrap();
    batch.field("d", "a", "x").unwrap();
    batch.field("d", "b", "x").unwrap();
    batch.finish(json!(3)).unwrap();
    batch.begin(last.clone()).unwrap();
    batch.output(&first).unwrap();
    batch.finish(json!(6)).unwrap();
    engine.commit(batch).unwrap();
    let original = engine.graph().snapshot();
    let updates = || rows(json!({"a":{"x":4},"b":{"x":5}}));
    let (pending, _) = engine.prepare_patch("d", updates()).unwrap();
    assert_eq!(pending.dirty().unwrap(), [first.clone(), last.clone()]);
    assert!(matches!(engine.commit(pending), Err(LocalError::Dirty)));
    let failed = engine.patch_many_and_recompute("d", updates(), |batch, key| {
        if key == &first {
            assert_eq!(batch.field("d", "a", "x")?, Some(json!(4)));
            assert_eq!(batch.field("d", "b", "x")?, Some(json!(5)));
            return Ok(json!(9));
        }
        assert_eq!(batch.output(&first)?, Some(json!(9)));
        Err(LocalError::Invalid("calculation failed"))
    });
    assert!(matches!(
        failed,
        Err(LocalError::Invalid("calculation failed"))
    ));
    assert_eq!(engine.graph().snapshot(), original);
    assert_eq!(engine.store.generation_ids().unwrap(), [1, 2]);
    drop(engine);
    let mut engine = LocalEngine::open(&path).unwrap();
    assert_eq!(engine.graph().snapshot(), original);
    let (old, _) = engine.prepare_patch("d", updates()).unwrap();
    let result = engine
        .patch_many_and_recompute("d", updates(), |batch, key| {
            if key == &first {
                batch.field("d", "a", "x")?;
                batch.field("d", "b", "x")?;
                return Ok(json!(9));
            }
            assert_eq!(batch.output(&first)?, Some(json!(9)));
            Ok(json!(18))
        })
        .unwrap();
    assert_eq!(result.generation, Some(3));
    assert_eq!(result.changed.len(), 2);
    assert_eq!(result.processed, [first, last.clone()]);
    assert!(matches!(engine.commit(old), Err(LocalError::StaleBatch)));
    let noop = engine
        .patch_and_recompute(
            "d",
            "a",
            BTreeMap::from([("x".into(), json!(4))]),
            |_, _| unreachable!(),
        )
        .unwrap();
    assert_eq!(noop.generation, Some(3));
    assert!(noop.processed.is_empty() && noop.changed.is_empty());
    assert_eq!(engine.store.generation(3).unwrap().parent, Some(2));
    drop(engine);
    let mut engine = LocalEngine::open(path).unwrap();
    assert_eq!(engine.get(&last).unwrap(), Some(json!(18)));
    assert!(engine.dirty().unwrap().is_empty());
    engine.rollback(2).unwrap();
    assert_eq!(engine.graph().snapshot(), original);
}

#[test]
fn atomic_refresh_skips_a_consumer_when_its_input_keeps_its_id() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = LocalEngine::open(dir.path().join("local")).unwrap();
    engine
        .ingest_document("d", rows(json!({"a":{"x":1}})))
        .unwrap();
    let flag = Key::output("positive", None);
    let label = Key::output("label", None);
    let mut batch = engine.batch();
    batch.begin(flag.clone()).unwrap();
    batch.field("d", "a", "x").unwrap();
    batch.finish(json!(true)).unwrap();
    batch.begin(label.clone()).unwrap();
    batch.output(&flag).unwrap();
    batch.finish(json!("yes")).unwrap();
    engine.commit(batch).unwrap();

    let result = engine
        .patch_and_recompute(
            "d",
            "a",
            BTreeMap::from([("x".into(), json!(2))]),
            |batch, key| {
                assert_eq!(key, &flag);
                assert_eq!(batch.field("d", "a", "x")?, Some(json!(2)));
                Ok(json!(true))
            },
        )
        .unwrap();
    assert_eq!(result.processed, [flag, label.clone()]);
    assert_eq!(engine.get(&label).unwrap(), Some(json!("yes")));
    assert!(engine.dirty().unwrap().is_empty());
    assert_eq!(
        engine
            .patch_many("d", rows(json!({"a":{"x":3}})))
            .unwrap()
            .dirty,
        result.processed
    );
}

#[test]
fn batch_and_individual_scopes_produce_the_same_stored_graph() {
    let dir = tempfile::tempdir().unwrap();
    let run = |name: &str, planned: bool| {
        let path = dir.path().join(name);
        let mut engine = LocalEngine::open(&path).unwrap();
        engine
            .ingest_document("d", rows(json!({"a":{"price":1,"fee":4}})))
            .unwrap();
        let keys: Vec<_> = (0..300)
            .map(|i| Key::output("row", Some(&i.to_string())))
            .collect();
        let total = Key::output("total", None);
        let compute = |batch: &mut LocalBatch, key: &Key| -> Result<Value, LocalError> {
            if key == &total {
                let mut sum = 0;
                for item in &keys {
                    sum += batch.output(item)?.unwrap().as_u64().unwrap();
                }
                return Ok(json!(sum));
            }
            Ok(batch.field("d", "a", "price")?.unwrap())
        };
        let mut batch = engine.batch();
        for key in keys.iter().chain([&total]) {
            batch.begin(key.clone()).unwrap();
            let value = compute(&mut batch, key).unwrap();
            batch.finish(value).unwrap();
        }
        engine.commit(batch).unwrap();
        for price in [2, 3, 4] {
            let change = engine
                .patch_many("d", rows(json!({"a":{"price":price}})))
                .unwrap();
            assert_eq!(change.dirty.len(), keys.len() + 1);
            if planned {
                let report = engine.recompute_dirty(compute).unwrap();
                assert_eq!(report.processed, change.dirty);
                assert!(report.changed.is_empty());
            } else {
                let mut batch = engine.batch();
                for key in change.dirty {
                    batch.begin(key.clone()).unwrap();
                    let value = compute(&mut batch, &key).unwrap();
                    batch.finish(value).unwrap();
                }
                engine.commit(batch).unwrap();
            }
            assert_eq!(engine.get(&total).unwrap(), Some(json!(price * 300)));
        }
        let head = engine.head_generation();
        let noop = engine.recompute_dirty(|_, _| unreachable!()).unwrap();
        assert!(noop.processed.is_empty());
        assert_eq!(noop.generation, head);
        drop(engine);
        let engine = LocalEngine::open(path).unwrap();
        assert_eq!(engine.get(&total).unwrap(), Some(json!(1200)));
        assert!(engine.dirty().unwrap().is_empty());
        (engine.head_generation(), engine.graph().snapshot())
    };
    assert_eq!(run("manual", false), run("planned", true));
}

#[test]
fn an_interrupted_plan_cannot_publish_a_partial_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = LocalEngine::open(dir.path().join("db")).unwrap();
    engine
        .ingest_document("d", rows(json!({"a":{"x":1}})))
        .unwrap();
    let mut batch = engine.batch();
    for name in ["first", "second"] {
        batch.begin(Key::output(name, None)).unwrap();
        batch.field("d", "a", "x").unwrap();
        batch.finish(json!(1)).unwrap();
    }
    engine.commit(batch).unwrap();
    engine.patch_many("d", rows(json!({"a":{"x":2}}))).unwrap();
    let mut batch = engine.batch();
    assert!(batch.next_recompute().unwrap().unwrap().1);
    assert!(batch.next_recompute().is_err());
    batch.field("d", "a", "x").unwrap();
    batch.finish(json!(2)).unwrap();
    assert!(matches!(engine.commit(batch), Err(LocalError::Dirty)));
    assert_eq!(engine.head_generation(), Some(3));
    assert_eq!(engine.dirty().unwrap().len(), 2);
}

#[test]
fn pending_results_are_visible_to_reads_and_dirty_queries() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = LocalEngine::open(dir.path().join("db")).unwrap();
    engine
        .ingest_document("d", rows(json!({"a":{"x":1}})))
        .unwrap();
    let mut batch = engine.batch();
    for name in ["one", "two"] {
        batch.begin(Key::output(name, None)).unwrap();
        batch.field("d", "a", "x").unwrap();
        batch.finish(json!(1)).unwrap();
    }
    engine.commit(batch).unwrap();
    let (mut batch, _) = engine
        .prepare_patch("d", rows(json!({"a":{"x":2}})))
        .unwrap();
    let plan = batch.dirty().unwrap();
    assert_eq!(
        batch.next_recompute().unwrap(),
        Some((plan[0].clone(), true))
    );
    batch.field("d", "a", "x").unwrap();
    batch.finish(json!(2)).unwrap();
    assert_eq!(batch.dirty().unwrap(), plan[1..]);
    assert_eq!(engine.get(&plan[0]).unwrap(), Some(json!(1)));
    assert_eq!(
        batch.next_recompute().unwrap(),
        Some((plan[1].clone(), true))
    );
    assert_eq!(batch.output(&plan[0]).unwrap(), Some(json!(2)));
    batch.finish(json!(3)).unwrap();
    assert!(batch.dirty().unwrap().is_empty());
    engine.commit(batch).unwrap();
    assert_eq!(engine.manifest(&plan[1]).unwrap(), plan[..1]);
    assert_eq!(engine.get(&plan[1]).unwrap(), Some(json!(3)));
}

#[test]
fn rebuilding_symbol_pools_keeps_ids_reports_and_removed_fields() {
    let dir = tempfile::tempdir().unwrap();
    let run = |file: &str, reopen| {
        let path = dir.path().join(file);
        let mut engine = LocalEngine::open(&path).unwrap();
        let data = (0..300)
            .map(|n| {
                (
                    format!("id/{n}"),
                    BTreeMap::from([("quantity".into(), json!(n)), ("цена".into(), json!(2))]),
                )
            })
            .collect();
        engine.ingest_document("orders", data).unwrap();
        let mut batch = engine.batch();
        for n in 0..300 {
            let record = format!("id/{n}");
            batch.begin(Key::output("orders", Some(&record))).unwrap();
            batch.field("orders", &record, "цена").unwrap();
            batch.finish(json!(2)).unwrap();
        }
        engine.commit(batch).unwrap();
        if reopen {
            drop(engine);
            engine = LocalEngine::open(&path).unwrap();
        }
        let report = engine
            .ingest_document(
                "orders",
                rows(json!({"id/2":{"цена":2},"id/3":{"цена":4,"new":true}})),
            )
            .unwrap();
        assert_eq!(report.dirty.len(), 299);
        assert_eq!(
            engine
                .get(&Key::field("orders", "id/2", "quantity"))
                .unwrap(),
            None
        );
        assert_eq!(
            engine.get(&Key::field("orders", "id/3", "new")).unwrap(),
            Some(json!(true))
        );
        assert_eq!(
            engine.get(&Key::output("orders", Some("id/2"))).unwrap(),
            Some(json!(2))
        );
        let recomputed = engine
            .recompute_dirty(|batch, key| {
                let Key::Output {
                    arg: Some(record), ..
                } = key
                else {
                    unreachable!()
                };
                Ok(batch.field("orders", record, "цена")?.unwrap_or(json!(0)))
            })
            .unwrap();
        assert_eq!(report.dirty, recomputed.processed);
        assert!(engine.dirty().unwrap().is_empty());
        (report.changed, report.dirty, engine.graph().snapshot())
    };
    assert_eq!(run("original", false), run("restored", true));
}

#[test]
fn indexed_reads_match_eager_state_across_checkpoints_and_branches() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("indexed");
    let mut engine = LocalEngine::open(&path).unwrap();
    let mut data = Records::new();
    for n in 0..300 {
        data.insert(
            format!("строка/{n}"),
            BTreeMap::from([("x".into(), json!({"n":n,"items":[1, null, false]}))]),
        );
    }
    engine.ingest_document("d", data).unwrap();
    for n in 1..=34 {
        engine
            .patch_many("d", rows(json!({"строка/1":{"count":n}})))
            .unwrap();
    }
    drop(engine);
    let mut lazy = LocalEngine::open_lazy(&path).unwrap();
    assert!(!lazy.is_loaded());
    assert_eq!(lazy.head_generation(), Some(35));
    for n in 0..300 {
        assert_eq!(
            lazy.get(&Key::field("d", &format!("строка/{n}"), "x"))
                .unwrap(),
            Some(json!({"n":n,"items":[1,null,false]}))
        );
    }
    let key = Key::field("d", "строка/1", "count");
    assert_eq!(lazy.get(&key).unwrap(), Some(json!(34)));
    assert_eq!(lazy.get(&Key::output("absent", None)).unwrap(), None);
    assert!(!lazy.is_loaded());
    let engine = lazy.load().unwrap();
    engine.rollback(3).unwrap();
    engine
        .patch_many("d", rows(json!({"строка/2":{"value":null}})))
        .unwrap();
    drop(lazy);
    let mut lazy = LocalEngine::open_lazy(&path).unwrap();
    assert_eq!(lazy.head_generation(), Some(36));
    assert_eq!(lazy.get(&key).unwrap(), Some(json!(2)));
    assert_eq!(
        lazy.get(&Key::field("d", "строка/2", "value")).unwrap(),
        Some(Value::Null)
    );
    assert!(!lazy.is_loaded());
    lazy.load()
        .unwrap()
        .ingest_document("d", Records::new())
        .unwrap();
    drop(lazy);
    let mut lazy = LocalEngine::open_lazy(&path).unwrap();
    assert_eq!(lazy.get(&key).unwrap(), None);
    assert_eq!(lazy.get(&Key::rows("d")).unwrap(), Some(json!([])));
    assert!(!lazy.is_loaded());
}

#[test]
fn a_legacy_generation_uses_normal_recovery_until_the_next_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("legacy");
    let store = Store::open(&path).unwrap();
    let mut state = State::default();
    state
        .ingest("d", rows(json!({"a":{"x":1,"y":3}})), 1)
        .unwrap();
    store.commit_generation(&state.graph, None, 1).unwrap();
    drop(store);
    let mut lazy = LocalEngine::open_lazy(&path).unwrap();
    assert!(lazy.is_loaded());
    assert_eq!(
        lazy.get(&Key::field("d", "a", "x")).unwrap(),
        Some(json!(1))
    );
    lazy.load()
        .unwrap()
        .patch_many("d", rows(json!({"a":{"x":2}})))
        .unwrap();
    drop(lazy);
    let mut lazy = LocalEngine::open_lazy(path).unwrap();
    assert!(!lazy.is_loaded());
    assert_eq!(
        lazy.get(&Key::field("d", "a", "x")).unwrap(),
        Some(json!(2))
    );
    assert_eq!(
        lazy.get(&Key::field("d", "a", "y")).unwrap(),
        Some(json!(3))
    );
    assert!(!lazy.is_loaded());
}

#[test]
fn sparse_patches_keep_history_and_refresh_dynamic_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let run = |file: &str, eager: bool| {
        let path = dir.path().join(file);
        let mut engine = LocalEngine::open(&path).unwrap();
        engine
            .ingest_document(
                "d",
                rows(json!({"a":{"select":"x","x":1,"y":1},"b":{"price":2}})),
            )
            .unwrap();
        let sum = Key::output("sum", None);
        let source = Key::output("source", None);
        let other = Key::output("other", None);
        let calculate = |b: &mut LocalBatch, k: &Key| {
            if k == &sum {
                return Ok(json!(b.output(&source)?.unwrap().as_u64().unwrap() + 10));
            }
            if k == &other {
                return Ok(b.field("d", "b", "price")?.unwrap());
            }
            let field = b.field("d", "a", "select")?.unwrap();
            if field == "other" {
                return Ok(b.output(&other)?.unwrap());
            }
            Ok(b.field("d", "a", field.as_str().unwrap())?
                .unwrap_or(Value::Null))
        };
        let mut batch = engine.batch();
        for k in [&source, &sum, &other] {
            batch.begin(k.clone()).unwrap();
            let value = calculate(&mut batch, k).unwrap();
            batch.finish(value).unwrap();
        }
        engine.commit(batch).unwrap();
        drop(engine);
        let mut handle = LocalEngine::open_lazy(&path).unwrap();
        if eager {
            handle.load().unwrap();
        }
        let mut reports = vec![];
        for changes in [
            json!({"a":{"x":2}}),
            json!({"a":{"x":3}}),
            json!({"a":{"select":"y","y":3}}),
            json!({"a":{"x":4}}),
            json!({"a":{"select":"other"}}),
            json!({"b":{"price":9}}),
            json!({"a":{"select":"x"},"b":{"price":10}}),
            json!({"b":{"price":11}}),
        ] {
            let result = handle
                .patch_many_and_recompute("d", rows(changes), calculate)
                .unwrap();
            reports.push((result.processed, handle.manifest(&source).unwrap()));
            assert_eq!(eager, handle.is_loaded());
        }
        assert!(reports[3].0.is_empty());
        let deferred = handle.patch_many("d", rows(json!({"a":{"x":8}}))).unwrap();
        assert_eq!(deferred.dirty, [source, sum.clone()]);
        assert!(matches!(handle.get(&sum), Err(LocalError::Dirty)));
        assert_eq!(eager, handle.is_loaded());
        drop(handle);
        let store = Store::open(&path).unwrap();
        let snapshots = store
            .generation_ids()
            .unwrap()
            .into_iter()
            .map(|id| store.generation(id).unwrap().graph.snapshot())
            .collect::<Vec<_>>();
        (reports, snapshots)
    };
    assert_eq!(run("full", true), run("sparse", false));
}

#[test]
fn sparse_batches_detect_conflicts_and_switch_to_full_checkpoints() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("memory");
    let mut engine = LocalEngine::open(&path).unwrap();
    engine
        .ingest_document("d", rows(json!({"a":{"x":1}})))
        .unwrap();
    drop(engine);
    let mut lazy = LocalEngine::open_lazy(&path).unwrap();
    let update = |n| rows(json!({"a":{"x":n}}));
    let (stale, _) = lazy.prepare_patch("d", update(2)).unwrap();
    assert_eq!(lazy.patch_many("d", update(1)).unwrap().generation, Some(1));
    lazy.patch_many("d", update(3)).unwrap();
    assert!(matches!(lazy.commit(stale), Err(LocalError::StaleBatch)));
    let (stale, _) = lazy.prepare_patch("d", update(2)).unwrap();
    assert!(!lazy.is_loaded());
    assert!(matches!(
        lazy.load().unwrap().commit(stale),
        Err(LocalError::StaleBatch)
    ));
    drop(lazy);
    let mut lazy = LocalEngine::open_lazy(&path).unwrap();
    for n in 4..=33 {
        assert_eq!(
            lazy.patch_many("d", update(n)).unwrap().generation,
            Some(n - 1)
        );
        assert!(!lazy.is_loaded());
    }
    assert_eq!(
        lazy.patch_many("d", update(34)).unwrap().generation,
        Some(33)
    );
    assert!(lazy.is_loaded());
    lazy.load().unwrap().rollback(3).unwrap();
    drop(lazy);
    let mut lazy = LocalEngine::open_lazy(&path).unwrap();
    assert_eq!(
        lazy.patch_many("d", update(35)).unwrap().generation,
        Some(34)
    );
    assert!(!lazy.is_loaded());
    drop(lazy);
    let engine = LocalEngine::open(&path).unwrap();
    assert_eq!(
        engine.get(&Key::field("d", "a", "x")).unwrap(),
        Some(json!(35))
    );
    assert_eq!(engine.store.generation(34).unwrap().parent, Some(3));
    assert_eq!(engine.graph().len(), 5);
}

fn strict_spec(version: &str) -> elench_core::derivation::DerivationSpec {
    use elench_core::derivation::{DerivationSpec, Value as Typed};
    DerivationSpec {
        name: "double".into(),
        kind: "rust".into(),
        version: version.into(),
        interface: "v1".into(),
        output_schema: "json".into(),
        implementation: Typed::Text(version.into()).id().unwrap(),
        configuration: Typed::Null,
        environment: Typed::Null,
        runtime: "local".into(),
        dependency_policy: "direct".into(),
        evaluator: "1".into(),
    }
}

#[test]
fn strict_sync_reaches_unopened_instances_and_rejects_stale_batches() {
    use elench_core::derivation::Value as Typed;
    let dir = tempfile::tempdir().unwrap();
    for count in [1, 100, 1000] {
        let path = dir.path().join(count.to_string());
        let mut engine = LocalEngine::open_strict(&path).unwrap();
        engine
            .ingest_document("d", rows(json!({"a":{"price":100}})))
            .unwrap();
        engine.register_definition(strict_spec("2")).unwrap();
        engine.sync_definitions().unwrap();
        let mut batch = engine.batch();
        let keys: Vec<_> = (0..count)
            .map(|n| Key::output("double", Some(&n.to_string())))
            .collect();
        for key in &keys {
            batch.begin(key.clone()).unwrap();
            batch.field("d", "a", "price").unwrap();
            batch.finish(json!(200)).unwrap();
        }
        let head = engine.commit(batch).unwrap().unwrap();
        let first = engine.record_id(&keys[0]).unwrap().unwrap();
        drop(engine);
        let mut engine = LocalEngine::open_strict(&path).unwrap();
        engine.register_definition(strict_spec("3")).unwrap();
        assert!(matches!(
            engine.batch().output(&keys[0]),
            Err(LocalError::Definitions)
        ));
        assert!(matches!(
            engine.build_context_lock(),
            Err(LocalError::Definitions)
        ));
        engine.sync_definitions().unwrap();
        assert_eq!(engine.dirty().unwrap().len(), count);
        let stale = engine.batch();
        let changed = engine
            .recompute_dirty(|batch, _| {
                batch.field("d", "a", "price")?;
                Ok(json!(300))
            })
            .unwrap();
        assert_eq!(changed.processed.len(), count);
        assert!(matches!(engine.commit(stale), Err(LocalError::StaleBatch)));
        assert_eq!(engine.get(keys.last().unwrap()).unwrap(), Some(json!(300)));
        let current = engine.record_id(&keys[0]).unwrap().unwrap();
        assert_ne!(current, first);
        let Typed::Array(record) = engine.store.object("record", current.as_bytes()).unwrap()
        else {
            panic!()
        };
        assert_eq!(record.len(), 5);
        engine.rollback(head).unwrap();
        assert_eq!(engine.record_id(&keys[0]).unwrap(), Some(first));
        assert!(engine.get(&keys[0]).is_err());
        engine.register_definition(strict_spec("2")).unwrap();
        assert_eq!(engine.get(&keys[0]).unwrap(), Some(json!(200)));
    }
}

#[test]
fn strict_formula_and_evidence_follow_rollback() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data");
    let mut lazy = LocalEngine::open_lazy_with_mode(&path, true).unwrap();
    lazy.run_command(
        "ingest_document",
        json!({"document":"d","records":[{"id":"a","price":100}]}),
    )
    .unwrap();
    let define = |factor: i64| {
        json!({"name":"total","formula":{"op":"multiply",
        "left":{"op":"field","document":"d","record":"a","field":"price"},
        "right":{"op":"literal","value":factor}}})
    };
    let key = Key::output("total", None);
    lazy.run_command("define", define(2)).unwrap();
    let first = lazy.record_id(&key).unwrap().unwrap();
    drop(lazy);
    let mut lazy = LocalEngine::open_lazy_with_mode(&path, true).unwrap();
    assert_eq!(lazy.record_id(&key).unwrap(), Some(first));
    assert!(!lazy.is_loaded());
    lazy.run_command("define", define(3)).unwrap();
    let second = lazy.record_id(&key).unwrap().unwrap();
    assert_ne!(first, second);
    lazy.run_command("rollback", json!({"target_gen":2}))
        .unwrap();
    assert_eq!(lazy.record_id(&key).unwrap(), Some(first));
    assert_eq!(lazy.get(&key).unwrap(), Some(json!(200)));
    lazy.run_command(
        "patch",
        json!({"document":"d","record":"a","fields":{"price":120},"recompute":true}),
    )
    .unwrap();
    assert_eq!(lazy.get(&key).unwrap(), Some(json!(240)));
    assert_ne!(lazy.record_id(&key).unwrap(), Some(second));
}
