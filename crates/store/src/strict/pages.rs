//! Sorted output mappings. A layer holds the last key and digest for
//! each page. Each pinned reader verifies pages on demand.

use super::{Digest, Journal, OUTPUTS, Result, StoreError, lift};
use elench_core::derivation::RecordId;
use redb::{
    ReadOnlyTable, ReadTransaction, ReadableTable, ReadableTableMetadata, TableDefinition,
    WriteTransaction,
};
use std::{collections::BTreeMap, sync::Mutex};

const PAGE: usize = 256;
const PAGES: TableDefinition<(u64, u64), &[u8]> = TableDefinition::new("strict_output_pages");
pub(super) type Directory = Vec<(String, Digest)>;
type Rows = Vec<(String, Digest)>;

pub(super) fn init(tx: &WriteTransaction) -> Result<()> {
    lift(tx.open_table(PAGES))?;
    Ok(())
}

fn load(
    table: &impl ReadableTable<(u64, u64), &'static [u8]>,
    generation: u64,
    page: usize,
    dir: &Directory,
) -> Result<Rows> {
    let value = lift(table.get((generation, page as u64)))?.ok_or(StoreError::Integrity)?;
    let bytes = value.value();
    if blake3::hash(bytes).as_bytes() != &dir[page].1 {
        return Err(StoreError::Integrity);
    }
    let rows: Rows = postcard::from_bytes(bytes).map_err(|_| StoreError::Integrity)?;
    if rows.len() > PAGE
        || rows.last().map(|r| &r.0) != Some(&dir[page].0)
        || rows.windows(2).any(|r| r[0].0 >= r[1].0)
    {
        return Err(StoreError::Integrity);
    }
    Ok(rows)
}

pub(super) fn write(
    tx: &WriteTransaction,
    generation: u64,
    base: Vec<(u64, Directory)>,
    journal: &Journal,
) -> Result<Directory> {
    if base.is_empty() && journal.entries.is_empty() {
        return Ok(Vec::new());
    }
    let mut table = lift(tx.open_table(PAGES))?;
    let mut inherited = BTreeMap::new();
    if !base.is_empty() {
        let legacy = lift(tx.open_table(OUTPUTS))?;
        for (id, dir) in base {
            if dir.is_empty() {
                for row in lift(legacy.range((id, "")..(id + 1, "")))? {
                    let (k, v) = lift(row)?;
                    inherited
                        .entry(k.value().1.to_owned())
                        .or_insert(*v.value());
                }
            } else {
                for page in 0..dir.len() {
                    for (name, value) in load(&table, id, page, &dir)? {
                        inherited.entry(name).or_insert(value);
                    }
                }
            }
        }
    }

    let mut dir = Vec::new();
    let mut page = Vec::with_capacity(PAGE);
    let mut flush = |rows: &mut Vec<(&str, &Digest)>| -> Result<()> {
        if let Some((last, _)) = rows.last() {
            let bytes = postcard::to_stdvec(rows).map_err(StoreError::Encode)?;
            lift(table.insert((generation, dir.len() as u64), bytes.as_slice()))?;
            dir.push(((*last).to_owned(), *blake3::hash(&bytes).as_bytes()));
            rows.clear();
        }
        Ok(())
    };
    // A checkpoint carries inherited keys. A delta borrows the journal directly.
    let changes = journal
        .entries
        .iter()
        .map(|(name, entry)| (name.as_str(), entry.record.as_bytes()));
    if inherited.is_empty() {
        for row in changes {
            page.push(row);
            if page.len() == PAGE {
                flush(&mut page)?;
            }
        }
    } else {
        inherited.extend(changes.map(|(key, id)| (key.to_owned(), *id)));
        for (name, id) in &inherited {
            page.push((name.as_str(), id));
            if page.len() == PAGE {
                flush(&mut page)?;
            }
        }
    }
    flush(&mut page)?;
    Ok(dir)
}

struct Index {
    id: u64,
    dir: Directory,
}

const CACHE_LIMIT: usize = 32 * 1024 * 1024;

#[derive(Default)]
struct Cache {
    bytes: usize,
    pages: BTreeMap<(u64, usize), Rows>,
}

fn find(rows: &[(String, Digest)], name: &str) -> Option<RecordId> {
    rows.binary_search_by(|(key, _)| key.as_str().cmp(name))
        .ok()
        .map(|i| RecordId::from_bytes(rows[i].1))
}

pub(super) fn verify(read: &ReadTransaction, id: u64, dir: &Directory) -> Result<()> {
    if !dir.is_empty() {
        let pages = lift(read.open_table(PAGES))?;
        for page in 0..dir.len() {
            load(&pages, id, page, dir)?;
        }
    }
    Ok(())
}

/// Point reads from one branch, with a bounded cache for sequential callers.
pub struct RecordReader {
    cache: Mutex<Cache>,
    layers: Vec<Index>,
    legacy: ReadOnlyTable<(u64, &'static str), &'static Digest>,
    pages: ReadOnlyTable<(u64, u64), &'static [u8]>,
}

impl RecordReader {
    pub(super) fn new(read: &ReadTransaction, base: Vec<(u64, Directory)>) -> Result<Self> {
        let legacy = lift(read.open_table(OUTPUTS))?;
        let has_legacy = !lift(legacy.is_empty())?;
        Ok(Self {
            cache: Mutex::default(),
            layers: base
                .into_iter()
                .filter(|(_, dir)| has_legacy || !dir.is_empty())
                .map(|(id, dir)| Index { id, dir })
                .collect(),
            legacy,
            pages: lift(read.open_table(PAGES))?,
        })
    }

