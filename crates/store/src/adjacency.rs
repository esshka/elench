//! Optional forward and reverse links for local keys. Reverse links are
//! candidates. A newer manifest can remove a link without changing the input.

use super::{Store, StoreError, delta, lift, local_index::Project};
use elench_core::{EdgeKind, EvidenceGraph, GraphBase, NodeId, NodeKind};
use redb::{ReadableDatabase, ReadableTable, TableDefinition, WriteTransaction};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

type Digest = [u8; 32];
const PAGES: TableDefinition<(u64, u64), &[u8]> = TableDefinition::new("local_links_v1");
const PAGE: usize = 128;

#[derive(Serialize, Deserialize)]
struct Directory {
    generation: u64,
    parent: Option<u64>,
    depth: u8,
    pending: bool,
    pages: Vec<(Digest, Digest)>,
}

/// The directories of one immutable branch, newest first.
pub struct AdjacencyIndex(Vec<Directory>);

/// Metadata for one local key. Input keys follow the order of their node IDs.
#[derive(Serialize, Deserialize)]
pub struct Adjacency {
    pub timestamp: i64,
    pub previous: Option<NodeId>,
    pub inputs: Vec<Vec<u8>>,
}

impl AdjacencyIndex {
    /// A patch needs a clean base and room for one more delta.
    #[must_use]
    pub fn can_patch(&self) -> bool {
        !self.0[0].pending && self.0[0].depth < delta::MAX_DEPTH
    }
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
    Ok(lift(table.get((id, 0)))?.is_some())
}

// The tag sorts the forward record before any reverse links. A large
// fan-out spans pages. An update never copies all users of a shared field.
type Row<'a> = (Digest, bool, &'a [u8]);

pub(super) fn write(
    tx: &WriteTransaction,
    generation: u64,
    depth: u8,
    parent: Option<u64>,
    graph: &EvidenceGraph,
    base: Option<&GraphBase>,
    project: Project,
) -> Result<(), StoreError> {
    let mut forward = Vec::new();
    let mut rows: Vec<Row<'_>> = Vec::new();
    for (_, node, links) in graph.current_adjacency_since(base) {
        let Some((key, _)) = project(node) else {
            return Ok(());
        };
        let timestamp = match node.kind {
            NodeKind::SourceFact { timestamp, .. } | NodeKind::DerivedMemory { timestamp, .. } => {
                timestamp
            }
            NodeKind::Rule { .. } => return Ok(()),
        };
        let mut previous = None;
        let mut inputs = Vec::new();
        for (kind, id, target) in links {
            match kind {
                EdgeKind::DependsOn => {
                    let Some((input, _)) = project(target) else {
                        return Ok(());
                    };
                    inputs.push((id, input));
                    rows.push((digest(input), true, key));
                }
                EdgeKind::Supersedes if previous.is_none() => previous = Some(id),
                _ => return Ok(()),
            }
        }
        inputs.sort_unstable_by_key(|p| p.0);
        let keys: Vec<_> = inputs.into_iter().map(|p| p.1).collect();
        let bytes =
            postcard::to_stdvec(&(timestamp, previous, keys)).map_err(StoreError::Encode)?;
        forward.push((digest(key), bytes));
    }
    rows.extend(
        forward
            .iter()
            .map(|(key, data)| (*key, false, data.as_slice())),
    );
    rows.sort_unstable();
    if rows
        .windows(2)
        .any(|pair| !pair[1].1 && pair[0].0 == pair[1].0)
    {
        return Ok(());
    }
    let mut dir = Directory {
        generation,
        parent,
        depth,
        pending: graph.has_pending_outputs(),
        pages: Vec::with_capacity(rows.len().div_ceil(PAGE)),
    };
    let mut table = lift(tx.open_table(PAGES))?;
    for (i, chunk) in rows.chunks(PAGE).enumerate() {
        let bytes = postcard::to_stdvec(chunk).map_err(StoreError::Encode)?;
        dir.pages.push((chunk.last().unwrap().0, digest(&bytes)));
        lift(table.insert((generation, i as u64 + 1), bytes.as_slice()))?;
    }
    let mut header = postcard::to_stdvec(&dir).map_err(StoreError::Encode)?;
    let checksum = digest(&header);
    header.extend_from_slice(&checksum);
    lift(table.insert((generation, 0), header.as_slice()))?;
    Ok(())
}

