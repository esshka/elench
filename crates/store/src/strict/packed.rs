//! Append canonical objects to compressed blocks. The two-byte digest
//! prefix selects an address bucket. A commit rewrites each touched
//! bucket once and checks all prior deterministic values in that bucket.

use super::{Digest, RESULTS, Result, StoreError, lift};
use redb::{
    ReadTransaction, ReadableTable, ReadableTableMetadata, TableDefinition, WriteTransaction,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Read, Seek, Write};
use std::sync::Mutex;

const PAGE: usize = 64 * 1024;
const MEMORY: usize = 8 * 1024 * 1024;
const BLOCKS: TableDefinition<(u64, u64), &[u8]> = TableDefinition::new("strict_blocks_v5");
const INDEX: TableDefinition<u16, &[u8]> = TableDefinition::new("strict_addresses_v5");

#[derive(Clone, Copy, Serialize, Deserialize)]
pub(super) struct Span {
    start: u64,
    len: u32,
}

#[derive(Serialize, Deserialize)]
struct Address {
    generation: u64,
    span: Span,
    // Only a build has an expected output. Compare it before publishing.
    value: Option<Digest>,
}

type Bucket = BTreeMap<Digest, Address>;

fn bucket(key: &Digest) -> u16 {
    u16::from_be_bytes([key[0], key[1]])
}

fn decode(bytes: &[u8]) -> Result<Bucket> {
    let (digest, raw) = bytes.split_at_checked(32).ok_or(StoreError::Integrity)?;
    if blake3::hash(raw).as_bytes() != digest {
        return Err(StoreError::Integrity);
    }
    postcard::from_bytes(raw).map_err(|_| StoreError::Integrity)
}

pub(super) fn init(tx: &WriteTransaction) -> Result<()> {
    lift(tx.open_table(BLOCKS))?;
    lift(tx.open_table(INDEX))?;
    Ok(())
}

/// Bound the staged payload. The sorted output map retains spans only.
/// The anonymous spill file disappears on abort or after the commit.
pub(super) struct Blocks {
    pending: Vec<u8>,
    sizes: Vec<usize>,
    spool: Mutex<tempfile::SpooledTempFile>,
}

impl Default for Blocks {
    fn default() -> Self {
        Self {
            pending: Vec::new(),
            sizes: Vec::new(),
            spool: Mutex::new(tempfile::spooled_tempfile(MEMORY)),
        }
    }
}

impl Blocks {
    pub(super) fn append(&mut self, mut bytes: &[u8]) -> Result<Span> {
        let start = (self.sizes.len() as u64)
            .checked_mul(PAGE as u64)
            .and_then(|n| n.checked_add(self.pending.len() as u64))
            .ok_or(StoreError::Integrity)?;
        let span = Span {
            start,
            len: u32::try_from(bytes.len()).map_err(|_| StoreError::Integrity)?,
        };
        while !bytes.is_empty() {
            let n = bytes.len().min(PAGE - self.pending.len());
            self.pending.extend_from_slice(&bytes[..n]);
            bytes = &bytes[n..];
            if self.pending.len() == PAGE {
                let compressed = lz4_flex::block::compress(&self.pending);
                let spool = self.spool.get_mut().map_err(|_| StoreError::Integrity)?;
                spool.seek(std::io::SeekFrom::End(0))?;
                spool.write_all(&compressed)?;
                self.sizes.push(compressed.len());
                self.pending.clear();
            }
        }
        Ok(span)
    }

    fn save(&self, tx: &WriteTransaction, id: u64) -> Result<()> {
        let mut blocks = lift(tx.open_table(BLOCKS))?;
        let mut spool = self.spool.lock().map_err(|_| StoreError::Integrity)?;
        spool.rewind()?;
        let mut compressed = Vec::new();
        for (index, &size) in self.sizes.iter().enumerate() {
            compressed.resize(size, 0);
            spool.read_exact(&mut compressed)?;
            lift(blocks.insert((id, index as u64), compressed.as_slice()))?;
        }
        if !self.pending.is_empty() {
            let last = lz4_flex::block::compress(&self.pending);
            lift(blocks.insert((id, self.sizes.len() as u64), last.as_slice()))?;
        }
        Ok(())
    }
}

pub(super) fn write(
    tx: &WriteTransaction,
    generation: u64,
    journal: &super::Journal,
) -> Result<()> {
    if journal.entries.is_empty() {
        return Ok(());
    }
    let old = lift(tx.open_table(RESULTS))?;
    let has_legacy = !lift(old.is_empty())?;
    let mut index = lift(tx.open_table(INDEX))?;
    let mut updates = Vec::with_capacity(2 * journal.entries.len());
    for entry in journal.entries.values() {
        if has_legacy
            && let Some(prior) = lift(old.get(&entry.key))?
            && prior.value() != &entry.value
        {
            return Err(StoreError::ConflictingBuild);
        }
        updates.push((&entry.key, entry.build, Some(&entry.value)));
        updates.push((entry.record.as_bytes(), entry.body, None));
    }
    updates.sort_unstable_by_key(|(key, _, _)| bucket(key));
    for group in updates.chunk_by(|a, b| bucket(a.0) == bucket(b.0)) {
        let slot = bucket(group[0].0);
        let mut entries = lift(index.get(slot))?
            .map(|v| decode(v.value()))
            .transpose()?
            .unwrap_or_default();
        for &(key, span, value) in group {
            let current = entries.entry(*key).or_insert_with(|| Address {
                generation,
                span,
                value: value.copied(),
            });
            if current.value.as_ref() != value {
                return Err(StoreError::ConflictingBuild);
            }
        }
        let mut bytes = postcard::to_extend(&entries, vec![0; 32]).map_err(StoreError::Encode)?;
        let hash = blake3::hash(&bytes[32..]);
        bytes[..32].copy_from_slice(hash.as_bytes());
        lift(index.insert(slot, bytes.as_slice()))?;
    }
    journal.blocks.save(tx, generation)
}

