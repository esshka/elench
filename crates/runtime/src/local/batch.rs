use super::index::IndexKey;
use super::{
    Arc, BTreeSet, Data, EdgeKind, Key, LocalEngine, LocalError, NodeId, Payload, State, Value,
};
use elench_core::{DerivedReplacement, GraphError, NodeKind, RecomputeTarget};

// Limit temporary keys on very large edits. A dependent read can force
// an earlier flush. Only independent top-level results can wait.
const UPDATE_LIMIT: usize = 16_384;

struct Frame {
    key: Key,
    // A nested scope cannot write this key. Keep its ID until finish.
    old: Option<NodeId>,
    inputs: BTreeSet<NodeId>,
    target: Option<RecomputeTarget>,
    try_hint: bool,
}

/// A transaction for nested calculations. A read belongs to the innermost
/// frame. The parent reads the result of its child, not all the child's inputs.
pub struct LocalBatch {
    tracker: Option<super::derivation::Tracker>,
    pub(super) sparse: Option<Box<super::sparse::Sparse>>,
    state: State,
    revision: Arc<()>,
    pub(super) time: i64,
    frames: Vec<Frame>,
    changed: bool,
    require_clean: bool,
    plan: Option<std::vec::IntoIter<RecomputeTarget>>,
    // Source fields cannot change after the batch starts. Keep one scalar
    // for repeated reads across outputs without retaining whole documents.
    last_field: Option<(Key, NodeId, Data)>,
    replacements: Vec<(IndexKey, NodeId)>,
    pending: Vec<DerivedReplacement>,
    // The output that a formula cannot continue without.
    pub(super) wanted: Option<Key>,
    // Outputs with no earlier version. No plan has them.
    created: Vec<Key>,
}

impl LocalBatch {
    pub(super) fn new(engine: &LocalEngine) -> Self {
        Self {
            tracker: super::derivation::Tracker::new(engine),
            sparse: None,
            state: engine.state.clone(),
            revision: Arc::clone(&engine.revision),
            time: engine.next,
            frames: Vec::new(),
            changed: false,
            require_clean: false,
            plan: None,
            last_field: None,
            replacements: Vec::new(),
            pending: Vec::new(),
            wanted: None,
            created: Vec::new(),
        }
    }

    pub(super) fn with_edits(
        engine: &LocalEngine,
        edits: Vec<super::Edit>,
        require_clean: bool,
    ) -> Result<(Self, Vec<Key>), LocalError> {
        engine.check_registry()?;
        let mut batch = Self::new(engine);
        batch.require_clean = require_clean;
        batch.changed = !edits.is_empty();
        let mut changed = Vec::with_capacity(edits.len());
        for super::Edit {
            key,
            value,
            resolved,
        } in edits
        {
            batch
                .state
                .fact(&key, Data::Value(value), batch.time, resolved)?;
            changed.push(key);
        }
        Ok((batch, changed))
    }

    /// Return the dirty outputs of this uncommitted state in dependency order.
    pub fn dirty(&self) -> Result<Vec<Key>, LocalError> {
        if self.pending.is_empty() {
            return self.state.dirty();
        }
        // A caller can inspect the batch between steps. Rebuild the
        // remaining order with the same edges as a dependent read.
        let mut state = self.state.clone();
        state
            .graph
            .replace_derived_batch(&mut self.pending.clone())?;
        state.dirty()
    }

    pub(super) fn calculate(
        &mut self,
        mut calculate: impl FnMut(&mut LocalBatch, &Key) -> Result<Value, LocalError>,
    ) -> Result<Vec<Key>, LocalError> {
        let mut processed = Vec::new();
        while let Some((key, needed)) = self.next_recompute()? {
            if needed {
                let value = calculate(self, &key)?;
                self.finish(value)?;
                processed.append(&mut self.created);
            }
            processed.push(key);
        }
        Ok(processed)
    }

    pub(super) fn commit(self, engine: &mut LocalEngine) -> Result<(), LocalError> {
        if self.sparse.is_some() {
            return Err(LocalError::StaleBatch);
        }
        if let Some((state, journal)) = self.finalize(engine)? {
            engine.save_with(state, journal.as_ref())?;
        }
        Ok(())
    }

