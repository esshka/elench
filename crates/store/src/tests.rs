use std::collections::BTreeSet;

use elench_core::{EdgeKind, NodeId, RewardEstimator};
use tempfile::TempDir;

use super::*;

// Freeze the original version 2 checkpoint independently of delta records.
fn encode(stored: &Stored) -> Result<Vec<u8>, StoreError> {
    delta::encode(stored, 0)
}

fn new_store() -> (TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("elench.redb")).unwrap();
    (dir, store)
}

/// A graph with each node kind, each edge kind, a dirty node and a rule with trials, and
/// a lock with a dropped conflict. `flipped` changes the insertion order only.
fn sample(flipped: bool) -> (EvidenceGraph, ContextLock) {
    let mut graph = EvidenceGraph::new();
    let (old, other) = if flipped {
        let other = graph.insert_fact("other", "web", 2, 0.4).unwrap();
        (graph.insert_fact("old", "user", 1, 0.9).unwrap(), other)
    } else {
        (
            graph.insert_fact("old", "user", 1, 0.9).unwrap(),
            graph.insert_fact("other", "web", 2, 0.4).unwrap(),
        )
    };
    let stale = graph.insert_derived("stale", 0, &[old]).unwrap();
    let clean = graph.insert_derived("clean", 0, &[other]).unwrap();
    let rule = graph.insert_rule("cite the source", 12).unwrap();
    let new = graph.insert_fact("new", "user", 3, 1.0).unwrap();

    let mut links = [
        (new, old, EdgeKind::Supersedes),
        (clean, new, EdgeKind::Supports),
        (other, old, EdgeKind::Contradicts),
    ];
    if flipped {
        links.reverse();
    }
    for (from, to, kind) in links {
        graph.add_edge(from, to, kind).unwrap();
    }
    let estimator = RewardEstimator::SampleMean;
    graph.record_reward(rule, 1.0, estimator).unwrap();
    graph.record_reward(rule, 0.5, estimator).unwrap();
    assert_eq!(graph.dirty(), vec![stale]);

    let lock = ContextLock {
        generation: 1,
        active_nodes: BTreeSet::from([new, other, clean, rule]),
        dropped_conflicts: BTreeSet::from([(other, old)]),
    };
    (graph, lock)
}

fn small_graph(text: &str) -> EvidenceGraph {
    let mut graph = EvidenceGraph::new();
    graph.insert_fact(text, "test", 0, 1.0).unwrap();
    graph
}

fn write_raw(store: &Store, id: u64, bytes: &[u8]) {
    let write = store.db.begin_write().unwrap();
    write
        .open_table(GENERATIONS)
        .unwrap()
        .insert(id, bytes)
        .unwrap();
    write.commit().unwrap();
}

#[test]
fn a_new_store_is_empty() {
    let (_dir, store) = new_store();

    assert_eq!(store.head_generation().unwrap(), None);
    assert!(store.generation_ids().unwrap().is_empty());
    assert_eq!(
        store.cache_get(&cache_key("model", b"request")).unwrap(),
        None
    );
    assert!(matches!(
        store.generation(1),
        Err(StoreError::UnknownGeneration(1))
    ));
}

#[test]
fn generation_numbers_start_at_one_and_increase() {
    let (_dir, store) = new_store();

    for expected in 1..=4 {
        let id = store
            .commit_generation(&small_graph("a"), None, 100)
            .unwrap();
        assert_eq!(id, expected);
        assert_eq!(store.head_generation().unwrap(), Some(expected));
    }
    assert_eq!(store.generation_ids().unwrap(), vec![1, 2, 3, 4]);
}

#[test]
fn a_generation_comes_back_as_it_was_stored() {
    let (_dir, store) = new_store();
    let (graph, lock) = sample(false);

    let id = store
        .commit_generation(&graph, Some(&lock), 1_700_000_000)
        .unwrap();
    let generation = store.generation(id).unwrap();

    assert_eq!(generation.id, 1);
    assert_eq!(generation.graph.snapshot(), graph.snapshot());
    assert_eq!(generation.graph.dirty(), graph.dirty());
    assert_eq!(generation.graph.rule_stats(), graph.rule_stats());
    assert_eq!(generation.lock, Some(lock));
    assert_eq!(generation.parent, None);
    assert_eq!(generation.timestamp, 1_700_000_000);
}

#[test]
fn a_generation_without_a_lock_has_no_lock() {
    let (_dir, store) = new_store();
    let id = store.commit_generation(&small_graph("a"), None, 5).unwrap();
    assert_eq!(store.generation(id).unwrap().lock, None);
}

