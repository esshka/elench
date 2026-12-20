//! Opt-in generation envelope and immutable derivation objects.
//! Graph data, indexes, identities and the head use one redb transaction.

use super::{API_CACHE, GENERATIONS, HEAD, META, Store, StoreError, delta, lift};
use elench_core::derivation::{
    BuildRecord, DerivationSpec, RecordId, Revision, RevisionId, SpecId, Value, ValueId,
};
use redb::{ReadOnlyDatabase, ReadableDatabase, ReadableTable, TableDefinition, WriteTransaction};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

type Result<T> = std::result::Result<T, StoreError>;
type Digest = [u8; 32];
// The 0.2 lazy reader can bypass generation decoding. Fail its table
// type check before it can use an index or publish a different head.
const FENCE: TableDefinition<&str, u8> = TableDefinition::new("meta");
pub(super) const STRICT_META: TableDefinition<&str, u64> = TableDefinition::new("strict_meta_v4");
const LAYERS: TableDefinition<u64, &[u8]> = TableDefinition::new("revisions_v4");
const OBJECTS: TableDefinition<&Digest, &[u8]> = TableDefinition::new("objects_v4");
const OUTPUTS: TableDefinition<(u64, &str), &Digest> = TableDefinition::new("outputs_v4");
const RESULTS: TableDefinition<&Digest, &Digest> = TableDefinition::new("results_v4");
const FORMAT: u8 = 4;

