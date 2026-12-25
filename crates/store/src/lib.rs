//! Generations of the evidence graph and the API cache, in one `redb` file.

mod adjacency;
pub use adjacency::{Adjacency, AdjacencyIndex, LocalPatch};
mod archive;
pub mod bundle;
pub use archive::{Added, LockArchive, SelectionWriter};
mod cache;
mod delta;
mod reader;
pub use reader::StoreReader;
mod strict;
pub use strict::{Journal, RecordReader, RevisionInfo};
mod local_index;
pub use local_index::{IndexedValue, LocalIndex};

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use elench_core::{ContextLock, EvidenceGraph, GraphBase, GraphDelta, GraphError, GraphSnapshot};
use redb::{Builder, Database, ReadTransaction, ReadableDatabase, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use cache::{CacheKey, cache_key};

const GENERATIONS: TableDefinition<u64, &[u8]> = TableDefinition::new("generations");
const META: TableDefinition<&str, u64> = TableDefinition::new("meta");
const API_CACHE: TableDefinition<&[u8; 32], &[u8]> = TableDefinition::new("api_cache");
const HEAD: &str = "head_generation";

// The first byte of each stored generation. Increase it when the stored bytes change,
// and add a FORMAT entry to CHANGELOG.md.
const FORMAT_VERSION: u8 = 3;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("invalid strict store metadata or object")]
    Integrity,
    #[error("the generation changed after the journal was opened")]
    StaleRevision,
    #[error("a deterministic build already has a different value")]
    ConflictingBuild,
    #[error(transparent)]
    Codec(#[from] elench_core::derivation::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Database(#[from] redb::Error),
    #[error("generation {0} is not in the store")]
    UnknownGeneration(u64),
    #[error(
        "generation {generation} has format version {found}, but this build reads versions 2 and {FORMAT_VERSION}"
    )]
    FormatVersion { generation: u64, found: u8 },
    #[error("generation {generation} has damaged bytes: {source}")]
    Decode {
        generation: u64,
        source: postcard::Error,
    },
    #[error("generation {generation} does not hold a valid graph: {source}")]
    InvalidGraph { generation: u64, source: GraphError },
    #[error("the generation has no byte form: {0}")]
    Encode(postcard::Error),
}

impl StoreError {
    /// A different process, or a second `Store` of this process, has the file open.
    #[must_use]
    pub fn is_locked(&self) -> bool {
        matches!(self, Self::Database(redb::Error::DatabaseAlreadyOpen))
    }

    /// The file system has no locks for a part of a file.
    fn is_unsupported(&self) -> bool {
        matches!(self, Self::Database(redb::Error::Unsupported))
    }
}

/// One immutable state of the engine.
#[derive(Clone, Debug)]
pub struct Generation {
    pub id: u64,
    pub graph: EvidenceGraph,
    /// Stored as given. The store does not compare `lock.generation` with `id`.
    pub lock: Option<ContextLock>,
    /// The head generation at the time of the commit.
    pub parent: Option<u64>,
    /// Unix time from the caller. The store has no clock.
    pub timestamp: i64,
}

// postcard writes no field names. The order of the fields and of the enum variants, here
// and in the `elench-core` types, is the stored format.
#[derive(Serialize, Deserialize)]
struct Stored<G = GraphSnapshot> {
    graph: G,
    lock: Option<ContextLock>,
    parent: Option<u64>,
    timestamp: i64,
}

// Write both variants with the existing snapshot layout. Readers always
// own the decoded nodes.
#[derive(Serialize)]
#[serde(untagged)]
enum WriteGraph<'a> {
    Snapshot(GraphSnapshot),
    Delta(GraphDelta<'a>),
}

pub struct Store {
    strict: bool,
    db: Arc<Database>,
    // A hint only. Check both the transactional parent and the graph token.
    baseline: Mutex<Option<(u64, u8, GraphBase)>>,
    cache_hits: AtomicU64,
    cache_misses: AtomicU64,
}

/// The results of the `cache_lookup` calls since this store was opened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
}

