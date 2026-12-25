use elench_core::EvidenceGraph;
use tempfile::TempDir;

use super::StoreReader;
use crate::Store;

fn graph(texts: &[&str]) -> EvidenceGraph {
    let mut graph = EvidenceGraph::new();
    for text in texts {
        graph.insert_fact(*text, "user", 1, 1.0).unwrap();
    }
    graph
}

fn folder() -> TempDir {
    tempfile::tempdir().unwrap()
}

#[test]
fn a_reader_follows_a_writer_that_shares_the_file() {
    for strict in [false, true] {
        let dir = folder();
        let path = dir.path().join("a.redb");
        let store = Store::open_shared(&path, strict).unwrap();
        assert_eq!(
            StoreReader::open(&path).unwrap().head_generation().unwrap(),
            None
        );

        store.commit_generation(&graph(&["a"]), None, 7).unwrap();
        let reader = StoreReader::open(&path).unwrap();
        // The open reader does not stop the writer.
        store
            .commit_generation(&graph(&["a", "b"]), None, 8)
            .unwrap();
        assert_eq!(reader.head_generation().unwrap(), Some(2));
        assert_eq!(reader.generation_ids().unwrap(), [1, 2]);
        let head = reader.generation(2).unwrap();
        assert_eq!(
            (head.graph.len(), head.parent, head.timestamp),
            (2, Some(1), 8)
        );
    }
}

#[test]
fn a_shared_store_has_one_writer() {
    let dir = folder();
    let path = dir.path().join("a.redb");
    let _store = Store::open_shared(&path, false).unwrap();
    assert!(Store::open_shared(&path, false).is_err_and(|error| error.is_locked()));
    assert!(Store::open(&path).is_err_and(|error| error.is_locked()));
}

#[test]
fn a_store_that_is_not_shared_is_locked() {
    let dir = folder();
    let path = dir.path().join("a.redb");
    let store = Store::open(&path).unwrap();
    store.commit_generation(&graph(&["a"]), None, 1).unwrap();
    assert!(StoreReader::open(&path).is_err_and(|error| error.is_locked()));
    drop(store);
    assert_eq!(
        StoreReader::open(&path).unwrap().head_generation().unwrap(),
        Some(1)
    );
}

#[test]
fn a_file_of_a_killed_process_is_read_and_not_changed() {
    for strict in [false, true] {
        let dir = folder();
        let path = dir.path().join("a.redb");
        let store = Store::open_shared(&path, strict).unwrap();
        store.commit_generation(&graph(&["a"]), None, 1).unwrap();
        // The file of an open store is the file that a kill leaves.
        let left = dir.path().join("left.redb");
        std::fs::copy(&path, &left).unwrap();
        let bytes = std::fs::read(&left).unwrap();

        let reader = StoreReader::open(&left).unwrap();
        assert!(reader.is_repaired);
        assert_eq!(reader.generation(1).unwrap().graph.len(), 1);
        assert!(std::fs::read(&left).unwrap() == bytes);
        // The next writer repairs the file itself, also while the reader is open.
        let store = Store::open_shared(&left, strict).unwrap();
        assert_eq!(store.head_generation().unwrap(), Some(1));
    }
}

#[test]
fn a_fingerprint_is_different_after_a_restore() {
    let dir = folder();
    let (path, old) = (dir.path().join("a.redb"), dir.path().join("old.redb"));
    let write = |text: &str| {
        let store = Store::open_shared(&path, false).unwrap();
        store
            .commit_generation(&graph(&["a", text]), None, 2)
            .unwrap();
    };
    write("b");
    std::fs::copy(&path, &old).unwrap();
    let print = |id| StoreReader::open(&path).unwrap().fingerprint(id).unwrap();
    write("c");
    let (first, second) = (print(1), print(2));
    std::fs::copy(&old, &path).unwrap();
    write("d");
    assert_eq!(print(1), first);
    assert_ne!(print(2), second);
}

#[test]
fn a_program_that_does_not_share_waits_for_a_reader() {
    let dir = folder();
    let path = dir.path().join("a.redb");
    drop(Store::open(&path).unwrap());
    let reader = StoreReader::open(&path).unwrap();
    std::thread::scope(|scope| {
        let opened = scope.spawn(|| Store::open(&path).is_ok());
        std::thread::sleep(std::time::Duration::from_millis(200));
        drop(reader);
        assert!(opened.join().unwrap());
    });
}

#[test]
fn a_file_that_is_not_a_store_is_an_error() {
    let dir = folder();
    let path = dir.path().join("a.redb");
    assert!(StoreReader::open(&path).is_err());
    std::fs::write(&path, "not a store").unwrap();
    assert!(StoreReader::open(&path).is_err());
    std::fs::write(&path, "").unwrap();
    assert!(StoreReader::open(&path).is_err());
    assert_eq!(std::fs::read(&path).unwrap().len(), 0);
}
