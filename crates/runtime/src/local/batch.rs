use super::{
    Arc, BTreeSet, Data, EdgeKind, Key, LocalEngine, LocalError, NodeId, Payload, State, Value,
};
use elench_core::GraphError;

struct Frame {
    key: Key,
    // A nested scope cannot write this key. Keep its ID until finish.
    old: Option<NodeId>,
    inputs: BTreeSet<NodeId>,
}

/// A transaction for nested calculations. A read belongs to the innermost
/// frame. The parent reads the result of its child, not all the child's inputs.
pub struct LocalBatch {
    state: State,
    revision: Arc<()>,
    time: i64,
    frames: Vec<Frame>,
    changed: bool,
    require_clean: bool,
}

impl LocalBatch {
    pub(super) fn new(engine: &LocalEngine) -> Self {
        Self {
            state: engine.state.clone(),
            revision: Arc::clone(&engine.revision),
            time: engine.next,
            frames: Vec::new(),
            changed: false,
            require_clean: false,
        }
    }

    pub(super) fn with_edits(
        engine: &LocalEngine,
        edits: Vec<(Key, Value)>,
        require_clean: bool,
    ) -> Result<(Self, Vec<Key>), LocalError> {
        let mut batch = Self::new(engine);
        batch.require_clean = require_clean;
        batch.changed = !edits.is_empty();
        let mut changed = Vec::with_capacity(edits.len());
        for (key, value) in edits {
            batch
                .state
                .fact(key.clone(), Data::Value(value), batch.time)?;
            changed.push(key);
        }
        Ok((batch, changed))
    }

    /// Return the dirty outputs of this uncommitted state in dependency order.
    pub fn dirty(&self) -> Result<Vec<Key>, LocalError> {
        self.state.dirty()
    }

    pub(super) fn commit(self, engine: &mut LocalEngine) -> Result<(), LocalError> {
        if !Arc::ptr_eq(&self.revision, &engine.revision) {
            return Err(LocalError::StaleBatch);
        }
        if !self.frames.is_empty() {
            return Err(LocalError::Invalid("unfinished calculation"));
        }
        if self.require_clean && !self.state.graph.recompute_order().is_empty() {
            return Err(LocalError::Dirty);
        }
        if self.changed {
            engine.save(self.state)?;
        }
        Ok(())
    }

    fn track(&mut self, id: NodeId) {
        if let Some(frame) = self.frames.last_mut() {
            frame.inputs.insert(id);
        }
    }

    fn read(&mut self, key: Key, default: Data) -> Result<Data, LocalError> {
        if self.frames.is_empty() {
            return Err(LocalError::Invalid("read outside a calculation"));
        }
        let id = if let Some(id) = self.state.current.get(&key) {
            *id
        } else {
            self.state.fact(key, default, self.time)?
        };
        self.track(id);
        Ok(self.state.payload(id)?.data)
    }

    /// A failed lookup is also a dependency. A JSON null is a present value.
    pub fn field(
        &mut self,
        document: &str,
        record: &str,
        field: &str,
    ) -> Result<Option<Value>, LocalError> {
        if document.is_empty() || record.is_empty() || field.is_empty() {
            return Err(LocalError::Invalid("empty document, record or field"));
        }
        Ok(
            match self.read(Key::field(document, record, field), Data::Missing)? {
                Data::Value(v) => Some(v),
                Data::Missing => None,
            },
        )
    }

    pub fn keys(&mut self, document: &str) -> Result<Vec<String>, LocalError> {
        if document.is_empty() {
            return Err(LocalError::Invalid("empty document"));
        }
        match self.read(Key::rows(document), Data::Value(Value::Array(vec![])))? {
            Data::Value(v) => Ok(serde_json::from_value(v)?),
            Data::Missing => Err(LocalError::InvalidStore),
        }
    }

    fn check(&self, key: &Key) -> Result<(), LocalError> {
        if !matches!(key, Key::Output { name, .. } if !name.is_empty()) {
            return Err(LocalError::Invalid("expected a named output"));
        }
        if self.frames.iter().any(|frame| &frame.key == key) {
            return Err(LocalError::Invalid("cycle in local calculations"));
        }
        Ok(())
    }

    fn reusable(&mut self, id: NodeId) -> Result<bool, LocalError> {
        if self.state.is_dirty(id) {
            match self.state.graph.clear_dirty(id) {
                Ok(()) => self.changed = true,
                Err(GraphError::StaleDependency { .. }) => return Ok(false),
                Err(e) => return Err(e.into()),
            }
        }
        Ok(true)
    }

    /// Read a clean result. Return None when the caller must run the function.
    /// If all direct inputs kept their IDs, stop propagation at this node.
    pub fn output(&mut self, key: &Key) -> Result<Option<Value>, LocalError> {
        self.check(key)?;
        let Some(&id) = self.state.current.get(key) else {
            return Ok(None);
        };
        if !self.reusable(id)? {
            return Ok(None);
        }
        self.track(id);
        match self.state.payload(id)?.data {
            Data::Value(value) => Ok(Some(value)),
            Data::Missing => Err(LocalError::InvalidStore),
        }
    }

    /// Start a missing or dirty result. Use finish to close its read scope.
    pub fn begin(&mut self, key: Key) -> Result<(), LocalError> {
        self.check(&key)?;
        let old = self.state.current.get(&key).copied();
        if old.is_some_and(|id| !self.state.is_dirty(id)) {
            return Err(LocalError::Invalid("output is already current"));
        }
        self.start(key, old);
        Ok(())
    }

    // Check the cache and start a scope with one lookup. A nested
    // calculation can already have refreshed this output.
    pub(super) fn begin_refresh(&mut self, key: &Key) -> Result<bool, LocalError> {
        self.check(key)?;
        let id = *self
            .state
            .current
            .get(key)
            .ok_or(LocalError::InvalidStore)?;
        if self.reusable(id)? {
            return Ok(false);
        }
        self.start(key.clone(), Some(id));
        Ok(true)
    }

    fn start(&mut self, key: Key, old: Option<NodeId>) {
        self.frames.push(Frame {
            key,
            old,
            inputs: BTreeSet::new(),
        });
    }

    /// Commit to this batch only. Equal values still receive a new manifest.
    pub fn finish(&mut self, value: Value) -> Result<NodeId, LocalError> {
        let frame = self
            .frames
            .last()
            .ok_or(LocalError::Invalid("no open calculation"))?;
        let key = frame.key.clone();
        let inputs: Vec<_> = frame.inputs.iter().copied().collect();
        if inputs.is_empty() {
            return Err(GraphError::EmptyManifest.into());
        }
        let text = serde_json::to_string(&Payload {
            key: key.clone(),
            data: Data::Value(value),
        })?;
        let old = frame.old;
        let graph = &mut self.state.graph;
        let id = if let Some(id) = old.filter(|id| graph.get(*id).is_some_and(|n| n.text == text)) {
            graph.replace_manifest(id, &inputs)?;
            graph.clear_dirty(id)?;
            id
        } else {
            let id = graph.insert_derived(text, self.time, &inputs)?;
            if let Some(old) = old {
                graph.add_edge(id, old, EdgeKind::Supersedes)?;
            }
            self.state.current.insert(key, id);
            id
        };
        self.changed = true;
        self.frames.pop();
        self.track(id);
        Ok(id)
    }
}