impl Store {
    /// Opens the file. If there is no file, this makes an empty store.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        Self::open_alone(path.as_ref(), false)
    }

    fn open_alone(path: &Path, strict: bool) -> Result<Self, StoreError> {
        retry(|| Self::open_mode(path, strict, &Database::builder()))
    }

    /// Opens the file for one writer. A `StoreReader` in a different process can read it at
    /// the same time. Each commit is slower than a commit of `open` or `open_strict`. Some
    /// file systems, for example NFS, cannot share a file: then no reader can open it.
    pub fn open_shared(path: impl AsRef<Path>, strict: bool) -> Result<Self, StoreError> {
        match Self::open_mode(path.as_ref(), strict, &reader::shared()) {
            Err(error) if error.is_unsupported() => Self::open_alone(path.as_ref(), strict),
            opened => opened,
        }
    }

    fn open_mode(path: &Path, strict: bool, builder: &Builder) -> Result<Self, StoreError> {
        let db = if strict {
            let file = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(path)?;
            lift(builder.create_with_backend(strict::StrictFile::writer(file)?))?
        } else {
            lift(builder.create(path))?
        };
        // A read of a table that does not exist is an error, so all tables are made here.
        let write = lift(db.begin_write())?;
        lift(write.open_table(GENERATIONS))?;
        if strict {
            strict::init(&write)?;
        }
        lift(write.open_table(if strict { strict::STRICT_META } else { META }))?;
        lift(write.open_table(API_CACHE))?;
        local_index::init(&write)?;
        adjacency::init(&write)?;
        lift(write.commit())?;
        Ok(Self {
            strict,
            db: Arc::new(db),
            baseline: Mutex::new(None),
            cache_hits: AtomicU64::new(0),
            cache_misses: AtomicU64::new(0),
        })
    }

    /// Writes a new generation and makes it the head. A generation number is never used
    /// again: the new number is one more than the highest stored number.
    pub fn commit_generation(
        &self,
        graph: &EvidenceGraph,
        lock: Option<&ContextLock>,
        timestamp: i64,
    ) -> Result<u64, StoreError> {
        self.write_generation(graph, lock, timestamp, None, None)
            .map(|(id, _)| id)
    }

    /// Commit and track edits on the supplied graph and its future clones.
    /// On error the previous tracking point stays valid.
    pub fn commit_tracked(
        &self,
        graph: &mut EvidenceGraph,
        lock: Option<&ContextLock>,
        timestamp: i64,
    ) -> Result<u64, StoreError> {
        let (id, depth) = self.write_generation(graph, lock, timestamp, None, None)?;
        self.remember(id, depth, graph);
        Ok(id)
    }

    /// Save a local generation and its point-read pages in the same
    /// transaction. The projection returns the key and encoded value.
    pub fn commit_indexed(
        &self,
        graph: &mut EvidenceGraph,
        timestamp: i64,
        project: local_index::Project,
    ) -> Result<u64, StoreError> {
        let (id, depth) = self.write_generation(graph, None, timestamp, Some(project), None)?;
        self.remember(id, depth, graph);
        Ok(id)
    }

    pub fn commit_recorded(
        &self,
        graph: &mut EvidenceGraph,
        timestamp: i64,
        project: local_index::Project,
        journal: &Journal,
    ) -> Result<u64, StoreError> {
        let (id, depth) =
            self.write_generation(graph, None, timestamp, Some(project), Some(journal))?;
        self.remember(id, depth, graph);
        Ok(id)
    }

    fn remember(&self, id: u64, depth: u8, graph: &mut EvidenceGraph) {
        let mut baseline = self
            .baseline
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *baseline = Some((id, depth, graph.track_changes()));
    }

    fn write_generation(
        &self,
        graph: &EvidenceGraph,
        lock: Option<&ContextLock>,
        timestamp: i64,
        project: Option<local_index::Project>,
        journal: Option<&Journal>,
    ) -> Result<(u64, u8), StoreError> {
        let write = lift(self.db.begin_write())?;
        let result = {
            let mut generations = lift(write.open_table(GENERATIONS))?;
            let mut meta = lift(write.open_table(self.meta()))?;
            let parent = lift(meta.get(HEAD))?.map(|head| head.value());
            let id = lift(generations.last())?.map_or(1, |(last, _)| last.value() + 1);
            let (snapshot, depth) = if let Some(parent) = parent {
                self.patch(&generations, parent, graph)?
            } else {
                (WriteGraph::Snapshot(graph.snapshot()), 0)
            };
            let bytes = delta::encode(
                &Stored {
                    graph: snapshot,
                    lock: lock.cloned(),
                    parent,
                    timestamp,
                },
                depth,
            )?;
            let bytes = if self.strict {
                strict::write(
                    &write,
                    id,
                    parent,
                    depth,
                    bytes,
                    journal.unwrap_or(&Journal::unverified(parent)),
                )?
            } else if journal.is_some() {
                return Err(StoreError::Integrity);
            } else {
                bytes
            };
            lift(generations.insert(id, bytes.as_slice()))?;
            drop(bytes);
            if let Some(project) = project {
                let hint = self
                    .baseline
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone();
                let mut base = None;
                if let Some((prev, _, token)) =
                    hint.filter(|(prev, _, _)| depth > 0 && parent == Some(*prev))
                    && local_index::available(&write, prev)?
                {
                    base = Some(token);
                }
                if let Some(prev) = parent
                    && !adjacency::available(&write, prev)?
                {
                    base = None;
                }
                let prior = parent.filter(|_| base.is_some());
                local_index::write(
                    &write,
                    id,
                    prior,
                    graph.current_nodes_since(base.as_ref()),
                    project,
                )?;
                let empty_history = std::collections::BTreeMap::new();
                adjacency::write(
                    &write,
                    id,
                    depth,
                    prior,
                    graph,
                    base.as_ref().map(|token| (token, &empty_history)),
                    project,
                )?;
            }
            lift(meta.insert(HEAD, id))?;
            (id, depth)
        };
        #[cfg(test)]
        tests::interrupt("generation-before");
        lift(write.commit())?;
        #[cfg(test)]
        tests::interrupt("generation-after");
        Ok(result)
    }

    fn patch<'a>(
        &self,
        table: &impl ReadableTable<u64, &'static [u8]>,
        parent: u64,
        graph: &'a EvidenceGraph,
    ) -> Result<(WriteGraph<'a>, u8), StoreError> {
        let hint = self
            .baseline
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some((_, depth, base)) = hint.filter(|(id, _, _)| *id == parent) {
            if depth == delta::MAX_DEPTH {
                return Ok((WriteGraph::Snapshot(graph.snapshot()), 0));
            }
            if let Some(patch) = graph.borrow_changes_since(&base) {
                return Ok((WriteGraph::Delta(patch), depth + 1));
            }
        }
        let (prior, depth) = delta::load(table, parent, self.strict)?;
        let mut snapshot = graph.snapshot();
        if depth < delta::MAX_DEPTH && delta::compare(&prior.graph, &mut snapshot)? {
            Ok((WriteGraph::Snapshot(snapshot), depth + 1))
        } else {
            Ok((WriteGraph::Snapshot(snapshot), 0))
        }
    }

    /// `None` for a store with no generation.
    pub fn head_generation(&self) -> Result<Option<u64>, StoreError> {
        read_head(&lift(self.db.begin_read())?, self.meta())
    }

    pub fn generation(&self, id: u64) -> Result<Generation, StoreError> {
        let read = lift(self.db.begin_read())?;
        let (mut generation, depth) = read_generation(&read, id, self.strict)?;
        self.remember(id, depth, &mut generation.graph);
        Ok(generation)
    }

    /// All stored generation numbers, in increasing order.
    pub fn generation_ids(&self) -> Result<Vec<u64>, StoreError> {
        read_ids(&lift(self.db.begin_read())?)
    }

    /// Moves the head to an earlier generation. No generation is erased or changed: the
    /// generations after `target` stay readable, and a rollback to them is possible.
    pub fn rollback(&self, target: u64) -> Result<(), StoreError> {
        let write = lift(self.db.begin_write())?;
        {
            let generations = lift(write.open_table(GENERATIONS))?;
            if lift(generations.get(target))?.is_none() {
                return Err(StoreError::UnknownGeneration(target));
            }
            let mut meta = lift(write.open_table(self.meta()))?;
            lift(meta.insert(HEAD, target))?;
        }
        #[cfg(test)]
        tests::interrupt("rollback-before");
        lift(write.commit())?;
        #[cfg(test)]
        tests::interrupt("rollback-after");
        Ok(())
    }

    pub fn cache_get(&self, key: &CacheKey) -> Result<Option<Vec<u8>>, StoreError> {
        let read = lift(self.db.begin_read())?;
        let cache = lift(read.open_table(API_CACHE))?;
        Ok(lift(cache.get(key.as_bytes()))?.map(|value| value.value().to_vec()))
    }

    /// `cache_get`, and the result goes into `cache_stats`. An oracle wrapper uses it for
    /// the one lookup of each model call, so the counts are calls that were saved or made.
    pub fn cache_lookup(&self, key: &CacheKey) -> Result<Option<Vec<u8>>, StoreError> {
        let found = self.cache_get(key)?;
        let counter = if found.is_some() {
            &self.cache_hits
        } else {
            &self.cache_misses
        };
        counter.fetch_add(1, Ordering::Relaxed);
        Ok(found)
    }

    pub fn cache_stats(&self) -> CacheStats {
        CacheStats {
            hits: self.cache_hits.load(Ordering::Relaxed),
            misses: self.cache_misses.load(Ordering::Relaxed),
        }
    }

    /// The first value for a key stays: a second put for the same key changes nothing.
    /// Thus a repeated run reads the same answer.
    pub fn cache_put(&self, key: &CacheKey, value: &[u8]) -> Result<(), StoreError> {
        self.cache_put_many(&[(*key, value.to_vec())]).map(|_| ())
    }

    /// Puts many values in one durable commit. The first value for a key stays, also for
    /// two equal keys in one call. For each entry, the result is the value that was in
    /// the cache before this entry: `None` means that this entry was written.
    pub fn cache_put_many(
        &self,
        entries: &[(CacheKey, Vec<u8>)],
    ) -> Result<Vec<Option<Vec<u8>>>, StoreError> {
        let write = lift(self.db.begin_write())?;
        let mut before = Vec::with_capacity(entries.len());
        {
            let mut cache = lift(write.open_table(API_CACHE))?;
            for (key, value) in entries {
                let stored = lift(cache.get(key.as_bytes()))?.map(|found| found.value().to_vec());
                if stored.is_none() {
                    lift(cache.insert(key.as_bytes(), value.as_slice()))?;
                }
                before.push(stored);
            }
        }
        lift(write.commit())?;
        Ok(before)
    }
}