pub(super) fn read(tx: &ReadTransaction, key: &Digest) -> Result<Vec<u8>> {
    let table = lift(tx.open_table(INDEX))?;
    let row = lift(table.get(bucket(key)))?.ok_or(StoreError::Integrity)?;
    let address = decode(row.value())?
        .remove(key)
        .ok_or(StoreError::Integrity)?;
    let blocks = lift(tx.open_table(BLOCKS))?;
    let mut result = Vec::new();
    let len = address.span.len as usize;
    let mut start = address.span.start;
    let mut scratch = vec![0; PAGE];
    while result.len() < len {
        let block = lift(blocks.get((address.generation, start / PAGE as u64)))?
            .ok_or(StoreError::Integrity)?;
        let size = lz4_flex::block::decompress_into(block.value(), &mut scratch)
            .map_err(|_| StoreError::Integrity)?;
        let offset = usize::try_from(start % PAGE as u64).map_err(|_| StoreError::Integrity)?;
        let n = (len - result.len()).min(PAGE - offset);
        if offset + n > size {
            return Err(StoreError::Integrity);
        }
        result.extend_from_slice(&scratch[offset..offset + n]);
        start = start.checked_add(n as u64).ok_or(StoreError::Integrity)?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Journal, Store};
    use elench_core::derivation::{
        Build, BuildRecord, Decision, InputRef, Observed, ReadKind, RevisionId, SpecId, Value,
    };
    use redb::ReadableDatabase;

    fn fixture() -> BuildRecord {
        BuildRecord {
            build: Build {
                spec: SpecId::from_bytes([3; 32]),
                output: Value::Text("large".into()),
                arguments: Value::Bytes(vec![7; PAGE * 2]),
                inputs: vec![InputRef {
                    key: Value::Text("input".into()),
                    kind: ReadKind::Field,
                    value: None,
                    position: None,
                    observed: Observed::Revision(RevisionId::from_bytes([5; 32])),
                    origin: "test".into(),
                }],
            },
            value: Value::I64(200).id().unwrap(),
            decision: Decision::Executed,
            receipts: vec![],
        }
    }

    #[test]
    fn spilled_blocks_round_trip_and_detect_damage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data");
        let store = Store::open_strict(&path).unwrap();
        let mut journal = Journal::new(None);
        journal.blocks.spool = Mutex::new(tempfile::spooled_tempfile(1));
        let row = fixture();
        let key = row.build.key().unwrap();
        let record = journal.record("large".into(), &row).unwrap();
        assert!(journal.blocks.spool.lock().unwrap().is_rolled());
        let mut graph = elench_core::EvidenceGraph::new();
        store
            .commit_recorded(&mut graph, 1, |_| None, &journal)
            .unwrap();
        drop(store);
        let store = Store::open_strict(&path).unwrap();
        assert_eq!(
            store
                .object("build", key.as_bytes())
                .unwrap()
                .encode()
                .unwrap(),
            row.build.body().unwrap().encode().unwrap()
        );
        assert_eq!(
            store
                .object("record", record.as_bytes())
                .unwrap()
                .encode()
                .unwrap(),
            row.body().unwrap().encode().unwrap()
        );
        assert!(store.object("record", key.as_bytes()).is_err());
        let tx = store.db.begin_write().unwrap();
        tx.open_table(BLOCKS).unwrap().remove((1, 1)).unwrap();
        tx.commit().unwrap();
        assert!(matches!(
            store.object("build", key.as_bytes()),
            Err(StoreError::Integrity)
        ));
        store.object("record", record.as_bytes()).unwrap();
    }

    #[test]
    fn packed_writer_checks_unpacked_builds_before_switching_formats() {
        use super::super::{CHUNKED, FENCE, FORMAT, OBJECTS};
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_strict(dir.path().join("db")).unwrap();
        let row = fixture();
        let encoded = row.encode().unwrap();
        let tx = store.db.begin_write().unwrap();
        tx.open_table(FENCE)
            .unwrap()
            .insert("format", FORMAT)
            .unwrap();
        tx.open_table(RESULTS)
            .unwrap()
            .insert(encoded.key.as_bytes(), row.value.as_bytes())
            .unwrap();
        tx.open_table(OBJECTS)
            .unwrap()
            .insert(encoded.key.as_bytes(), encoded.build.as_slice())
            .unwrap();
        tx.commit().unwrap();
        let mut graph = elench_core::EvidenceGraph::new();
        let mut conflict = Journal::default();
        conflict
            .record(
                "large".into(),
                &BuildRecord {
                    value: Value::Null.id().unwrap(),
                    ..row.clone()
                },
            )
            .unwrap();
        assert!(matches!(
            store.commit_recorded(&mut graph, 1, |_| None, &conflict),
            Err(StoreError::ConflictingBuild)
        ));
        let format = || {
            store
                .db
                .begin_read()
                .unwrap()
                .open_table(FENCE)
                .unwrap()
                .get("format")
                .unwrap()
                .unwrap()
                .value()
        };
        assert_eq!(format(), FORMAT);
        let mut journal = Journal::default();
        journal.record("large".into(), &row).unwrap();
        store
            .commit_recorded(&mut graph, 1, |_| None, &journal)
            .unwrap();
        assert_eq!(format(), CHUNKED);
        store.object("build", encoded.key.as_bytes()).unwrap();
        store.object("record", encoded.id.as_bytes()).unwrap();
    }
}