impl Store {
    /// Read the directories on first use. Missing or damaged data requires recovery.
    pub fn adjacency_index(&self, mut id: u64) -> Result<Option<AdjacencyIndex>, StoreError> {
        let read = lift(self.db.begin_read())?;
        let table = lift(read.open_table(PAGES))?;
        let mut layers = Vec::new();
        for _ in 0..=delta::MAX_DEPTH {
            let Some(dir) = lift(table.get((id, 0)))?.and_then(|v| directory(v.value(), id)) else {
                return Ok(None);
            };
            let parent = dir.parent;
            layers.push(dir);
            let Some(p) = parent else {
                return Ok(Some(AdjacencyIndex(layers)));
            };
            id = p;
        }
        Ok(None)
    }

    /// Return the latest manifest. A missing record or page requires recovery.
    pub fn adjacency(
        &self,
        index: &AdjacencyIndex,
        key: &[u8],
    ) -> Result<Option<Adjacency>, StoreError> {
        let mut result = None;
        self.visit_links(index, key, |reverse, bytes| {
            if reverse {
                return true;
            }
            result = postcard::from_bytes(bytes).ok();
            false
        })?;
        Ok(result)
    }

    /// Collect possible readers. Check each current manifest before use.
    /// Return None on damage or when the result exceeds the limit.
    pub fn reader_candidates(
        &self,
        index: &AdjacencyIndex,
        key: &[u8],
        limit: usize,
    ) -> Result<Option<BTreeSet<Vec<u8>>>, StoreError> {
        let mut keys = BTreeSet::new();
        let complete = self.visit_links(index, key, |reverse, bytes| {
            if reverse {
                keys.insert(bytes.to_vec());
            }
            keys.len() <= limit
        })?;
        Ok(complete.then_some(keys))
    }

    fn visit_links(
        &self,
        index: &AdjacencyIndex,
        key: &[u8],
        mut visit: impl FnMut(bool, &[u8]) -> bool,
    ) -> Result<bool, StoreError> {
        let hash = digest(key);
        let read = lift(self.db.begin_read())?;
        let table = lift(read.open_table(PAGES))?;
        for dir in &index.0 {
            let start = dir.pages.partition_point(|(end, _)| *end < hash);
            for (i, (end, checksum)) in dir.pages.iter().enumerate().skip(start) {
                let Some(value) = lift(table.get((dir.generation, i as u64 + 1)))? else {
                    return Ok(false);
                };
                let bytes = value.value();
                if digest(bytes) != *checksum {
                    return Ok(false);
                }
                let Ok(rows) = postcard::from_bytes::<Vec<Row<'_>>>(bytes) else {
                    return Ok(false);
                };
                for (id, reverse, data) in rows {
                    if id == hash && !visit(reverse, data) {
                        return Ok(false);
                    }
                }
                if *end > hash {
                    break;
                }
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use elench_core::Node;

    fn project(node: &Node) -> Option<(&[u8], &[u8])> {
        (!node.text.is_empty()).then_some((node.text.as_bytes(), b""))
    }

    #[test]
    fn readers_span_pages_and_newer_manifests_override_old_links() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(folder.path().join("links")).unwrap();
        let mut graph = EvidenceGraph::new();
        let a = graph.insert_fact("a", "s", 1, 1.0).unwrap();
        let b = graph.insert_fact("b", "s", 1, 1.0).unwrap();
        let mut outputs = Vec::new();
        for i in 0..300 {
            outputs.push(graph.insert_derived(format!("out{i}"), 1, &[a]).unwrap());
        }
        let first = store.commit_indexed(&mut graph, 1, project).unwrap();
        graph.replace_manifest(outputs[0], &[b]).unwrap();
        let second = store.commit_indexed(&mut graph, 2, project).unwrap();
        let index = store.adjacency_index(second).unwrap().unwrap();
        assert!(index.can_patch());
        assert_eq!(
            store
                .reader_candidates(&index, b"a", 300)
                .unwrap()
                .unwrap()
                .len(),
            300
        );
        assert!(
            store
                .reader_candidates(&index, b"a", 299)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            store.adjacency(&index, b"out0").unwrap().unwrap().inputs,
            [b"b"]
        );
        let old = store.adjacency_index(first).unwrap().unwrap();
        assert_eq!(
            store.adjacency(&old, b"out0").unwrap().unwrap().inputs,
            [b"a"]
        );
        let write = store.db.begin_write().unwrap();
        lift(write.open_table(PAGES))
            .unwrap()
            .insert((second, 1), &b"bad"[..])
            .unwrap();
        write.commit().unwrap();
        assert!(store.adjacency(&index, b"out0").unwrap().is_none());
        assert!(
            store
                .reader_candidates(&index, b"b", 300)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            store.generation(second).unwrap().graph.snapshot(),
            graph.snapshot()
        );
    }
}