#[test]
fn each_generation_records_its_parent() {
    let (_dir, store) = new_store();
    store.commit_generation(&small_graph("a"), None, 1).unwrap();
    store.commit_generation(&small_graph("b"), None, 2).unwrap();

    assert_eq!(store.generation(1).unwrap().parent, None);
    assert_eq!(store.generation(2).unwrap().parent, Some(1));
}

#[test]
fn a_later_commit_does_not_change_an_earlier_generation() {
    let (_dir, store) = new_store();
    let first = small_graph("first");
    store.commit_generation(&first, None, 1).unwrap();
    store
        .commit_generation(&small_graph("second"), None, 2)
        .unwrap();

    assert_eq!(
        store.generation(1).unwrap().graph.snapshot(),
        first.snapshot()
    );
}

#[test]
fn the_data_stays_after_the_store_is_opened_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("elench.redb");
    let (graph, lock) = sample(false);
    let key = cache_key("jev-1", b"request");
    {
        let store = Store::open(&path).unwrap();
        store.commit_generation(&graph, Some(&lock), 10).unwrap();
        store
            .commit_generation(&small_graph("b"), None, 20)
            .unwrap();
        store.rollback(1).unwrap();
        store.cache_put(&key, b"answer").unwrap();
    }

    let store = Store::open(&path).unwrap();
    assert_eq!(store.head_generation().unwrap(), Some(1));
    assert_eq!(store.generation_ids().unwrap(), vec![1, 2]);
    let generation = store.generation(1).unwrap();
    assert_eq!(generation.graph.snapshot(), graph.snapshot());
    assert_eq!(generation.lock, Some(lock));
    assert_eq!(store.cache_get(&key).unwrap(), Some(b"answer".to_vec()));
    assert_eq!(
        store
            .commit_generation(&small_graph("c"), None, 30)
            .unwrap(),
        3
    );
}

#[test]
fn rollback_moves_the_head_and_keeps_the_history() {
    let (_dir, store) = new_store();
    let graphs = [small_graph("one"), small_graph("two"), small_graph("three")];
    for graph in &graphs {
        store.commit_generation(graph, None, 1).unwrap();
    }

    store.rollback(1).unwrap();

    assert_eq!(store.head_generation().unwrap(), Some(1));
    assert_eq!(store.generation_ids().unwrap(), vec![1, 2, 3]);
    for (id, graph) in (1..).zip(&graphs) {
        assert_eq!(
            store.generation(id).unwrap().graph.snapshot(),
            graph.snapshot()
        );
    }
}

#[test]
fn a_commit_after_a_rollback_gets_a_new_number_and_the_head_as_parent() {
    let (_dir, store) = new_store();
    for text in ["one", "two", "three"] {
        store
            .commit_generation(&small_graph(text), None, 1)
            .unwrap();
    }
    store.rollback(1).unwrap();

    let id = store
        .commit_generation(&small_graph("four"), None, 2)
        .unwrap();

    assert_eq!(id, 4);
    assert_eq!(store.head_generation().unwrap(), Some(4));
    assert_eq!(store.generation(4).unwrap().parent, Some(1));
    assert_eq!(store.generation_ids().unwrap(), vec![1, 2, 3, 4]);
}

#[test]
fn rollback_to_a_later_generation_is_possible() {
    let (_dir, store) = new_store();
    for text in ["one", "two", "three"] {
        store
            .commit_generation(&small_graph(text), None, 1)
            .unwrap();
    }
    store.rollback(1).unwrap();
    store.rollback(3).unwrap();
    assert_eq!(store.head_generation().unwrap(), Some(3));
}

#[test]
fn rollback_to_an_unknown_generation_is_an_error_and_keeps_the_head() {
    let (_dir, store) = new_store();
    store.commit_generation(&small_graph("a"), None, 1).unwrap();

    assert!(matches!(
        store.rollback(9),
        Err(StoreError::UnknownGeneration(9))
    ));
    assert_eq!(store.head_generation().unwrap(), Some(1));
}

#[test]
fn the_insertion_order_of_the_graph_does_not_change_the_stored_bytes() {
    let stored = |flipped| {
        let (graph, lock) = sample(flipped);
        encode(&Stored {
            graph: graph.snapshot(),
            lock: Some(lock),
            parent: Some(3),
            timestamp: 42,
        })
        .unwrap()
    };
    assert_eq!(stored(false), stored(true));
}

// If this fails, the stored format changed: increase FORMAT_VERSION, add a FORMAT entry
// to CHANGELOG.md, then update the hash.
#[test]
fn the_stored_format_is_frozen() {
    let (graph, lock) = sample(false);
    let bytes = encode(&Stored {
        graph: graph.snapshot(),
        lock: Some(lock),
        parent: Some(3),
        timestamp: 42,
    })
    .unwrap();

    assert_eq!(bytes[0], delta::FULL);
    assert_eq!(
        blake3::hash(&bytes).to_hex().as_str(),
        "41111ec6b173af0382bf07f19edcf109711c26dcc255f1ce6e8f17d29422179c"
    );
}

