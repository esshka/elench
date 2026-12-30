//! Local structured memory. The caller supplies complete documents and runs
//! its own calculations through a tracked read scope. No oracle is required.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use elench_core::{EdgeKind, EvidenceGraph, NodeId, NodeKind};
use elench_solver::{SolveError, solve};
use elench_store::{Store, StoreError};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

mod batch;
mod commands;
mod derivation;
mod formula;
mod index;
pub(crate) mod label;
mod lazy;
pub(crate) mod links;
mod notes;
pub mod portable;
mod search;
mod shared;
pub use shared::SharedLocalEngine;
mod sparse;
pub use batch::LocalBatch;
use index::{CurrentIndex, IndexKey};
pub use lazy::LazyLocalEngine;

struct Edit {
    key: Key,
    value: Value,
    resolved: Option<IndexKey>,
}
#[cfg(test)]
mod tests;

pub(crate) const SOURCE: &str = "elench:local:v1";

/// Records by stable ID. Fields can hold any JSON value.
pub type Records = BTreeMap<String, BTreeMap<String, Value>>;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Key {
    Field {
        document: String,
        record: String,
        field: String,
    },
    Rows {
        document: String,
    },
    Output {
        name: String,
        arg: Option<String>,
    },
}

impl Key {
    #[must_use]
    pub fn output(name: &str, arg: Option<&str>) -> Self {
        Self::Output {
            name: name.into(),
            arg: arg.map(str::to_owned),
        }
    }

    #[must_use]
    pub fn rows(document: &str) -> Self {
        Self::Rows {
            document: document.into(),
        }
    }

    #[must_use]
    pub fn field(document: &str, record: &str, field: &str) -> Self {
        Self::Field {
            document: document.into(),
            record: record.into(),
            field: field.into(),
        }
    }
}

