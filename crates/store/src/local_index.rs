//! A disposable, generation-specific read index. Each layer has a small
//! directory and sorted pages. Only a matching page needs to be decoded.

use elench_core::Node;
use redb::{ReadableDatabase, ReadableTable, TableDefinition, WriteTransaction};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

use super::{Store, StoreError, delta, lift};

type Digest = [u8; 32];
type Row<'a> = (Digest, &'a [u8]);
pub(super) type Project = fn(&Node) -> Option<(&[u8], &[u8])>;
const PAGES: TableDefinition<(u64, u64), &[u8]> = TableDefinition::new("local_values_v1");
const PAGE: usize = 128;

#[derive(Serialize, Deserialize)]
pub(super) struct Directory {
    pub(super) generation: u64,
    parent: Option<u64>,
    // Each entry contains the last key and the digest of one page.
    pages: Vec<(Digest, Digest)>,
}

/// The directories of the current local generation and its base layers.
pub struct LocalIndex(pub(super) Vec<Arc<Directory>>);

/// A missing key differs from an unavailable or damaged page.
pub enum IndexedValue {
    Missing,
    Value(Vec<u8>),
    Unavailable,
}

pub(super) fn init(tx: &WriteTransaction) -> Result<(), StoreError> {
    lift(tx.open_table(PAGES))?;
    Ok(())
}

fn digest(bytes: &[u8]) -> Digest {
    *blake3::hash(bytes).as_bytes()
}

fn directory(bytes: &[u8], id: u64) -> Option<Directory> {
    let (body, checksum) = bytes.split_at(bytes.len().checked_sub(32)?);
    if digest(body) != checksum {
        return None;
    }
    let dir: Directory = postcard::from_bytes(body).ok()?;
    (dir.generation == id && dir.parent.is_none_or(|p| p < id)).then_some(dir)
}

pub(super) fn available(tx: &WriteTransaction, id: u64) -> Result<bool, StoreError> {
    let table = lift(tx.open_table(PAGES))?;
    let exists = lift(table.get((id, 0)))?.is_some();
    Ok(exists)
}

pub(super) fn write<'a>(
    tx: &WriteTransaction,
    generation: u64,
    parent: Option<u64>,
    nodes: impl Iterator<Item = &'a Node>,
    project: Project,
) -> Result<Option<Directory>, StoreError> {
    let mut table = lift(tx.open_table(PAGES))?;
    let mut rows = Vec::new();
    for node in nodes {
        let Some((key, value)) = project(node) else {
            return Ok(None);
        };
        rows.push((digest(key), value));
    }
    rows.sort_unstable_by_key(|r| r.0);
    if rows.windows(2).any(|p| p[0].0 == p[1].0) {
        return Ok(None);
    }
    let mut dir = Directory {
        generation,
        parent,
        pages: Vec::with_capacity(rows.len().div_ceil(PAGE)),
    };
    for (i, chunk) in rows.chunks(PAGE).enumerate() {
        let bytes = postcard::to_stdvec(chunk).map_err(StoreError::Encode)?;
        dir.pages.push((chunk.last().unwrap().0, digest(&bytes)));
        lift(table.insert((generation, i as u64 + 1), bytes.as_slice()))?;
    }
    let mut header = postcard::to_stdvec(&dir).map_err(StoreError::Encode)?;
    let checksum = digest(&header);
    header.extend_from_slice(&checksum);
    lift(table.insert((generation, 0), header.as_slice()))?;
    Ok(Some(dir))
}

impl Store {
    /// Load only the directories. A missing index permits normal graph recovery.
    pub fn local_index(&self, mut id: u64) -> Result<Option<LocalIndex>, StoreError> {
        let read = lift(self.db.begin_read())?;
        let table = lift(read.open_table(PAGES))?;
        let mut layers = Vec::new();
        for _ in 0..=delta::MAX_DEPTH {
            let Some(dir) = lift(table.get((id, 0)))?.and_then(|v| directory(v.value(), id)) else {
                return Ok(None);
            };
            let parent = dir.parent;
            layers.push(Arc::new(dir));
            let Some(p) = parent else {
                return Ok(Some(LocalIndex(layers)));
            };
            id = p;
        }
        Ok(None)
    }

    /// Check the page before returning an indexed value.
    pub fn indexed_value(
        &self,
        index: &LocalIndex,
        key: &[u8],
    ) -> Result<IndexedValue, StoreError> {
        let hash = digest(key);
        let read = lift(self.db.begin_read())?;
        let table = lift(read.open_table(PAGES))?;
        for dir in &index.0 {
            let i = dir.pages.partition_point(|(end, _)| *end < hash);
            let Some((_, checksum)) = dir.pages.get(i) else {
                continue;
            };
            let Some(value) = lift(table.get((dir.generation, i as u64 + 1)))? else {
                return Ok(IndexedValue::Unavailable);
            };
            let bytes = value.value();
            if digest(bytes) != *checksum {
                return Ok(IndexedValue::Unavailable);
            }
            let Ok(rows) = postcard::from_bytes::<Vec<Row<'_>>>(bytes) else {
                return Ok(IndexedValue::Unavailable);
            };
            if let Ok(pos) = rows.binary_search_by_key(&hash, |r| r.0) {
                return Ok(IndexedValue::Value(rows[pos].1.to_vec()));
            }
        }
        Ok(IndexedValue::Missing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use elench_core::EvidenceGraph;

    #[test]
    fn bad_page_and_directory_never_supply_a_value() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("test")).unwrap();
        let mut graph = EvidenceGraph::new();
        graph.insert_fact("data", "source", 1, 1.0).unwrap();
        let id = store
            .commit_indexed(&mut graph, 1, |node| Some((b"key", node.text.as_bytes())))
            .unwrap();
        let index = store.local_index(id).unwrap().unwrap();
        assert!(
            matches!(store.indexed_value(&index,b"key").unwrap(),IndexedValue::Value(bytes) if bytes==b"data")
        );
        let corrupt = |number| {
            let write = store.db.begin_write().unwrap();
            write
                .open_table(PAGES)
                .unwrap()
                .insert((id, number), &b"damaged"[..])
                .unwrap();
            write.commit().unwrap();
        };
        corrupt(1);
        assert!(matches!(
            store.indexed_value(&index, b"key").unwrap(),
            IndexedValue::Unavailable
        ));
        corrupt(0);
        assert!(store.local_index(id).unwrap().is_none());
        assert_eq!(
            store.generation(id).unwrap().graph.snapshot(),
            graph.snapshot()
        );
    }
}