/// A `StoreReader` that loads a graph, or a server that runs a command, has the file for a
/// short time only.
fn retry<T>(open: impl Fn() -> Result<T, StoreError>) -> Result<T, StoreError> {
    for _ in 0..20 {
        match open() {
            Err(error) if error.is_locked() => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            opened => return opened,
        }
    }
    open()
}

fn read_head(
    read: &ReadTransaction,
    meta: TableDefinition<&str, u64>,
) -> Result<Option<u64>, StoreError> {
    let meta = lift(read.open_table(meta))?;
    Ok(lift(meta.get(HEAD))?.map(|head| head.value()))
}

fn read_ids(read: &ReadTransaction) -> Result<Vec<u64>, StoreError> {
    let generations = lift(read.open_table(GENERATIONS))?;
    lift(generations.iter())?
        .map(|entry| lift(entry).map(|(id, _)| id.value()))
        .collect()
}

fn read_generation(
    read: &ReadTransaction,
    id: u64,
    strict: bool,
) -> Result<(Generation, u8), StoreError> {
    let generations = lift(read.open_table(GENERATIONS))?;
    let (stored, depth) = delta::load(&generations, id, strict)?;
    let graph =
        EvidenceGraph::restore_owned(stored.graph).map_err(|source| StoreError::InvalidGraph {
            generation: id,
            source,
        })?;
    let generation = Generation {
        id,
        graph,
        lock: stored.lock,
        parent: stored.parent,
        timestamp: stored.timestamp,
    };
    Ok((generation, depth))
}

// redb has one error type for each operation. Each converts to `redb::Error`.
fn lift<T, E: Into<redb::Error>>(result: Result<T, E>) -> Result<T, StoreError> {
    result.map_err(|error| StoreError::Database(error.into()))
}

#[cfg(test)]
mod tests;