#[derive(Debug, Error)]
pub enum LocalError {
    #[error("register all producers and call sync_definitions before using current results")]
    Definitions,
    #[error(transparent)]
    Identity(#[from] elench_core::derivation::Error),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Graph(#[from] elench_core::GraphError),
    #[error(transparent)]
    Solve(#[from] SolveError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("expected an Elench local store with valid records")]
    InvalidStore,
    #[error("invalid local operation: {0}")]
    Invalid(&'static str),
    #[error("the read scope belongs to a different state of the engine")]
    StaleBatch,
    #[error("the output needs recompute")]
    Dirty,
}

// The envelope gives each derived output a distinct identity even if two
// computations return the same value. Absence and a JSON null are different.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum Data {
    Missing,
    Value(Value),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Payload {
    key: Key,
    data: Data,
}

#[derive(Clone, Default)]
struct State {
    graph: EvidenceGraph,
    current: CurrentIndex,
}

impl State {
    fn is_dirty(&self, id: NodeId) -> bool {
        matches!(
            self.graph.get(id).map(|n| &n.kind),
            Some(NodeKind::DerivedMemory { dirty: true, .. })
        )
    }

    fn restore(graph: EvidenceGraph) -> Result<Self, LocalError> {
        let mut current = CurrentIndex::default();
        for (id, node) in graph.nodes() {
            let payload: Payload =
                serde_json::from_str(&node.text).map_err(|_| LocalError::InvalidStore)?;
            match (&payload.key, &payload.data, &node.kind) {
                (Key::Output { .. }, Data::Value(_), NodeKind::DerivedMemory { .. }) => (),
                (
                    Key::Rows { .. },
                    Data::Value(Value::Array(_)),
                    NodeKind::SourceFact { source, .. },
                )
                | (Key::Field { .. }, _, NodeKind::SourceFact { source, .. })
                    if source == SOURCE => {}
                _ => return Err(LocalError::InvalidStore),
            }
            if let Some(position) = graph.current_position(id)?
                && current.insert(&payload.key, id, position).is_some()
            {
                return Err(LocalError::InvalidStore);
            }
        }
        Ok(Self { graph, current })
    }

    fn payload(&self, id: NodeId) -> Result<Payload, LocalError> {
        let node = self.graph.get(id).ok_or(LocalError::InvalidStore)?;
        Ok(serde_json::from_str(&node.text)?)
    }

    fn fact(
        &mut self,
        key: &Key,
        data: Data,
        time: i64,
        resolved: Option<IndexKey>,
    ) -> Result<(NodeId, bool), LocalError> {
        let slot = resolved.unwrap_or_else(|| self.current.intern(key));
        let text = serde_json::to_string(&Payload {
            key: key.clone(),
            data,
        })?;
        if let Some(id) = self.current.lookup(slot)
            && self.graph.get(id).is_some_and(|old| old.text == text)
        {
            return Ok((id, false));
        }
        let id = self.graph.insert_fact(text, SOURCE, time, 1.0)?;
        if let Some(old) = self.current.put(slot, id, self.graph.len() - 1) {
            self.graph.add_edge(id, old, EdgeKind::Supersedes)?;
        }
        Ok((id, true))
    }

    fn dirty(&self) -> Result<Vec<Key>, LocalError> {
        // The report needs only the key. The stored value can be large.
        #[derive(Deserialize)]
        struct OutputKey {
            key: Key,
        }
        self.graph
            .recompute_nodes()
            .map(|node| Ok(serde_json::from_str::<OutputKey>(&node.text)?.key))
            .collect()
    }

    fn ingest(&mut self, name: &str, records: Records, time: i64) -> Result<Vec<Key>, LocalError> {
        if name.is_empty() || records.keys().any(String::is_empty) {
            return Err(LocalError::Invalid(
                "document and record IDs must not be empty",
            ));
        }
        let mut cells = BTreeMap::new();
        let ids: Vec<_> = records.keys().collect();
        cells.insert(Key::rows(name), Data::Value(serde_json::to_value(ids)?));
        for (record, fields) in records {
            for (field, value) in fields {
                if field.is_empty() {
                    return Err(LocalError::Invalid("empty field name"));
                }
                cells.insert(Key::field(name, &record, &field), Data::Value(value));
            }
        }
        // Keep a missing version for a removed field. A later insert must
        // invalidate readers of the default, even after a process restart.
        for key in self.current.document_fields(name) {
            cells.entry(key).or_insert(Data::Missing);
        }
        let mut changed = vec![];
        for (key, value) in cells {
            if self.fact(&key, value, time, None)?.1 {
                changed.push(key);
            }
        }
        Ok(changed)
    }
}

#[derive(Debug, Serialize)]
pub struct Changes {
    pub generation: Option<u64>,
    pub changed: Vec<Key>,
    pub dirty: Vec<Key>,
}

/// The outputs checked in dependency order include cache hits.
#[derive(Debug, Serialize)]
pub struct Recomputed {
    pub generation: Option<u64>,
    pub changed: Vec<Key>,
    pub processed: Vec<Key>,
}

#[derive(Debug, Serialize)]
pub struct LocalNode {
    pub id: String,
    pub key: Key,
    pub value: Value,
    pub manifest: Vec<Key>,
}

#[derive(Debug, Serialize)]
pub struct LocalContext {
    pub generation: Option<u64>,
    pub active_nodes: Vec<LocalNode>,
}

/// A local graph with exclusive access to one store. A write commits the
/// whole change or leaves both the graph and the head unchanged.
pub struct LocalEngine {
    registry: Option<Arc<derivation::Registry>>,
    store: Arc<Store>,
    state: State,
    head: Option<u64>,
    revision: Arc<()>,
    next: i64,
}

impl LocalEngine {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, LocalError> {
        let store = Store::open(path)?;
        let head = store.head_generation()?;
        Self::from_store(store, head, false)
    }

    pub fn open_strict(path: impl AsRef<Path>) -> Result<Self, LocalError> {
        let store = Store::open_strict(path)?;
        let head = store.head_generation()?;
        Self::from_store(store, head, false)
    }
    fn next_generation(store: &Store) -> Result<i64, LocalError> {
        let last = store.generation_ids()?.last().copied().unwrap_or(0);
        i64::try_from(last)
            .ok()
            .and_then(|n| n.checked_add(1))
            .ok_or(LocalError::InvalidStore)
    }

    fn from_store(store: Store, head: Option<u64>, defer: bool) -> Result<Self, LocalError> {
        let state = match head {
            Some(id) if !defer => State::restore(store.generation(id)?.graph)?,
            _ => State::default(),
        };
        let next = if defer {
            0
        } else {
            Self::next_generation(&store)?
        };
        Ok(Self {
            registry: derivation::Registry::open(&store, head, None)?,
            store: Arc::new(store),
            state,
            head,
            revision: Arc::new(()),
            next,
        })
    }

    #[must_use]
    pub fn head_generation(&self) -> Option<u64> {
        self.head
    }

    #[must_use]
    pub fn graph(&self) -> &EvidenceGraph {
        &self.state.graph
    }

    pub fn dirty(&self) -> Result<Vec<Key>, LocalError> {
        self.state.dirty()
    }

    fn save(&mut self, state: State) -> Result<(), LocalError> {
        self.check_registry()?;
        let journal = self
            .registry
            .as_ref()
            .map(|_| elench_store::Journal::new(self.head));
        self.save_with(state, journal.as_ref())
    }

    fn save_with(
        &mut self,
        mut state: State,
        journal: Option<&elench_store::Journal>,
    ) -> Result<(), LocalError> {
        let next = self.next.checked_add(1).ok_or(LocalError::InvalidStore)?;
        let id = if let Some(journal) = journal {
            self.store
                .commit_recorded(&mut state.graph, self.next, lazy::project, journal)?
        } else {
            self.store
                .commit_indexed(&mut state.graph, self.next, lazy::project)?
        };
        self.state = state;
        self.head = Some(id);
        self.next = next;
        self.revision = Arc::new(());
        Ok(())
    }

    /// Each supplied document replaces its full previous snapshot.
    pub fn ingest_documents(
        &mut self,
        documents: BTreeMap<String, Records>,
    ) -> Result<Changes, LocalError> {
        let mut state = self.state.clone();
        let mut changed = Vec::new();
        for (name, records) in documents {
            changed.extend(state.ingest(&name, records, self.next)?);
        }
        let dirty = state.dirty()?;
        if !changed.is_empty() {
            self.save(state)?;
        }
        Ok(Changes {
            generation: self.head,
            changed,
            dirty,
        })
    }

    pub fn ingest_document(&mut self, name: &str, records: Records) -> Result<Changes, LocalError> {
        self.ingest_documents(BTreeMap::from([(name.into(), records)]))
    }

    /// Set fields of one existing record. A JSON null is a value.
    pub fn patch(
        &mut self,
        document: &str,
        record: &str,
        fields: BTreeMap<String, Value>,
    ) -> Result<Changes, LocalError> {
        self.patch_many(document, BTreeMap::from([(record.into(), fields)]))
    }

    /// Apply all edits to one document in a single generation. Omitted
    /// fields and records stay unchanged. Use ingest to change membership.
    pub fn patch_many(&mut self, document: &str, records: Records) -> Result<Changes, LocalError> {
        let edits = self.patch_edits(document, records)?;
        if edits.is_empty() {
            return Ok(Changes {
                generation: self.head,
                changed: vec![],
                dirty: self.dirty()?,
            });
        }
        let (batch, changed) = LocalBatch::with_edits(self, edits, false)?;
        let dirty = batch.dirty()?;
        Ok(Changes {
            generation: self.commit(batch)?,
            changed,
            dirty,
        })
    }

    /// Apply a patch and refresh all dirty outputs in one generation.
    /// The callback reads inputs in an open scope and returns the new value.
    pub fn patch_and_recompute(
        &mut self,
        document: &str,
        record: &str,
        fields: BTreeMap<String, Value>,
        calculate: impl FnMut(&mut LocalBatch, &Key) -> Result<Value, LocalError>,
    ) -> Result<Recomputed, LocalError> {
        self.patch_many_and_recompute(
            document,
            BTreeMap::from([(record.into(), fields)]),
            calculate,
        )
    }

    /// Include outputs that were dirty before the patch. Skip calculations if
    /// their inputs are still current. Discard the batch on the first error.
    pub fn patch_many_and_recompute(
        &mut self,
        document: &str,
        records: Records,
        calculate: impl FnMut(&mut LocalBatch, &Key) -> Result<Value, LocalError>,
    ) -> Result<Recomputed, LocalError> {
        let (batch, changed) = self.prepare_patch(document, records)?;
        self.recompute(batch, changed, calculate)
    }

    /// Refresh all pending outputs in one transaction. The callback runs
    /// only for outputs whose direct inputs have changed.
    pub fn recompute_dirty(
        &mut self,
        calculate: impl FnMut(&mut LocalBatch, &Key) -> Result<Value, LocalError>,
    ) -> Result<Recomputed, LocalError> {
        self.recompute(self.batch(), Vec::new(), calculate)
    }

    fn recompute(
        &mut self,
        mut batch: LocalBatch,
        changed: Vec<Key>,
        calculate: impl FnMut(&mut LocalBatch, &Key) -> Result<Value, LocalError>,
    ) -> Result<Recomputed, LocalError> {
        let processed = batch.calculate(calculate)?;
        Ok(Recomputed {
            generation: self.commit(batch)?,
            changed,
            processed,
        })
    }

    /// Stage edits for callers that manage their own calculation scopes.
    /// Return the batch and changed field keys. Refresh all outputs from
    /// `batch.dirty()` before commit. Drop the batch on error.
    pub fn prepare_patch(
        &self,
        document: &str,
        records: Records,
    ) -> Result<(LocalBatch, Vec<Key>), LocalError> {
        LocalBatch::with_edits(self, self.patch_edits(document, records)?, true)
    }

    fn patch_edits(&self, document: &str, records: Records) -> Result<Vec<Edit>, LocalError> {
        let rows = Key::rows(document);
        if self.state.current.get(&rows).is_none() {
            return Err(LocalError::Invalid("unknown document"));
        }
        self.patch_fields(document, records)
    }

    fn patch_fields(&self, document: &str, records: Records) -> Result<Vec<Edit>, LocalError> {
        let rows = Key::rows(document);
        let mut membership: Option<Vec<String>> = None;
        let mut edits = Vec::new();
        for (record, fields) in records {
            if record.is_empty() || fields.is_empty() {
                return Err(LocalError::Invalid(
                    "expected a record ID and at least one field",
                ));
            }
            let mut exists = false;
            for (field, value) in fields {
                if field.is_empty() || field == "id" {
                    return Err(LocalError::Invalid("empty field name or immutable id"));
                }
                let key = Key::field(document, &record, &field);
                // A present field proves membership. An absence marker can
                // also belong to a removed record. Check the ID list then.
                let resolved = self.state.current.resolve(&key);
                if let Some(current) = self.get_resolved(resolved)? {
                    exists = true;
                    if current == value {
                        continue;
                    }
                }
                edits.push(Edit {
                    key,
                    value,
                    resolved,
                });
            }
            if !exists {
                if membership.is_none() {
                    membership = Some(serde_json::from_value(
                        self.get(&rows)?.ok_or(LocalError::InvalidStore)?,
                    )?);
                }
                if membership
                    .as_ref()
                    .is_none_or(|ids| ids.binary_search(&record).is_err())
                {
                    return Err(LocalError::Invalid("unknown record"));
                }
            }
        }
        Ok(edits)
    }

    /// Drop the batch to discard all reads and computed results.
    #[must_use]
    pub fn batch(&self) -> LocalBatch {
        LocalBatch::new(self)
    }

    pub fn commit(&mut self, batch: LocalBatch) -> Result<Option<u64>, LocalError> {
        batch.commit(self)?;
        Ok(self.head)
    }

    pub fn rollback(&mut self, generation: u64) -> Result<(), LocalError> {
        let state = State::restore(self.store.generation(generation)?.graph)?;
        let registry =
            derivation::Registry::open(&self.store, Some(generation), self.registry.as_deref())?;
        self.store.rollback(generation)?;
        self.registry = registry;
        self.state = state;
        self.head = Some(generation);
        self.revision = Arc::new(());
        Ok(())
    }

    /// Return only clean, current values. A missing field has no value.
    pub fn get(&self, key: &Key) -> Result<Option<Value>, LocalError> {
        if matches!(key, Key::Output { .. }) {
            self.check_registry()?;
        }
        self.get_resolved(self.state.current.resolve(key))
    }

    fn get_resolved(&self, key: Option<IndexKey>) -> Result<Option<Value>, LocalError> {
        key.and_then(|k| self.state.current.lookup(k))
            .map_or(Ok(None), |id| self.value(id))
    }

    fn value(&self, id: NodeId) -> Result<Option<Value>, LocalError> {
        // The caller has the key. To read it again for each field of a document is slow.
        #[derive(Deserialize)]
        struct Content {
            data: Data,
        }
        if self.state.is_dirty(id) {
            return Err(LocalError::Dirty);
        }
        let node = self.state.graph.get(id).ok_or(LocalError::InvalidStore)?;
        Ok(match serde_json::from_str::<Content>(&node.text)?.data {
            Data::Missing => None,
            Data::Value(value) => Some(value),
        })
    }

    /// Direct inputs of an output, including those that made it dirty.
    pub fn manifest(&self, key: &Key) -> Result<Vec<Key>, LocalError> {
        let id = self
            .state
            .current
            .get(key)
            .ok_or(LocalError::Invalid("unknown key"))?;
        let mut inputs: Vec<Key> = self
            .state
            .graph
            .manifest(*id)?
            .into_iter()
            .map(|dep| Ok(self.state.payload(dep)?.key))
            .collect::<Result<_, LocalError>>()?;
        inputs.retain(formula::visible);
        Ok(inputs)
    }

    /// Internal guards participate in the solve but do not become user data.
    pub fn build_context_lock(&self) -> Result<LocalContext, LocalError> {
        self.check_registry()?;
        let weights = self.state.current.values().map(|&id| (id, 1.0)).collect();
        let lock = solve(
            &self.state.graph,
            self.head.unwrap_or_default(),
            &weights,
            None,
        )?;
        self.render_local(&lock)
    }

    /// Record the same uniform, all-current selection including private guards.
    pub fn build_context_traced(
        &self,
    ) -> Result<(LocalContext, elench_solver::DecisionTrace), LocalError> {
        self.check_registry()?;
        let weights = self.state.current.values().map(|&id| (id, 1.0)).collect();
        let trace = elench_solver::solve_traced(
            &self.state.graph,
            self.head.unwrap_or_default(),
            &weights,
            None,
        )?;
        Ok((self.render_local(&trace.lock)?, trace))
    }

    /// Freeze a uniform solver decision. This includes the complete graph
    /// with private fields and historical nodes. Use only trusted storage.
    pub fn trace_context(&self) -> Result<crate::selection::Selection, LocalError> {
        use crate::selection::{Selection, Source};
        let (context, decision) = self.build_context_traced()?;
        let render = context.render()?;
        Ok(Selection {
            graph: self.graph().snapshot(),
            source: Source::Local {
                generation: self.head,
            },
            decision,
            render,
        })
    }

    fn render_local(&self, lock: &elench_core::ContextLock) -> Result<LocalContext, LocalError> {
        self.state.render_local(lock, self.head)
    }
}

impl State {
    fn render_local(
        &self,
        lock: &elench_core::ContextLock,
        generation: Option<u64>,
    ) -> Result<LocalContext, LocalError> {
        let mut active_nodes = vec![];
        for &id in &lock.active_nodes {
            let Payload { key, data } = self.payload(id)?;
            if let Data::Value(value) = data
                && formula::visible(&key)
            {
                let mut manifest = Vec::new();
                for dep in self.graph.manifest(id)? {
                    let input = self.payload(dep)?.key;
                    if formula::visible(&input) {
                        manifest.push(input);
                    }
                }
                active_nodes.push(LocalNode {
                    id: id.to_string(),
                    key,
                    value,
                    manifest,
                });
            }
        }
        Ok(LocalContext {
            generation,
            active_nodes,
        })
    }
}

impl LocalContext {
    /// Record byte ranges for public nodes in the canonical JSON response.
    fn render(&self) -> Result<crate::selection::Render, LocalError> {
        use crate::selection::{Render, Section, Span};
        let mut bytes = format!(
            "{{\"generation\":{},\"active_nodes\":[",
            serde_json::to_string(&self.generation)?
        )
        .into_bytes();
        let mut spans = Vec::with_capacity(self.active_nodes.len());
        for node in &self.active_nodes {
            if !spans.is_empty() {
                bytes.push(b',');
            }
            let start = bytes.len();
            serde_json::to_writer(&mut bytes, node)?;
            spans.push(Span {
                section: Section::Local,
                id: node.id.parse().map_err(|_| LocalError::InvalidStore)?,
                start,
                end: bytes.len(),
            });
        }
        bytes.extend_from_slice(b"]}");
        Ok(Render {
            renderer: "local-json-v1".into(),
            spans,
            bytes,
        })
    }
}

pub(crate) fn render_selection(
    graph: &EvidenceGraph,
    lock: &elench_core::ContextLock,
    generation: Option<u64>,
) -> Result<crate::selection::Render, LocalError> {
    State::restore(graph.clone())?
        .render_local(lock, generation)?
        .render()
}