#[test]
fn an_unknown_format_version_is_an_error() {
    let (_dir, store) = new_store();
    write_raw(&store, 1, &[FORMAT_VERSION + 1, 0, 0, 0]);

    assert!(matches!(
        store.generation(1),
        Err(StoreError::FormatVersion {
            generation: 1,
            found
        }) if found == FORMAT_VERSION + 1
    ));
}

#[test]
fn damaged_bytes_are_an_error() {
    let (_dir, store) = new_store();
    let (graph, lock) = sample(false);
    let bytes = encode(&Stored {
        graph: graph.snapshot(),
        lock: Some(lock),
        parent: None,
        timestamp: 1,
    })
    .unwrap();
    write_raw(&store, 1, &bytes[..bytes.len() / 2]);
    write_raw(&store, 2, &[]);

    assert!(matches!(
        store.generation(1),
        Err(StoreError::Decode { generation: 1, .. })
    ));
    assert!(matches!(
        store.generation(2),
        Err(StoreError::Decode { generation: 2, .. })
    ));
}

#[test]
fn a_stored_graph_that_breaks_a_graph_rule_is_an_error() {
    let (_dir, store) = new_store();
    let (graph, _) = sample(false);
    let mut snapshot = graph.snapshot();
    let unknown = NodeId::from_bytes([7; 32]);
    snapshot
        .edges
        .push((snapshot.nodes[0].id(), unknown, EdgeKind::Supports));
    let bytes = encode(&Stored {
        graph: snapshot,
        lock: None,
        parent: None,
        timestamp: 1,
    })
    .unwrap();
    write_raw(&store, 1, &bytes);

    assert!(matches!(
        store.generation(1),
        Err(StoreError::InvalidGraph { generation: 1, .. })
    ));
}

#[test]
fn the_cache_misses_then_hits() {
    let (_dir, store) = new_store();
    let key = cache_key("jev-1", b"request");

    assert_eq!(store.cache_get(&key).unwrap(), None);
    store.cache_put(&key, b"answer").unwrap();
    assert_eq!(store.cache_get(&key).unwrap(), Some(b"answer".to_vec()));
}

#[test]
fn the_cache_keeps_the_first_value_for_a_key() {
    let (_dir, store) = new_store();
    let key = cache_key("jev-1", b"request");

    store.cache_put(&key, b"first").unwrap();
    store.cache_put(&key, b"second").unwrap();
    assert_eq!(store.cache_get(&key).unwrap(), Some(b"first".to_vec()));
}

#[test]
fn the_cache_holds_an_empty_value() {
    let (_dir, store) = new_store();
    let key = cache_key("jev-1", b"request");

    store.cache_put(&key, b"").unwrap();
    assert_eq!(store.cache_get(&key).unwrap(), Some(Vec::new()));
}

#[test]
fn a_different_model_version_or_payload_is_a_cache_miss() {
    let (_dir, store) = new_store();
    store
        .cache_put(&cache_key("jev-1", b"request"), b"answer")
        .unwrap();

    assert_eq!(
        store.cache_get(&cache_key("jev-2", b"request")).unwrap(),
        None
    );
    assert_eq!(
        store.cache_get(&cache_key("jev-1", b"other")).unwrap(),
        None
    );
}

#[test]
fn the_cache_key_is_the_same_for_the_same_input() {
    assert_eq!(
        cache_key("jev-1", b"request"),
        cache_key("jev-1", b"request")
    );
}

#[test]
fn model_version_and_payload_do_not_run_together_in_the_key() {
    assert_ne!(cache_key("ab", b"c"), cache_key("a", b"bc"));
    assert_ne!(cache_key("", b"abc"), cache_key("abc", b""));
}

// If this fails, the key format changed: add a FORMAT entry to CHANGELOG.md, then update the hex.
#[test]
fn the_cache_key_format_is_frozen() {
    let key = cache_key("typesafe/jev-1.14", b"{\"input\":\"x\"}");
    assert_eq!(
        key.to_string(),
        "cf8f7efb7296c492d92f5b0e76f24730c109e2ba3260d3d75a9971654571b0d3"
    );
    assert_eq!(
        format!("{key:?}"),
        format!("CacheKey({:.8})", key.to_string())
    );
}

