//! Indexed local reads and full graph recovery.

use elench_store::{AdjacencyIndex, IndexedValue, LocalIndex};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::sync::Arc;

use super::{Data, Key, LocalEngine, LocalError, NodeKind, Path, State, Store, Value};

#[derive(Deserialize)]
struct Row<'a> {
    #[serde(borrow)]
    key: &'a RawValue,
    #[serde(borrow)]
    data: &'a RawValue,
}

// A zero-length value marks a dirty output. JSON null and the missing
// field marker both have nonempty representations.
pub(super) fn project(node: &elench_core::Node) -> Option<(&[u8], &[u8])> {
    let row: Row<'_> = serde_json::from_str(&node.text).ok()?;
    let data = if matches!(node.kind, NodeKind::DerivedMemory { dirty: true, .. }) {
        &[][..]
    } else {
        row.data.get().as_bytes()
    };
    Some((row.key.get().as_bytes(), data))
}

/// An exclusive local handle that reads fields and cached outputs by key.
/// Small patches can stay on disk. Call load for full graph operations.
pub struct LazyLocalEngine {
    pub(super) engine: LocalEngine,
    pub(super) index: Option<Arc<LocalIndex>>,
    pub(super) links: Option<Arc<AdjacencyIndex>>,
}

impl LocalEngine {
    /// Open only the saved read index when available. Legacy stores use
    /// normal recovery until the next local commit writes a complete index.
    pub fn open_lazy(path: impl AsRef<Path>) -> Result<LazyLocalEngine, LocalError> {
        Self::open_lazy_with_mode(path, false)
    }
    pub fn open_lazy_with_mode(
        path: impl AsRef<Path>,
        strict: bool,
    ) -> Result<LazyLocalEngine, LocalError> {
        let store = if strict {
            Store::open_strict(path)?
        } else {
            Store::open(path)?
        };
        Self::lazy(store)
    }

    /// As `open_lazy_with_mode`, but a different process can read the file at the same time
    /// with `StoreReader`. Each commit is slower.
    pub fn open_lazy_shared(
        path: impl AsRef<Path>,
        strict: bool,
    ) -> Result<LazyLocalEngine, LocalError> {
        Self::lazy(Store::open_shared(path, strict)?)
    }

    fn lazy(store: Store) -> Result<LazyLocalEngine, LocalError> {
        let head = store.head_generation()?;
        let index = match head {
            Some(id) => store.local_index(id)?,
            None => None,
        };
        let engine = Self::from_store(store, head, index.is_some())?;
        Ok(LazyLocalEngine {
            engine,
            index: index.map(Arc::new),
            links: None,
        })
    }
}

impl LazyLocalEngine {
    #[must_use]
    pub fn head_generation(&self) -> Option<u64> {
        self.engine.head_generation()
    }

    #[must_use]
    pub fn is_loaded(&self) -> bool {
        self.index.is_none()
    }

    /// Keep the index available if graph recovery fails.
    pub fn load(&mut self) -> Result<&mut LocalEngine, LocalError> {
        if self.index.is_some() {
            let id = self.engine.head.ok_or(LocalError::InvalidStore)?;
            let next = LocalEngine::next_generation(&self.engine.store)?;
            let state = State::restore(self.engine.store.generation(id)?.graph)?;
            self.engine.state = state;
            self.engine.next = next;
            self.engine.revision = Arc::new(());
            self.index = None;
            self.links = None;
        }
        Ok(&mut self.engine)
    }

    pub(super) fn links(&mut self) -> Result<Option<Arc<AdjacencyIndex>>, LocalError> {
        if self.index.is_some() && self.links.is_none() {
            let head = self.engine.head.ok_or(LocalError::InvalidStore)?;
            self.links = self.engine.store.adjacency_index(head)?.map(Arc::new);
        }
        Ok(self.links.clone())
    }

    /// Read the direct inputs in the same order as the graph.
    pub fn manifest(&mut self, key: &Key) -> Result<Vec<Key>, LocalError> {
        if let Some(links) = self.links()?
            && let Some(row) = self
                .engine
                .store
                .adjacency(&links, &serde_json::to_vec(key)?)?
            && let Ok(mut keys) = row
                .inputs
                .iter()
                .map(|k| serde_json::from_slice(k))
                .collect::<Result<Vec<Key>, _>>()
        {
            keys.retain(super::formula::visible);
            return Ok(keys);
        }
        self.load()?.manifest(key)
    }

    pub fn get(&mut self, key: &Key) -> Result<Option<Value>, LocalError> {
        if matches!(key, Key::Output { .. }) {
            self.engine.check_registry()?;
        }
        if let Some(index) = &self.index {
            let bytes = serde_json::to_vec(key)?;
            match self.engine.store.indexed_value(index, &bytes)? {
                IndexedValue::Missing => return Ok(None),
                IndexedValue::Value(bytes) if bytes.is_empty() => return Err(LocalError::Dirty),
                IndexedValue::Value(bytes) => match serde_json::from_slice(&bytes) {
                    Ok(Data::Value(value)) => return Ok(Some(value)),
                    Ok(Data::Missing) => return Ok(None),
                    Err(_) => {}
                },
                IndexedValue::Unavailable => {}
            }
        }
        self.load()?.get(key)
    }
}