    pub(super) fn finalize(
        mut self,
        engine: &LocalEngine,
    ) -> Result<Option<(State, Option<elench_store::Journal>)>, LocalError> {
        engine.check_registry()?;
        if !Arc::ptr_eq(&self.revision, &engine.revision) {
            return Err(LocalError::StaleBatch);
        }
        if !self.frames.is_empty() {
            return Err(LocalError::Invalid("unfinished calculation"));
        }
        self.flush()?;
        if self.require_clean && !self.state.graph.recompute_order().is_empty() {
            return Err(LocalError::Dirty);
        }
        Ok(self
            .changed
            .then_some((self.state, self.tracker.map(|t| t.journal))))
    }

    fn fetch(&mut self, key: &Key) -> Result<(), LocalError> {
        if let Some(sparse) = &mut self.sparse {
            sparse.fetch(&mut self.state, key)?;
        }
        Ok(())
    }

    fn track(&mut self, id: NodeId) {
        if let Some(frame) = self.frames.last_mut() {
            frame.inputs.insert(id);
        }
    }

    pub(super) fn input_count(&self) -> usize {
        self.frames.last().map_or(0, |frame| frame.inputs.len())
    }

    /// Forget the reads of the open calculation, because its formula starts again.
    pub(super) fn restart(&mut self) {
        if let Some(frame) = self.frames.last_mut() {
            frame.inputs.clear();
            frame.try_hint = frame.target.is_some();
        }
    }

    /// Read a value that does not become an input of the open calculation.
    pub(super) fn peek(&mut self, key: &Key) -> Result<Option<Value>, LocalError> {
        self.fetch(key)?;
        let Some(&id) = self.state.current.get(key) else {
            return Ok(None);
        };
        Ok(match self.state.payload(id)?.data {
            Data::Value(value) => Some(value),
            Data::Missing => None,
        })
    }

    pub(super) fn write(&mut self, key: &Key, value: Value) -> Result<(), LocalError> {
        self.state.fact(key, Data::Value(value), self.time, None)?;
        Ok(())
    }

