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

mod file;
pub(super) use file::StrictFile;
mod packed;
mod pages;
mod revision_blob;
pub use pages::RecordReader;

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
// Keep the v4 generation envelope. A separate fence rejects writers
// that do not understand packed object addresses.
const FORMAT: u8 = 4;
const PACKED: u8 = 5;
const PAGED: u8 = 6;
const CHUNKED: u8 = 7;

pub(super) fn init(tx: &WriteTransaction) -> Result<()> {
    let mut fence = lift(tx.open_table(FENCE))?;
    let format = lift(fence.get("format"))?.map(|v| v.value());
    match format {
        None => {
            lift(fence.insert("format", CHUNKED))?;
        }
        Some(FORMAT | PACKED | PAGED | CHUNKED) => (),
        _ => return Err(StoreError::Integrity),
    }
    packed::init(tx)?;
    pages::init(tx)?;
    revision_blob::init(tx)?;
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
    #[serde(skip)]
    directory: pages::Directory,
}

impl Layer {
    fn header(bytes: &[u8]) -> Result<(Self, &[u8])> {
        let (raw, hash) = bytes
            .split_at_checked(bytes.len().saturating_sub(32))
            .ok_or(StoreError::Integrity)?;
        if blake3::hash(raw).as_bytes() != hash {
            return Err(StoreError::Integrity);
        }
        postcard::take_from_bytes(raw).map_err(|_| StoreError::Integrity)
    }

    fn decode(bytes: &[u8]) -> Result<Self> {
        let (mut layer, tail) = Self::header(bytes)?;
        // Earlier strict writers stopped after the definition map.
        if !tail.is_empty() {
            layer.directory = postcard::from_bytes(tail).map_err(|_| StoreError::Integrity)?;
            if layer.directory.windows(2).any(|p| p[0].0 >= p[1].0) {
                return Err(StoreError::Integrity);
            }
        }
        Ok(layer)
    }
}

struct Entry {
    key: Digest,
    value: Digest,
    record: RecordId,
    body: packed::Span,
    build: packed::Span,
}