/// Speed measurement, not a pass or fail test. Run it with:
/// `cargo test -p elench-store --release -- --ignored --nocapture measure`
#[test]
#[ignore = "measurement"]
fn measure_cache_put_time() {
    let (_dir, store) = new_store();
    let answer = vec![7_u8; 2048];
    let count = 50_u32;

    let start = std::time::Instant::now();
    for index in 0..count {
        let key = cache_key("jev-1", &index.to_le_bytes());
        store.cache_put(&key, &answer).unwrap();
    }
    println!("one cache_put: {:?}", start.elapsed() / count);

    let (graph, lock) = sample(false);
    let start = std::time::Instant::now();
    for _ in 0..count {
        store.commit_generation(&graph, Some(&lock), 1).unwrap();
    }
    println!("one commit_generation: {:?}", start.elapsed() / count);
}

/// Speed measurement for a graph of 2000 nodes. Run it as `measure_cache_put_time`.
#[test]
#[ignore = "measurement"]
fn measure_large_generation_time() {
    let mut graph = EvidenceGraph::new();
    let mut nodes: Vec<NodeId> = (0..1500)
        .map(|i| {
            graph
                .insert_fact(format!("fact {i}"), "test", i, 1.0)
                .unwrap()
        })
        .collect();
    for i in 0..500 {
        let manifest = [nodes[i * 3 % nodes.len()], nodes[i * 7 % nodes.len()]];
        nodes.push(
            graph
                .insert_derived(format!("derived {i}"), 0, &manifest)
                .unwrap(),
        );
    }
    for i in 0..200 {
        graph
            .add_edge(nodes[i], nodes[i + 700], EdgeKind::Contradicts)
            .unwrap();
    }
    let (_dir, store) = new_store();

    let start = std::time::Instant::now();
    let id = store.commit_generation(&graph, None, 1).unwrap();
    println!("commit_generation, 2000 nodes: {:?}", start.elapsed());

    let start = std::time::Instant::now();
    let generation = store.generation(id).unwrap();
    println!("generation, 2000 nodes: {:?}", start.elapsed());
    assert_eq!(generation.graph.len(), 2000);
}

#[test]
fn cache_stats_count_the_lookups_only() {
    let (_dir, store) = new_store();
    let key = cache_key("model-1", b"payload");

    assert_eq!(store.cache_lookup(&key).unwrap(), None);
    store.cache_put(&key, b"answer").unwrap();
    // A plain get is not a lookup: the oracle wrapper reads its own put again.
    assert_eq!(store.cache_get(&key).unwrap(), Some(b"answer".to_vec()));
    assert_eq!(store.cache_lookup(&key).unwrap(), Some(b"answer".to_vec()));
    assert_eq!(store.cache_lookup(&key).unwrap(), Some(b"answer".to_vec()));

    assert_eq!(store.cache_stats(), CacheStats { hits: 2, misses: 1 });
}

#[test]
fn cache_put_many_keeps_the_first_value_for_each_key() {
    let (_dir, store) = new_store();
    let old = cache_key("model-1", b"old");
    let new = cache_key("model-1", b"new");
    store.cache_put(&old, b"stored").unwrap();

    let before = store
        .cache_put_many(&[
            (old, b"ignored".to_vec()),
            (new, b"first".to_vec()),
            (new, b"second".to_vec()),
        ])
        .unwrap();

    // The result has the value that was there before each entry.
    assert_eq!(
        before,
        vec![Some(b"stored".to_vec()), None, Some(b"first".to_vec())]
    );
    assert_eq!(store.cache_get(&old).unwrap(), Some(b"stored".to_vec()));
    assert_eq!(store.cache_get(&new).unwrap(), Some(b"first".to_vec()));
    assert!(store.cache_put_many(&[]).unwrap().is_empty());
}

fn raw(store: &Store, id: u64) -> Vec<u8> {
    let read = store.db.begin_read().unwrap();
    let table = read.open_table(GENERATIONS).unwrap();
    table.get(id).unwrap().unwrap().value().to_vec()
}