    pub(super) fn read(&mut self, key: Key, default: Data) -> Result<Data, LocalError> {
        if self.frames.is_empty() {
            return Err(LocalError::Invalid("read outside a calculation"));
        }
        if let Some((cached, id, data)) = &self.last_field
            && *cached == key
        {
            let (id, data) = (*id, data.clone());
            self.track(id);
            return Ok(data);
        }
        self.fetch(&key)?;
        let id = if let Some(id) = self.state.current.get(&key) {
            *id
        } else {
            self.state.fact(&key, default, self.time, None)?.0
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
        if let Some(tracker) = &self.tracker {
            tracker.check()?;
        }
        if !matches!(key, Key::Output { name, .. } if !name.is_empty()) {
            return Err(LocalError::Invalid("expected a named output"));
        }
        if self.frames.iter().any(|frame| &frame.key == key) {
            return Err(LocalError::Invalid("cycle in local calculations"));
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), LocalError> {
        if !self.pending.is_empty() {
            let first = self.state.graph.len();
            self.state.graph.replace_derived_batch(&mut self.pending)?;
            self.state
                .current
                .replace_many(first, &mut self.replacements);
        }
        Ok(())
    }

    fn current_output(&mut self, key: &Key) -> Result<Option<NodeId>, LocalError> {
        self.fetch(key)?;
        let Some(slot) = self.state.current.resolve(key) else {
            return Ok(None);
        };
        let Some(id) = self.state.current.lookup(slot) else {
            return Ok(None);
        };
        // Pending targets are dirty until the group is published. A read
        // of any dirty result can introduce a dependency on this group.
        if !self.pending.is_empty() && self.state.is_dirty(id) {
            self.flush()?;
            return Ok(self.state.current.lookup(slot));
        }
        Ok(Some(id))
    }

    /// Read a clean result. Return None when the caller must run the function.
    /// If all direct inputs kept their IDs, stop propagation at this node.
    pub fn output(&mut self, key: &Key) -> Result<Option<Value>, LocalError> {
        self.check(key)?;
        // Try the old manifest once per scope. A changed branch falls
        // back to the current index and records the actual read.
        if let Some(target) = self.frames.last_mut().and_then(|frame| {
            if std::mem::take(&mut frame.try_hint) {
                frame.target
            } else {
                None
            }
        }) && let Some((id, node)) = self.state.graph.clean_output_input(target)
        {
            let payload: Payload = serde_json::from_str(&node.text)?;
            if payload.key == *key {
                let Data::Value(value) = payload.data else {
                    return Err(LocalError::InvalidStore);
                };
                if let Some(tracker) = &mut self.tracker {
                    tracker.remember_output(id, payload.key, &value);
                }
                self.track(id);
                return Ok(Some(value));
            }
        }
        let Some(id) = self.current_output(key)? else {
            return Ok(None);
        };
        let node = self.state.graph.get(id).ok_or(LocalError::InvalidStore)?;
        let payload: Payload = if matches!(node.kind, NodeKind::DerivedMemory { dirty: true, .. }) {
            match self.state.graph.clear_dirty(id) {
                Ok(()) => {
                    if let Some(t) = &mut self.tracker {
                        t.reuse(&self.state, id)?;
                    }
                    self.changed = true;
                }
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
        if let Some(tracker) = &self.tracker {
            tracker.check()?;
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
            // A calculation that read this output early has recorded it already.
            if let Some(t) = &mut self.tracker
                && t.journal
                    .pending(&serde_json::to_string(&payload.key)?)
                    .is_none()
            {
                t.reuse(&self.state, target.id())?;
            }
            self.changed = true;
        }
        Ok(Some((payload.key, calculate)))
    }

    fn start(&mut self, key: Key, old: Option<NodeId>, target: Option<RecomputeTarget>) {
        self.frames.push(Frame {
            key,
            old,
            inputs: BTreeSet::new(),
            target,
            try_hint: target.is_some(),
        });
    }

    /// Commit to this batch only. Equal values still receive a new manifest.
    pub fn finish(&mut self, value: Value) -> Result<NodeId, LocalError> {
        let frame = self
            .frames
            .last()
            .ok_or(LocalError::Invalid("no open calculation"))?;
        let key = frame.key.clone();
        let mut inputs: Vec<_> = frame.inputs.iter().copied().collect();
        if inputs.is_empty() {
            return Err(GraphError::EmptyManifest.into());
        }
        let payload = Payload {
            key: key.clone(),
            data: Data::Value(value),
        };
        let text = serde_json::to_string(&payload)?;
        let old = frame.old;
        if let Some(tracker) = &mut self.tracker {
            let Data::Value(value) = &payload.data else {
                unreachable!()
            };
            let equal =
                old.is_some_and(|id| self.state.graph.get(id).is_some_and(|n| n.text == text));
            tracker.capture(&self.state, &key, value, &mut inputs, false, equal)?;
        }
        let graph = &mut self.state.graph;
        let id = if let Some(id) = old.filter(|id| graph.get(*id).is_some_and(|n| n.text == text)) {
            graph.replace_manifest(id, &inputs)?;
            graph.clear_dirty(id)?;
            id
        } else if let Some(target) = frame.target {
            let item = DerivedReplacement::new(target, text, self.time, inputs);
            let id = item.id();
            let index_key = self
                .state
                .current
                .output_key(target.position())
                .ok_or(LocalError::InvalidStore)?;
            self.pending.push(item);
            self.replacements.push((index_key, id));
            if self.pending.len() == UPDATE_LIMIT {
                self.flush()?;
            }
            id
        } else {
            let id = graph.insert_derived(text, self.time, &inputs)?;
            if let Some(old) = old {
                graph.add_edge(id, old, EdgeKind::Supersedes)?;
            }
            self.state.current.insert(&key, id, graph.len() - 1);
            if old.is_none() {
                self.created.push(key);
            }
            id
        };
        self.changed = true;
        self.frames.pop();
        self.track(id);
        Ok(id)
    }
}