/// Stage a complete set of changes relative to one pinned head.
#[derive(Default)]
pub struct Journal {
    parent: Option<u64>,
    definitions: BTreeMap<String, (SpecId, Vec<u8>)>,
    entries: BTreeMap<String, Entry>,
    blocks: packed::Blocks,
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
        if self.entries.contains_key(&name) {
            return Err(StoreError::Integrity);
        }
        let encoded = record.encode()?;
        let id = encoded.id;
        let entry = Entry {
            key: *encoded.key.as_bytes(),
            value: *record.value.as_bytes(),
            record: id,
            build: self.blocks.append(&encoded.build)?,
            body: self.blocks.append(&encoded.record)?,
        };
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

fn ancestors(
    table: &impl ReadableTable<u64, &'static [u8]>,
    mut id: u64,
) -> Result<Vec<(u64, pages::Directory)>> {
    let mut result = Vec::new();
    for _ in 0..=delta::MAX_DEPTH {
        let current = layer(table, id)?;
        result.push((id, current.directory));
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
    // A delta inherits the parent ID and definitions. Check the digest
    // of the entire layer, but decode the page directory only on lookup.
    let prior = if let Some(p) = parent {
        let bytes = lift(layers.get(p))?.ok_or(StoreError::Integrity)?;
        Some(Layer::header(bytes.value())?.0)
    } else {
        None
    };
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

    let base = match parent {
        Some(prev) if depth == 0 => ancestors(&layers, prev)?,
        _ => Vec::new(),
    };
    let directory = pages::write(tx, id, base, journal)?;

    for (name, (spec, body)) in &journal.definitions {
        lift(objects.insert(spec.as_bytes(), body.as_slice()))?;
        revision.definitions.insert(name.clone(), Some(*spec));
        definitions.insert(name.clone(), *spec.as_bytes());
    }
    for (name, entry) in &journal.entries {
        revision.records.insert(name.clone(), Some(entry.record));
    }
    if !journal.entries.is_empty() {
        packed::write(tx, id, journal)?;
    }
    let (rid, body) = revision.encode()?;
    let body = revision_blob::store(tx, rid.as_bytes(), body)?;
    if !directory.is_empty() || body.starts_with(revision_blob::MARKER) {
        lift(lift(tx.open_table(FENCE))?.insert("format", CHUNKED))?;
    }
    lift(objects.insert(rid.as_bytes(), body.as_slice()))?;
    drop(body);
    drop(revision);
    let layer = Layer {
        revision: *rid.as_bytes(),
        parent,
        definitions,
        checkpoint: depth == 0,
        directory,
        imported: journal.imported,
    };
    let mut data = postcard::to_stdvec(&(&layer, &layer.directory)).map_err(StoreError::Encode)?;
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

fn verify_revision(read: &redb::ReadTransaction, id: &Digest) -> Result<()> {
    let objects = lift(read.open_table(OBJECTS))?;
    let bytes = lift(objects.get(id))?.ok_or(StoreError::Integrity)?;
    revision_blob::verify(read, id, bytes.value())
}

impl Store {
    /// Inspect a closed strict store without opening a writer.
    pub fn inspect_strict(path: impl AsRef<Path>) -> Result<Vec<(u64, RevisionId, bool)>> {
        let file = StrictFile::new(std::fs::File::open(path)?, true);
        let db = lift(redb::Database::builder().open_read_only_with_backend(file))?;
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
            pages::verify(&read, key.value(), &info.directory)?;
            verify_revision(&read, &info.revision)?;
            history.push((
                key.value(),
                RevisionId::from_bytes(info.revision),
                info.imported,
            ));
        }
        Ok(history)
    }

    pub fn open_strict(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_alone(path.as_ref(), true)
    }

    #[must_use]
    pub fn is_strict(&self) -> bool {
        self.strict
    }

    pub(super) fn meta(&self) -> TableDefinition<'static, &'static str, u64> {
        if self.strict { STRICT_META } else { META }
    }

    /// Resolve the parent on the selected branch without loading its graph.
    pub fn parent_revision(&self, id: u64) -> Result<Option<RevisionId>> {
        let read = lift(self.db.begin_read())?;
        let layers = lift(read.open_table(LAYERS))?;
        layer(&layers, id)?
            .parent
            .map(|p| Ok(RevisionId::from_bytes(layer(&layers, p)?.revision)))
            .transpose()
    }

    /// Verify the complete revision body, including its full record map.
    pub fn revision(&self, id: u64) -> Result<RevisionInfo> {
        self.read_revision(id, true)
    }

    /// Verify the layer directory and definitions. Check mapping pages
    /// on demand. Use `revision()` to audit the full canonical object.
    pub fn revision_header(&self, id: u64) -> Result<RevisionInfo> {
        self.read_revision(id, false)
    }

    fn read_revision(&self, id: u64, full: bool) -> Result<RevisionInfo> {
        let read = lift(self.db.begin_read())?;
        let layer = layer(&lift(read.open_table(LAYERS))?, id)?;
        if full || layer.directory.is_empty() {
            pages::verify(&read, id, &layer.directory)?;
            verify_revision(&read, &layer.revision)?;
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
        let value = lift(table.get(id))?;
        let unpacked;
        let raw = if let Some(object) = &value {
            if domain == "revision" && object.value().starts_with(revision_blob::MARKER) {
                unpacked = revision_blob::unpack(&read, id, object.value())?;
                &unpacked
            } else {
                object.value()
            }
        } else {
            unpacked = packed::read(&read, id)?;
            &unpacked
        };
        if &blake3::derive_key(&format!("elench derivation {domain} v1"), raw) != id {
            return Err(StoreError::Integrity);
        }
        Ok(Value::decode(raw)?)
    }

    /// Pin the output index and resolve its checkpoint chain once.
    pub fn record_reader(&self, generation: u64) -> Result<RecordReader> {
        let read = lift(self.db.begin_read())?;
        let layers = lift(read.open_table(LAYERS))?;
        RecordReader::new(&read, ancestors(&layers, generation)?)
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
        #[cfg(test)]
        crate::tests::interrupt("conversion-before");
        temp.persist_noclobber(dst).map_err(|e| e.error)?;
        #[cfg(test)]
        crate::tests::interrupt("conversion-after");
        Ok(())
    }
}