#[test]
fn tracked_deltas_keep_old_manifests_dirty_flags_rules_and_locks() {
    let (dir, store) = new_store();
    let path = dir.path().join("elench.redb");
    let mut graph = EvidenceGraph::new();
    let a = graph.insert_fact("a", "doc", 1, 1.0).unwrap();
    let b = graph.insert_fact("b", "doc", 1, 1.0).unwrap();
    let d = graph.insert_derived("value", 1, &[a, b]).unwrap();
    let rule = graph.insert_rule("rule", 7).unwrap();
    let first = graph.snapshot();
    store.commit_tracked(&mut graph, None, 10).unwrap();
    assert_eq!(raw(&store, 1)[0], delta::FULL);
    let c = graph.insert_fact("c", "doc", 2, 1.0).unwrap();
    graph.add_edge(c, a, EdgeKind::Supersedes).unwrap();
    graph
        .record_reward(rule, 0.5, RewardEstimator::SampleMean)
        .unwrap();
    let second = graph.snapshot();
    let lock = ContextLock {
        generation: 2,
        active_nodes: BTreeSet::from([c]),
        ..ContextLock::default()
    };
    store.commit_tracked(&mut graph, Some(&lock), 20).unwrap();
    assert_eq!(&raw(&store, 2)[..2], &[FORMAT_VERSION, 1]);
    graph.replace_manifest(d, &[c]).unwrap();
    graph.clear_dirty(d).unwrap();
    graph.retire_rule(rule).unwrap();
    graph.add_edge(b, c, EdgeKind::Supports).unwrap();
    store.commit_tracked(&mut graph, None, 30).unwrap();
    let third = graph.snapshot();
    assert_eq!(&raw(&store, 3)[..2], &[FORMAT_VERSION, 2]);
    drop(store);
    let store = Store::open(path).unwrap();
    let restored = store.generation(3).unwrap();
    assert_eq!(restored.graph.snapshot(), third);
    assert_eq!(restored.lock, None);
    assert_eq!(restored.graph.manifest(d).unwrap(), [c]);
    assert!(restored.graph.dirty().is_empty());
    let mut restored = store.generation(2).unwrap();
    assert_eq!(restored.graph.snapshot(), second);
    assert_eq!(restored.graph.dirty(), [d]);
    assert_eq!(restored.timestamp, 20);
    assert_eq!(restored.lock, Some(lock));
    store.rollback(2).unwrap();
    restored.graph.replace_manifest(d, &[b]).unwrap();
    restored.graph.clear_dirty(d).unwrap();
    let branch = restored.graph.snapshot();
    assert_eq!(
        store.commit_tracked(&mut restored.graph, None, 40).unwrap(),
        4
    );
    assert_eq!(store.generation(4).unwrap().parent, Some(2));
    assert_eq!(store.generation(4).unwrap().graph.snapshot(), branch);
    assert_eq!(store.generation(3).unwrap().graph.snapshot(), third);
    assert_eq!(store.generation(1).unwrap().graph.snapshot(), first);
}

#[test]
fn checkpoints_bound_replay_and_bad_deltas_fail_closed() {
    let (_dir, store) = new_store();
    let mut graph = small_graph("base");
    let mut snapshots = Vec::new();
    for i in 1..=u64::from(delta::MAX_DEPTH) + 3 {
        graph.insert_fact(i.to_string(), "f", 1, 1.0).unwrap();
        store.commit_tracked(&mut graph, None, 0).unwrap();
        snapshots.push(graph.snapshot());
    }
    for (i, snapshot) in (1..).zip(snapshots) {
        assert_eq!(store.generation(i).unwrap().graph.snapshot(), snapshot);
    }
    let checkpoint = u64::from(delta::MAX_DEPTH) + 2;
    assert_eq!(raw(&store, checkpoint)[0], delta::FULL);
    assert_eq!(&raw(&store, checkpoint + 1)[..2], &[FORMAT_VERSION, 1]);
    let mut bytes = raw(&store, 2);
    bytes[3] ^= 1;
    write_raw(&store, 2, &bytes);
    assert!(matches!(
        store.generation(3),
        Err(StoreError::Decode { generation: 2, .. })
    ));
    assert!(store.generation(checkpoint + 1).is_ok());
}

#[test]
fn an_untracked_graph_can_replace_nodes_or_change_only_edges() {
    let (_dir, store) = new_store();
    let mut graph = small_graph("old");
    let a = graph.nodes().next().unwrap().0;
    let b = graph.insert_fact("b", "f", 1, 1.0).unwrap();
    store.commit_generation(&graph, None, 0).unwrap();
    graph.add_edge(b, a, EdgeKind::Contradicts).unwrap();
    store.commit_generation(&graph, None, 1).unwrap();
    assert_eq!(raw(&store, 2)[0], FORMAT_VERSION);
    assert_eq!(
        store.generation(2).unwrap().graph.snapshot(),
        graph.snapshot()
    );
    let other = small_graph("other");
    store.commit_generation(&other, None, 2).unwrap();
    assert_eq!(raw(&store, 3)[0], delta::FULL);
    assert_eq!(
        store.generation(3).unwrap().graph.snapshot(),
        other.snapshot()
    );
}

#[test]
fn a_small_update_does_not_copy_a_large_unchanged_fact() {
    let (_dir, store) = new_store();
    let mut graph = small_graph(&"z".repeat(100_000));
    store.commit_tracked(&mut graph, None, 1).unwrap();
    let mut fork = graph.clone();
    graph.insert_fact("new", "doc", 2, 1.0).unwrap();
    store.commit_tracked(&mut graph, None, 2).unwrap();
    assert!(raw(&store, 2).len() < 256);
    // The fork did not inherit the second generation.
    fork.insert_fact("other", "doc", 3, 1.0).unwrap();
    store.commit_tracked(&mut fork, None, 3).unwrap();
    assert_eq!(
        store.generation(3).unwrap().graph.snapshot(),
        fork.snapshot()
    );
}

