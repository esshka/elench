//! Indexed point reads. Operations on the graph load the original generation.

use elench_store::{IndexedValue, LocalIndex};
use serde::Deserialize;
use serde_json::value::RawValue;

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
/// Call load to access the full engine, including updates and manifests.
pub struct LazyLocalEngine {
    engine: LocalEngine,
    index: Option<LocalIndex>,
}

impl LocalEngine {
    /// Open only the saved read index when available. Legacy stores use
    /// normal recovery until the next local commit writes a complete index.
    pub fn open_lazy(path: impl AsRef<Path>) -> Result<LazyLocalEngine, LocalError> {
        let store = Store::open(path)?;
        let head = store.head_generation()?;
        let index = match head {
            Some(id) => store.local_index(id)?,
            None => None,
        };
        let engine = Self::from_store(store, head, index.is_some())?;
        Ok(LazyLocalEngine { engine, index })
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
            self.index = None;
        }
        Ok(&mut self.engine)
    }

    pub fn get(&mut self, key: &Key) -> Result<Option<Value>, LocalError> {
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