pub(super) fn init(tx: &WriteTransaction) -> Result<()> {
    let mut fence = lift(tx.open_table(FENCE))?;
    let format = lift(fence.get("format"))?.map(|v| v.value());
    match format {
        None => {
            lift(fence.insert("format", FORMAT))?;
        }
        Some(FORMAT) => (),
        _ => return Err(StoreError::Integrity),
    }
    lift(tx.open_table(LAYERS))?;
    lift(tx.open_table(OBJECTS))?;
    lift(tx.open_table(OUTPUTS))?;
    lift(tx.open_table(RESULTS))?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct Layer {
    revision: Digest,
    parent: Option<u64>,
    checkpoint: bool,
    imported: bool,
    definitions: BTreeMap<String, Digest>,
}

impl Layer {
    fn decode(bytes: &[u8]) -> Result<Self> {
        let (raw, hash) = bytes
            .split_at_checked(bytes.len().saturating_sub(32))
            .ok_or(StoreError::Integrity)?;
        if blake3::hash(raw).as_bytes() != hash {
            return Err(StoreError::Integrity);
        }
        postcard::from_bytes(raw).map_err(|_| StoreError::Integrity)
    }
}

struct Entry {
    key: Digest,
    value: Digest,
    record: RecordId,
    body: Vec<u8>,
    build: Vec<u8>,
}

/// Stage a complete set of changes relative to one pinned head.
#[derive(Default)]
pub struct Journal {
    parent: Option<u64>,
    definitions: BTreeMap<String, (SpecId, Vec<u8>)>,
    entries: BTreeMap<String, Entry>,
    imported: bool,
}

impl Journal {
    #[must_use]
    pub fn new(parent: Option<u64>) -> Self {
        Self {
            parent,
            ..Self::default()
        }
    }

    pub(super) fn unverified(parent: Option<u64>) -> Self {
        Self {
            imported: true,
            ..Self::new(parent)
        }
    }

    pub fn define(&mut self, name: String, spec: &DerivationSpec) -> Result<SpecId> {
        let id = spec.id()?;
        self.definitions.insert(name, (id, spec.body().encode()?));
        Ok(id)
    }

    pub fn record(&mut self, name: String, record: &BuildRecord) -> Result<RecordId> {
        let encoded = record.encode()?;
        let id = encoded.id;
        let entry = Entry {
            key: *encoded.key.as_bytes(),
            value: *record.value.as_bytes(),
            record: id,
            body: encoded.record,
            build: encoded.build,
        };
        if self.entries.contains_key(&name) {
            return Err(StoreError::Integrity);
        }
        self.entries.insert(name, entry);
        Ok(id)
    }

    #[must_use]
    pub fn pending(&self, name: &str) -> Option<RecordId> {
        self.entries.get(name).map(|v| v.record)
    }
}

fn layer(table: &impl ReadableTable<u64, &'static [u8]>, id: u64) -> Result<Layer> {
    Layer::decode(lift(table.get(id))?.ok_or(StoreError::Integrity)?.value())
}

fn ancestors(table: &impl ReadableTable<u64, &'static [u8]>, mut id: u64) -> Result<Vec<u64>> {
    let mut result = Vec::new();
    for _ in 0..=delta::MAX_DEPTH {
        let current = layer(table, id)?;
        result.push(id);
        if current.checkpoint {
            return Ok(result);
        }
        id = current
            .parent
            .filter(|p| *p < id)
            .ok_or(StoreError::Integrity)?;
    }
    Err(StoreError::Integrity)
}

pub(super) fn write(
    tx: &WriteTransaction,
    id: u64,
    parent: Option<u64>,
    depth: u8,
    raw: Vec<u8>,
    journal: &Journal,
) -> Result<Vec<u8>> {
    if journal.parent != parent {
        return Err(StoreError::StaleRevision);
    }
    let mut layers = lift(tx.open_table(LAYERS))?;
    let prior = parent.map(|p| layer(&layers, p)).transpose()?;
    let graph_hash = *blake3::hash(&raw).as_bytes();
    let mut revision = Revision {
        parent: prior.as_ref().map(|v| RevisionId::from_bytes(v.revision)),
        ..Revision::default()
    };
    revision
        .sources
        .insert("graph".into(), Some(ValueId::from_bytes(graph_hash)));
    let mut definitions = prior.map(|p| p.definitions).unwrap_or_default();
    let mut objects = lift(tx.open_table(OBJECTS))?;
    let mut results = lift(tx.open_table(RESULTS))?;
    let mut outputs = lift(tx.open_table(OUTPUTS))?;
    if depth == 0
        && let Some(p) = parent
    {
        // Bound point lookups after a checkpoint, including a branch.
        let mut inherited = BTreeMap::new();
        for a in ancestors(&layers, p)? {
            for row in lift(outputs.range((a, "")..(a + 1, "")))? {
                let (k, v) = lift(row)?;
                inherited
                    .entry(k.value().1.to_owned())
                    .or_insert(*v.value());
            }
        }
        for (name, record) in inherited {
            if !journal.entries.contains_key(&name) {
                lift(outputs.insert((id, name.as_str()), &record))?;
            }
        }
    }
    for (name, (spec, body)) in &journal.definitions {
        lift(objects.insert(spec.as_bytes(), body.as_slice()))?;
        revision.definitions.insert(name.clone(), Some(*spec));
        definitions.insert(name.clone(), *spec.as_bytes());
    }
    let mut ordered = Vec::with_capacity(journal.entries.len() * 2);
    for (name, entry) in &journal.entries {
        ordered.push((&entry.key, entry.build.as_slice()));
        ordered.push((entry.record.as_bytes(), entry.body.as_slice()));
        lift(outputs.insert((id, name.as_str()), entry.record.as_bytes()))?;
        revision.records.insert(name.clone(), Some(entry.record));
    }
    ordered.sort_unstable_by_key(|(key, _)| *key);
    for (key, bytes) in ordered {
        lift(objects.insert(key, bytes))?;
    }
    let mut builds: Vec<_> = journal.entries.values().collect();
    builds.sort_unstable_by_key(|e| e.key);
    for entry in builds {
        if let Some(old) = lift(results.insert(&entry.key, &entry.value))?
            && old.value() != &entry.value
        {
            return Err(StoreError::ConflictingBuild);
        }
    }
    let (rid, body) = revision.encode()?;
    lift(objects.insert(rid.as_bytes(), body.as_slice()))?;
    drop(body);
    drop(revision);
    let layer = Layer {
        revision: *rid.as_bytes(),
        parent,
        definitions,
        checkpoint: depth == 0,
        imported: journal.imported,
    };
    let mut data = postcard::to_stdvec(&layer).map_err(StoreError::Encode)?;
    data.extend_from_slice(blake3::hash(&data).as_bytes());
    lift(layers.insert(id, data.as_slice()))?;
    let mut envelope = Vec::with_capacity(raw.len() + 33);
    envelope.push(FORMAT);
    envelope.extend_from_slice(&graph_hash);
    envelope.extend(raw);
    Ok(envelope)
}

pub(super) fn unwrap(bytes: &[u8]) -> Result<&[u8]> {
    if let [FORMAT, rest @ ..] = bytes {
        let (hash, raw) = rest.split_at_checked(32).ok_or(StoreError::Integrity)?;
        if blake3::hash(raw).as_bytes() != hash {
            return Err(StoreError::Integrity);
        }
        return Ok(raw);
    }
    Err(StoreError::Integrity)
}

/// Immutable metadata for inspection. Imported generations have no
/// verified definitions, even when a current producer uses the same name.
#[derive(Debug)]
pub struct RevisionInfo {
    pub id: RevisionId,
    pub imported: bool,
    pub definitions: BTreeMap<String, SpecId>,
}

/// A fixed read view of the parent branch for one local batch.
/// The table holds the read transaction until the view is dropped.
pub struct RecordReader {
    generations: Vec<u64>,
    outputs: redb::ReadOnlyTable<(u64, &'static str), &'static Digest>,
}

impl RecordReader {
    pub fn get(&self, name: &str) -> Result<Option<RecordId>> {
        for &id in &self.generations {
            if let Some(entry) = lift(self.outputs.get((id, name)))? {
                return Ok(Some(RecordId::from_bytes(*entry.value())));
            }
        }
        Ok(None)
    }
}

impl Store {
    /// Inspect a closed strict store without opening a writer.
    pub fn inspect_strict(path: impl AsRef<Path>) -> Result<Vec<(u64, RevisionId, bool)>> {
        let db = lift(ReadOnlyDatabase::open(path))?;
        let read = lift(db.begin_read())?;
        let layers = lift(read.open_table(LAYERS))?;
        let generations = lift(read.open_table(GENERATIONS))?;
        let mut history = Vec::new();
        for row in lift(generations.iter())? {
            let (key, bytes) = lift(row)?;
            if bytes.value().first() != Some(&FORMAT) {
                return Err(StoreError::Integrity);
            }
            unwrap(bytes.value())?;
            let info = layer(&layers, key.value())?;
            history.push((
                key.value(),
                RevisionId::from_bytes(info.revision),
                info.imported,
            ));
        }
        Ok(history)
    }

    pub fn open_strict(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_mode(path.as_ref(), true)
    }

    #[must_use]
    pub fn is_strict(&self) -> bool {
        self.strict
    }

    pub(super) fn meta(&self) -> TableDefinition<'static, &'static str, u64> {
        if self.strict { STRICT_META } else { META }
    }

    pub fn revision(&self, id: u64) -> Result<RevisionInfo> {
        let read = lift(self.db.begin_read())?;
        let layer = layer(&lift(read.open_table(LAYERS))?, id)?;
        let objects = lift(read.open_table(OBJECTS))?;
        let bytes = lift(objects.get(&layer.revision))?.ok_or(StoreError::Integrity)?;
        if blake3::derive_key("elench derivation revision v1", bytes.value()) != layer.revision {
            return Err(StoreError::Integrity);
        }
        for spec in layer.definitions.values() {
            self.object("spec", spec)?;
        }
        Ok(RevisionInfo {
            id: RevisionId::from_bytes(layer.revision),
            imported: layer.imported,
            definitions: layer
                .definitions
                .into_iter()
                .map(|(k, v)| (k, SpecId::from_bytes(v)))
                .collect(),
        })
    }

    /// Verify the object in its original identity domain before decoding.
    pub fn object(&self, domain: &str, id: &Digest) -> Result<Value> {
        let read = lift(self.db.begin_read())?;
        let table = lift(read.open_table(OBJECTS))?;
        let value = lift(table.get(id))?.ok_or(StoreError::Integrity)?;
        let raw = value.value();
        if &blake3::derive_key(&format!("elench derivation {domain} v1"), raw) != id {
            return Err(StoreError::Integrity);
        }
        Ok(Value::decode(raw)?)
    }

    /// Pin the output index and resolve its checkpoint chain once.
    pub fn record_reader(&self, generation: u64) -> Result<RecordReader> {
        let read = lift(self.db.begin_read())?;
        let layers = lift(read.open_table(LAYERS))?;
        Ok(RecordReader {
            generations: ancestors(&layers, generation)?,
            outputs: lift(read.open_table(OUTPUTS))?,
        })
    }

    pub fn record_id(&self, generation: u64, name: &str) -> Result<Option<RecordId>> {
        self.record_reader(generation)?.get(name)
    }

    /// Read a closed legacy file without write access. Publish a new
    /// destination only after all graph and cache rows have been copied.
    pub fn convert(source: impl AsRef<Path>, destination: impl AsRef<Path>) -> Result<()> {
        let db = lift(ReadOnlyDatabase::open(source))?;
        let read = lift(db.begin_read())?;
        let old = lift(read.open_table(GENERATIONS))?;
        let meta = lift(read.open_table(META))?;
        let cache = lift(read.open_table(API_CACHE))?;
        let dst = destination.as_ref();
        let temp = tempfile::NamedTempFile::new_in(dst.parent().unwrap_or(Path::new(".")))?;
        {
            let store = Self::open_strict(temp.path())?;
            let tx = lift(store.db.begin_write())?;
            {
                let mut generations = lift(tx.open_table(GENERATIONS))?;
                for row in lift(old.iter())? {
                    let (key, value) = lift(row)?;
                    let id = key.value();
                    let (stored, depth) = delta::read(&old, id, false)?;
                    let journal = Journal {
                        imported: true,
                        ..Journal::new(stored.parent)
                    };
                    let bytes = write(
                        &tx,
                        id,
                        stored.parent,
                        depth,
                        value.value().to_vec(),
                        &journal,
                    )?;
                    lift(generations.insert(id, bytes.as_slice()))?;
                }
                if let Some(head) = lift(meta.get(HEAD))? {
                    if lift(generations.get(head.value()))?.is_none() {
                        return Err(StoreError::Integrity);
                    }
                    lift(lift(tx.open_table(STRICT_META))?.insert(HEAD, head.value()))?;
                }
                let mut paid = lift(tx.open_table(API_CACHE))?;
                for row in lift(cache.iter())? {
                    let (k, v) = lift(row)?;
                    lift(paid.insert(k.value(), v.value()))?;
                }
            }
            lift(tx.commit())?;
        }
        temp.persist_noclobber(dst).map_err(|e| e.error)?;
        Ok(())
    }
}