#[test]
fn delta_bytes_are_independent_of_insertion_order() {
    let build = |reverse| {
        let (_dir, store) = new_store();
        let mut graph = small_graph("unchanged");
        store.commit_tracked(&mut graph, None, 1).unwrap();
        let mut texts = ["a", "b", "c"];
        if reverse {
            texts.reverse();
        }
        let inputs: Vec<_> = texts
            .iter()
            .map(|text| graph.insert_fact(*text, "test", 2, 1.0).unwrap())
            .collect();
        graph.insert_derived("output", 2, &inputs).unwrap();
        store.commit_tracked(&mut graph, None, 2).unwrap();
        assert_eq!(
            store.generation(2).unwrap().graph.snapshot(),
            graph.snapshot()
        );
        raw(&store, 2)
    };
    let bytes = build(false);
    assert_eq!(bytes, build(true));
    assert_eq!(
        blake3::hash(&bytes).to_hex().as_str(),
        "8ce714a12c529cb7e92b57fe4d423152e771064512abccfa6a306722b535157d"
    );
}

#[test]
fn reject_invalid_delta_links_even_with_a_valid_checksum() {
    let (_dir, store) = new_store();
    store.commit_generation(&small_graph("a"), None, 1).unwrap();
    for (parent, depth) in [(Some(2), 1), (None, 1), (Some(1), 2)] {
        let record = Stored {
            graph: small_graph("b").snapshot(),
            lock: None,
            parent,
            timestamp: 2,
        };
        write_raw(&store, 2, &delta::encode(&record, depth).unwrap());
        assert!(matches!(
            store.generation(2),
            Err(StoreError::Decode { generation: 2, .. })
        ));
    }
}

#[test]
fn borrowed_deltas_and_owned_checkpoints_keep_the_original_bytes() {
    let (mut graph, lock) = sample(false);
    let base = graph.track_changes();
    let input = graph.insert_fact("additional", "test", 12, 1.0).unwrap();
    for i in 0..140 {
        graph
            .insert_derived(format!("value {i}"), 13, &[input])
            .unwrap();
    }
    let replacement = graph.insert_fact("replacement", "test", 14, 1.0).unwrap();
    graph
        .add_edge(replacement, input, EdgeKind::Supersedes)
        .unwrap();
    for depth in [0, 1, delta::MAX_DEPTH] {
        let snapshot = if depth == 0 {
            graph.snapshot()
        } else {
            graph.changes_since(&base).unwrap()
        };
        let old = Stored {
            graph: snapshot,
            lock: Some(lock.clone()),
            parent: Some(5),
            timestamp: 14,
        };
        let mut expected = if depth == 0 { vec![2] } else { vec![3, depth] };
        expected.extend(postcard::to_stdvec(&old).unwrap());
        if depth != 0 {
            let digest = blake3::hash(&expected);
            expected.extend_from_slice(digest.as_bytes());
        }
        let write = Stored {
            graph: if depth == 0 {
                WriteGraph::Snapshot(graph.snapshot())
            } else {
                WriteGraph::Delta(graph.borrow_changes_since(&base).unwrap())
            },
            lock: Some(lock.clone()),
            parent: Some(5),
            timestamp: 14,
        };
        assert_eq!(delta::encode(&write, depth).unwrap(), expected);
    }
}

#[test]
fn conversion_preserves_branches_and_paid_cache_without_claiming_the_producer() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("old");
    let new = dir.path().join("new");
    let key = cache_key("pinned", b"question");
    let (mut graph, lock) = sample(false);
    let store = Store::open(&old).unwrap();
    store.cache_put(&key, b"paid").unwrap();
    for t in 1..=33 {
        graph
            .insert_fact(format!("field {t}"), "user", t, 1.)
            .unwrap();
        store.commit_tracked(&mut graph, Some(&lock), t).unwrap();
    }
    store.rollback(2).unwrap();
    store.commit_generation(&graph, Some(&lock), 34).unwrap();
    store.rollback(32).unwrap();
    drop(store);
    let original = std::fs::read(&old).unwrap();
    Store::convert(&old, &new).unwrap();
    assert_eq!(std::fs::read(&old).unwrap(), original);
    let history = Store::inspect_strict(&new).unwrap();
    assert_eq!(history.len(), 34);
    assert!(history.iter().all(|row| row.2));
    let bytes = std::fs::read(&new).unwrap();
    assert!(Store::convert(&old, &new).is_err());
    assert_eq!(std::fs::read(&new).unwrap(), bytes);
    assert!(Store::open(&new).is_err());
    assert!(Store::open_strict(&old).is_err());
    assert_eq!(std::fs::read(&old).unwrap(), original);
    let imported = Store::open_strict(&new).unwrap();
    let prior = Store::open(&old).unwrap();
    assert_eq!(imported.head_generation().unwrap(), Some(32));
    assert_eq!(imported.cache_get(&key).unwrap().unwrap(), b"paid");
    for id in 1..=34 {
        let a = imported.generation(id).unwrap();
        let b = prior.generation(id).unwrap();
        assert_eq!(a.graph.snapshot(), b.graph.snapshot());
        assert_eq!(
            (a.lock, a.parent, a.timestamp),
            (b.lock, b.parent, b.timestamp)
        );
        let meta = imported.revision(id).unwrap();
        assert!(meta.imported && meta.definitions.is_empty());
    }
}