    pub fn get(&self, name: &str) -> Result<Option<RecordId>> {
        for index in &self.layers {
            if index.dir.is_empty() {
                if let Some(row) = lift(self.legacy.get((index.id, name)))? {
                    return Ok(Some(RecordId::from_bytes(*row.value())));
                }
                continue;
            }
            let p = index.dir.partition_point(|(last, _)| last.as_str() < name);
            if p == index.dir.len() {
                continue;
            }
            let mut cache = self.cache.lock().map_err(|_| StoreError::Integrity)?;
            let key = (index.id, p);
            if let Some(rows) = cache.pages.get(&key) {
                if let Some(id) = find(rows, name) {
                    return Ok(Some(id));
                }
                continue;
            }
            let rows = load(&self.pages, index.id, p, &index.dir)?;
            let result = find(&rows, name);
            let size = rows.capacity() * std::mem::size_of::<(String, Digest)>()
                + rows.iter().map(|(key, _)| key.capacity()).sum::<usize>();
            if size <= CACHE_LIMIT {
                if cache.bytes + size > CACHE_LIMIT {
                    cache.pages.clear();
                    cache.bytes = 0;
                }
                cache.bytes += size;
                cache.pages.insert(key, rows);
            }
            if result.is_some() {
                return Ok(result);
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Journal, Store};
    use elench_core::EvidenceGraph;
    use elench_core::derivation::{
        Build, BuildRecord, Decision, InputRef, Observed, ReadKind, RevisionId, SpecId, Value,
    };
    use redb::ReadableDatabase;

    fn records(parent: Option<u64>, count: usize) -> Journal {
        let mut journal = Journal::new(parent);
        for i in 0..count {
            let name = format!("r{i:04}");
            let record = BuildRecord {
                build: Build {
                    spec: SpecId::from_bytes([7; 32]),
                    output: Value::Text(name.clone()),
                    arguments: Value::Null,
                    inputs: vec![InputRef {
                        key: Value::Text("price".into()),
                        kind: ReadKind::Field,
                        value: Some(Value::I64(12).id().unwrap()),
                        position: None,
                        observed: Observed::Revision(RevisionId::from_bytes([2; 32])),
                        origin: "read".into(),
                    }],
                },
                value: Value::I64(12).id().unwrap(),
                decision: Decision::Executed,
                receipts: vec![],
            };
            journal.record(name, &record).unwrap();
        }
        journal
    }

    #[test]
    fn pages_are_verified_on_first_access_and_during_a_full_check() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("graph");
        let store = Store::open_strict(&file).unwrap();
        let mut graph = EvidenceGraph::new();
        let journal = records(None, 2 * PAGE + 1);
        store
            .commit_recorded(&mut graph, 1, |_| None, &journal)
            .unwrap();
        let head = store.revision(1).unwrap();
        let reader = store.record_reader(1).unwrap();
        for i in [0, 255, 256, 511, 512] {
            let key = format!("r{i:04}");
            assert_eq!(reader.get(&key).unwrap(), journal.pending(&key));
        }
        assert_eq!(reader.get("r0513").unwrap(), None);
        drop(reader);
        let tx = store.db.begin_write().unwrap();
        tx.open_table(PAGES)
            .unwrap()
            .insert((1, 1), &[0u8][..])
            .unwrap();
        tx.commit().unwrap();
        assert_eq!(store.revision_header(1).unwrap().id, head.id);
        assert!(matches!(store.revision(1), Err(StoreError::Integrity)));
        let reader = store.record_reader(1).unwrap();
        assert_eq!(reader.get("r0000").unwrap(), journal.pending("r0000"));
        assert!(matches!(reader.get("r0256"), Err(StoreError::Integrity)));
        drop(reader);
        drop(store);
        assert!(matches!(
            Store::inspect_strict(&file),
            Err(StoreError::Integrity)
        ));
    }

    #[test]
    fn legacy_mapping_is_visible_across_a_paged_checkpoint() {
        use super::super::{FENCE, FORMAT, LAYERS};
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_strict(dir.path().join("graph")).unwrap();
        let mut graph = EvidenceGraph::new();
        store.commit_tracked(&mut graph, None, 1).unwrap();
        let old = [8; 32];
        let tx = store.db.begin_write().unwrap();
        // A v4 layer has no directory suffix.
        {
            let mut table = tx.open_table(LAYERS).unwrap();
            let layer = super::super::layer(&table, 1).unwrap();
            let mut raw = postcard::to_stdvec(&layer).unwrap();
            raw.extend_from_slice(blake3::hash(&raw).as_bytes());
            table.insert(1, raw.as_slice()).unwrap();
        }
        tx.open_table(FENCE)
            .unwrap()
            .insert("format", FORMAT)
            .unwrap();
        tx.open_table(OUTPUTS)
            .unwrap()
            .insert((1, "old"), &old)
            .unwrap();
        tx.commit().unwrap();
        let journal = records(Some(1), PAGE + 1);
        store
            .commit_recorded(&mut graph, 2, |_| None, &journal)
            .unwrap();
        for i in 3..=35 {
            store.commit_tracked(&mut graph, None, i).unwrap();
        }
        let reader = store.record_reader(35).unwrap();
        assert!(reader.layers.len() <= 3);
        assert_eq!(reader.get("old").unwrap(), Some(RecordId::from_bytes(old)));
        assert_eq!(reader.get("r0256").unwrap(), journal.pending("r0256"));
        let read = store.db.begin_read().unwrap();
        assert!(
            read.open_table(PAGES)
                .unwrap()
                .get((33, 0))
                .unwrap()
                .is_some()
        );
    }
}
