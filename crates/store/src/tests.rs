use std::collections::BTreeSet;

use elench_core::{EdgeKind, NodeId, RewardEstimator};
use tempfile::TempDir;

use super::*;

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

    assert_eq!(bytes[0], FORMAT_VERSION);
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