#[test]
fn strict_writes_abort_and_keep_the_selected_branch() {
    use elench_core::derivation::{
        Build, BuildRecord, Decision, InputRef, Observed, ReadKind, SpecId, Value,
    };
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("strict");
    let store = Store::open_strict(&file).unwrap();
    let mut graph = EvidenceGraph::new();
    let node = graph.insert_fact("x", "source", 1, 1.).unwrap();
    let mut row = BuildRecord {
        build: Build {
            spec: SpecId::from_bytes([7; 32]),
            output: Value::Text("bill".into()),
            arguments: Value::Null,
            inputs: vec![InputRef {
                key: Value::Text("price".into()),
                kind: ReadKind::Field,
                value: Some(Value::I64(100).id().unwrap()),
                position: None,
                observed: Observed::Node(node),
                origin: "field".into(),
            }],
        },
        value: Value::I64(200).id().unwrap(),
        decision: Decision::Executed,
        receipts: vec![],
    };
    let mut change = Journal::new(None);
    let first = change.record("bill".into(), &row).unwrap();
    store
        .commit_recorded(&mut graph, 1, |_| None, &change)
        .unwrap();
    assert!(matches!(
        store.commit_recorded(&mut graph, 2, |_| None, &change),
        Err(StoreError::StaleRevision)
    ));
    row.value = Value::I64(300).id().unwrap();
    let mut conflict = Journal::new(Some(1));
    let failed = conflict.record("bill".into(), &row).unwrap();
    assert!(matches!(
        store.commit_recorded(&mut graph, 2, |_| None, &conflict),
        Err(StoreError::ConflictingBuild)
    ));
    assert_eq!(store.head_generation().unwrap(), Some(1));
    assert!(store.object("record", failed.as_bytes()).is_err());
    row.build.spec = SpecId::from_bytes([9; 32]);
    let mut next = Journal::new(Some(1));
    let second = next.record("bill".into(), &row).unwrap();
    store
        .commit_recorded(&mut graph, 2, |_| None, &next)
        .unwrap();
    let pinned = store.record_reader(2).unwrap();
    store.rollback(1).unwrap();
    assert_eq!(pinned.get("bill").unwrap(), Some(second));
    assert_eq!(pinned.get("missing").unwrap(), None);
    drop(pinned);
    for i in 3..=36 {
        store.commit_tracked(&mut graph, None, i).unwrap();
    }
    drop(store);
    let reopened = Store::open_strict(&file).unwrap();
    assert_eq!(reopened.record_id(36, "bill").unwrap(), Some(first));
    assert_eq!(reopened.record_id(2, "bill").unwrap(), Some(second));
    reopened.object("record", first.as_bytes()).unwrap();
    let tx = reopened.db.begin_write().unwrap();
    tx.open_table(GENERATIONS)
        .unwrap()
        .insert(36, &[4u8, 0][..])
        .unwrap();
    tx.commit().unwrap();
    assert!(matches!(
        reopened.generation(36),
        Err(StoreError::Integrity)
    ));
}

#[test]
fn strict_header_blocks_old_readers_and_keeps_preview_files_readable() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("strict");
    let store = Store::open_strict(&file).unwrap();
    let (graph, lock) = sample(false);
    store.commit_generation(&graph, Some(&lock), 42).unwrap();
    assert!(matches!(Store::open_strict(&file),Err(e) if e.is_locked()));
    drop(store);
    let original = std::fs::read(&file).unwrap();
    assert!(original.starts_with(b"ELENCH-STRICT-01"));
    assert!(Database::create(&file).is_err());
    assert_eq!(std::fs::read(&file).unwrap(), original);
    let expected = Store::inspect_strict(&file).unwrap();
    let prior = dir.path().join("preview");
    std::fs::write(&prior, &original[4096..]).unwrap();
    assert_eq!(Store::inspect_strict(&prior).unwrap(), expected);
    assert_eq!(
        Store::open_strict(&prior)
            .unwrap()
            .generation(1)
            .unwrap()
            .graph
            .snapshot(),
        graph.snapshot()
    );
    for n in [1, 16, 4095, 4096] {
        let path = dir.path().join(format!("partial-{n}"));
        std::fs::write(&path, &original[..n]).unwrap();
        assert!(Store::open_strict(&path).is_err());
        assert_eq!(std::fs::read(path).unwrap(), original[..n]);
    }
}

