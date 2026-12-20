use super::{
    Arc, BTreeSet, Data, EdgeKind, Key, LocalEngine, LocalError, NodeId, Payload, State, Value,
};
use elench_core::{GraphError, NodeKind, RecomputeTarget};

// Limit temporary keys on very large edits. A dependent read can force
// an earlier flush. The graph always receives changes immediately.
const UPDATE_LIMIT: usize = 16_384;

struct Frame {
    key: Key,
    // A nested scope cannot write this key. Keep its ID until finish.
    old: Option<NodeId>,
    inputs: BTreeSet<NodeId>,
    hint: Option<RecomputeTarget>,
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
    plan: Option<std::vec::IntoIter<RecomputeTarget>>,
    // Source fields cannot change after the batch starts. Keep one scalar
    // for repeated reads across outputs without retaining whole documents.
    last_field: Option<(Key, NodeId, Data)>,
    replacements: Vec<(Key, NodeId)>,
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
            plan: None,
            last_field: None,
            replacements: Vec::new(),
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

    pub(super) fn commit(mut self, engine: &mut LocalEngine) -> Result<(), LocalError> {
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
            self.flush();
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
        if let Some((cached, id, data)) = &self.last_field {
            if *cached == key {
                let (id, data) = (*id, data.clone());
                self.track(id);
                return Ok(data);
            }
        }
        let id = if let Some(id) = self.state.current.get(&key) {
            *id
        } else {
            self.state.fact(key.clone(), default, self.time)?
        };
        self.track(id);
        let data = self.state.payload(id)?.data;
        if self.plan.is_some()
            && matches!(
                data,
                Data::Missing | Data::Value(Value::Number(_) | Value::Bool(_) | Value::Null)
            )
        {
            self.last_field = Some((key, id, data.clone()));
        }
        Ok(data)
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

    fn flush(&mut self) {
        if !self.replacements.is_empty() {
            self.state.current.replace_many(&mut self.replacements);
        }
    }

    fn current_output(&mut self, key: &Key) -> Result<Option<NodeId>, LocalError> {
        let Some(&id) = self.state.current.get(key) else {
            return Ok(None);
        };
        if !self.replacements.is_empty() && self.state.graph.is_superseded(id)? {
            self.flush();
            return Ok(self.state.current.get(key).copied());
        }
        Ok(Some(id))
    }

    /// Read a clean result. Return None when the caller must run the function.
    /// If all direct inputs kept their IDs, stop propagation at this node.
    pub fn output(&mut self, key: &Key) -> Result<Option<Value>, LocalError> {
        self.check(key)?;
        // Try the old manifest once per scope. A changed branch falls
        // back to the current index and records the actual read.
        if let Some(target) = self.frames.last_mut().and_then(|frame| frame.hint.take()) {
            if let Some((id, node)) = self.state.graph.clean_output_input(target) {
                let payload: Payload = serde_json::from_str(&node.text)?;
                if payload.key == *key {
                    let Data::Value(value) = payload.data else {
                        return Err(LocalError::InvalidStore);
                    };
                    self.track(id);
                    return Ok(Some(value));
                }
            }
        }
        let Some(id) = self.current_output(key)? else {
            return Ok(None);
        };
        let node = self.state.graph.get(id).ok_or(LocalError::InvalidStore)?;
        let payload: Payload = if matches!(node.kind, NodeKind::DerivedMemory { dirty: true, .. }) {
            match self.state.graph.clear_dirty(id) {
                Ok(()) => self.changed = true,
                Err(GraphError::StaleDependency { .. }) => return Ok(None),
                Err(e) => return Err(e.into()),
            }
            self.state.payload(id)?
        } else {
            serde_json::from_str(&node.text)?
        };
        self.track(id);
        match payload.data {
            Data::Value(value) => Ok(Some(value)),
            Data::Missing => Err(LocalError::InvalidStore),
        }
    }

    /// Start a missing or dirty result. Use finish to close its read scope.
    pub fn begin(&mut self, key: Key) -> Result<(), LocalError> {
        self.check(&key)?;
        let old = self.current_output(&key)?;
        if old.is_some_and(|id| !self.state.is_dirty(id)) {
            return Err(LocalError::Invalid("output is already current"));
        }
        self.start(key, old, None);
        Ok(())
    }

    /// Plan the batch on the first call. A true flag opens a read scope.
    /// Call finish with its value before requesting the next output.
    /// A false flag means the output is already current.
    pub fn next_recompute(&mut self) -> Result<Option<(Key, bool)>, LocalError> {
        if !self.frames.is_empty() {
            return Err(LocalError::Invalid("unfinished calculation"));
        }
        self.require_clean = true;
        let plan = self
            .plan
            .get_or_insert_with(|| self.state.graph.recompute_batch().into_iter());
        let Some(target) = plan.next() else {
            return Ok(None);
        };
        let (node, calculate) = self.state.graph.prepare_recompute(target)?;
        let payload: Payload = serde_json::from_str(&node.text)?;
        self.check(&payload.key)?;
        if calculate {
            self.start(payload.key.clone(), Some(target.id()), Some(target));
        } else {
            self.changed = true;
        }
        Ok(Some((payload.key, calculate)))
    }

    fn start(&mut self, key: Key, old: Option<NodeId>, hint: Option<RecomputeTarget>) {
        self.frames.push(Frame {
            key,
            old,
            inputs: BTreeSet::new(),
            hint,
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
            if self.plan.is_some() && old.is_some() && self.frames.len() == 1 {
                self.replacements.push((key, id));
                if self.replacements.len() == UPDATE_LIMIT {
                    self.flush();
                }
            } else {
                self.state.current.insert(key, id);
            }
            id
        };
        self.changed = true;
        self.frames.pop();
        self.track(id);
        Ok(id)
    }
}