const INTERRUPT: &str = "ELENCH_STORE_TEST_EXIT_AT";

pub(crate) fn interrupt(point: &str) {
    if std::env::var(INTERRUPT).as_deref() == Ok(point) {
        // The child exits without unwinding, closing the store or deleting staging files.
        std::process::exit(73);
    }
}

#[test]
fn interrupted_publication() {
    let id = "a".repeat(64);
    let data = b"synthetic";
    let digest = bundle::digest(data);
    let objects = std::collections::BTreeMap::from([(digest.clone(), data.to_vec())]);
    if let Ok(point) = std::env::var(INTERRUPT) {
        let (operation, _) = point.split_once('-').unwrap();
        match operation {
            "rename" => {
                bundle::publish_packed(Path::new("published"), b"manifest", &objects).unwrap()
            }
            "conversion" => Store::convert("legacy", "published").unwrap(),
            _ => {
                let db = Store::open_strict("db").unwrap();
                match operation {
                    "generation" => {
                        db.commit_generation(&sample(false).0, None, 2).unwrap();
                    }
                    "rollback" => db.rollback(1).unwrap(),
                    "archive" => {
                        db.lock_archive()
                            .unwrap()
                            .put(&id, b"manifest", &objects)
                            .unwrap();
                    }
                    "selection" => {
                        let mut writer = db.lock_archive().unwrap().selection_writer().unwrap();
                        writer.page(&digest, data).unwrap();
                        writer.commit(&id, b"manifest").unwrap();
                    }
                    _ => unreachable!(),
                }
            }
        }
        panic!("the requested interruption did not occur");
    }
    for op in [
        "generation",
        "rollback",
        "archive",
        "selection",
        "rename",
        "conversion",
    ] {
        for after in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path().join("db");
            let published = temp.path().join("published");
            let legacy = temp.path().join("legacy");
            let (graph, lock) = sample(false);
            let store = Store::open_strict(&path).unwrap();
            store.commit_generation(&graph, Some(&lock), 1).unwrap();
            if op == "rollback" {
                store.commit_generation(&graph, None, 2).unwrap();
            }
            drop(store);
            Store::open(&legacy)
                .unwrap()
                .commit_generation(&graph, Some(&lock), 1)
                .unwrap();
            let original = std::fs::read(&legacy).unwrap();
            let point = format!("{op}-{}", if after { "after" } else { "before" });
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "tests::interrupted_publication"])
                .current_dir(temp.path())
                .env(INTERRUPT, &point)
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap();
            assert_eq!(status.code(), Some(73), "{point}");
            assert_eq!(std::fs::read(legacy).unwrap(), original);
            let db = Store::open_strict(&path).unwrap();
            let second = (op == "generation" && after) || (op == "rollback" && !after);
            assert_eq!(
                db.head_generation().unwrap(),
                Some(if second { 2 } else { 1 }),
                "{point}"
            );
            let current = db
                .generation(db.head_generation().unwrap().unwrap())
                .unwrap();
            assert_eq!(current.graph.snapshot(), graph.snapshot());
            assert_eq!(current.lock.is_none(), second);
            match op {
                "archive" | "selection" => {
                    let archive = db.lock_archive().unwrap();
                    if after {
                        assert_eq!(archive.manifest(&id).unwrap(), b"manifest");
                        assert_eq!(
                            archive
                                .objects(std::iter::once((digest.as_str(), data.len())))
                                .unwrap(),
                            objects
                        );
                    } else {
                        assert!(archive.manifest(&id).is_err());
                        assert!(
                            archive
                                .objects(std::iter::once((digest.as_str(), data.len())))
                                .is_err()
                        );
                    }
                }
                "conversion" if after => {
                    assert_eq!(Store::inspect_strict(&published).unwrap().len(), 1)
                }
                "rename" if after => {
                    let (mut reader, manifest) = bundle::Reader::open(&published).unwrap();
                    assert_eq!(manifest, b"manifest");
                    assert_eq!(reader.object(&digest, data.len()).unwrap(), data);
                    reader.finish().unwrap();
                }
                _ => assert!(!published.exists()),
            }
        }
    }
}
