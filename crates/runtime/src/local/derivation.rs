//! Strict local registration, private guards and direct evidence.
use super::{
    Arc, BTreeMap, Data, EdgeKind, Key, LazyLocalEngine, LocalEngine, LocalError, NodeId, State,
    Store, Value, formula,
};
use elench_core::derivation::{
    Build, BuildRecord, Decision, DerivationSpec, InputRef, Observed, ReadKind, RecordId, SpecId,
    Value as Typed,
};
use elench_store::{Journal, RecordReader};
use std::sync::Weak;
type Result<T> = std::result::Result<T, LocalError>;

pub(super) fn typed(value: &Value) -> Typed {
    match value {
        Value::Null => Typed::Null,
        Value::Bool(v) => Typed::Bool(*v),
        Value::Number(v) => {
            if let Some(n) = v.as_i64() {
                Typed::I64(n)
            } else if let Some(n) = v.as_u64() {
                Typed::U64(n)
            } else {
                Typed::F64(v.as_f64().expect("finite JSON number"))
            }
        }
        Value::String(v) => Typed::Text(v.clone()),
        Value::Array(items) => Typed::Array(items.iter().map(typed).collect()),
        Value::Object(map) => Typed::Map(map.iter().map(|(k, v)| (k.clone(), typed(v))).collect()),
    }
}

pub(super) fn guard(name: &str) -> Key {
    Key::field("", name, "spec")
}

#[derive(Default, Clone)]
pub(super) struct Registry {
    saved: BTreeMap<String, SpecId>,
    registered: BTreeMap<String, (SpecId, DerivationSpec)>,
    imported: bool,
    ready: bool,
}

impl Registry {
    pub(super) fn open(
        store: &Store,
        head: Option<u64>,
        prior: Option<&Self>,
    ) -> Result<Option<Arc<Self>>> {
        if !store.is_strict() {
            return Ok(None);
        }
        let mut registry = Self::default();
        if let Some(id) = head {
            let info = store.revision_header(id)?;
            registry.imported = info.imported;
            for (name, spec) in info.definitions {
                if let Some(key) = name.strip_prefix("callback:") {
                    registry.saved.insert(key.into(), spec);
                }
            }
        }
        if let Some(old) = prior {
            registry.registered.clone_from(&old.registered);
        }
        registry.validate();
        Ok(Some(Arc::new(registry)))
    }

    fn validate(&mut self) {
        self.ready = !self.imported
            && self.saved.len() == self.registered.len()
            && self.saved.iter().all(|(name, id)| {
                self.registered
                    .get(name)
                    .is_some_and(|(active, _)| active == id)
            });
    }

    pub(super) fn check(&self) -> Result<()> {
        if self.ready {
            Ok(())
        } else {
            Err(LocalError::Definitions)
        }
    }
}

impl LocalEngine {
    pub(super) fn check_registry(&self) -> Result<()> {
        if let Some(reg) = &self.registry {
            reg.check()?;
        }
        Ok(())
    }

    /// Declare the resolved artifact for this process. No store write occurs.
    pub fn register_definition(&mut self, spec: DerivationSpec) -> Result<()> {
        if spec.name.is_empty() || spec.version.is_empty() || spec.kind.is_empty() {
            return Err(LocalError::Invalid(
                "expected a named and versioned definition",
            ));
        }
        let reg = Arc::make_mut(
            self.registry
                .as_mut()
                .ok_or(LocalError::Invalid("strict mode required"))?,
        );
        let id = spec.id()?;
        if reg
            .registered
            .get(&spec.name)
            .is_some_and(|(old, _)| *old == id)
        {
            return Ok(());
        }
        reg.registered.insert(spec.name.clone(), (id, spec));
        reg.validate();
        self.revision = Arc::new(());
        Ok(())
    }

    pub(super) fn callback_name(&self, name: &str) -> bool {
        self.registry
            .as_ref()
            .is_some_and(|r| r.registered.contains_key(name))
    }

    /// Commit all changed definitions together. Each old guard reaches
    /// every argument instance, including results that no caller opened.
    pub fn sync_definitions(&mut self) -> Result<Option<u64>> {
        let Some(registry) = self.registry.as_deref() else {
            return Err(LocalError::Invalid("strict mode required"));
        };
        if registry.ready {
            return Ok(self.head);
        }
        let mut reg = registry.clone();
        if reg
            .saved
            .keys()
            .any(|key| !reg.registered.contains_key(key))
        {
            return Err(LocalError::Definitions);
        }
        // A name cannot refer to a callback and an MCP formula at once.
        // The two producer types have different registration contracts.
        for key in self.state.current.output_keys() {
            if let Key::Output { name, .. } = &key
                && reg.registered.contains_key(name)
                && self
                    .state
                    .current
                    .get(&formula::definition(&key)?)
                    .is_some()
            {
                return Err(LocalError::Invalid("the name belongs to a stored formula"));
            }
        }
        if reg
            .registered
            .keys()
            .any(|name| formula::is_rule(&self.state, name))
        {
            return Err(LocalError::Invalid("the name belongs to a stored formula"));
        }
        let mut state = self.state.clone();
        let mut journal = Journal::new(self.head);
        if reg.imported {
            // Attach an unknown guard to every old output and supersede
            // it once. No current spec is attributed to a prior value.
            let marker = Key::field("", "import", "unverified");
            let (unknown, _) = state.fact(&marker, Data::Missing, self.next, None)?;
            for key in state.current.output_keys() {
                let Key::Output { name, .. } = &key else {
                    unreachable!()
                };
                if !reg.registered.contains_key(name)
                    && state.current.get(&formula::definition(&key)?).is_none()
                {
                    return Err(LocalError::Definitions);
                }
                let output = *state.current.get(&key).ok_or(LocalError::InvalidStore)?;
                state.graph.add_edge(output, unknown, EdgeKind::DependsOn)?;
            }
            state.fact(&marker, Data::Value(Value::Bool(true)), self.next, None)?;
            reg.imported = false;
        }
        for (name, (id, spec)) in &reg.registered {
            if reg.saved.get(name) == Some(id) {
                continue;
            }
            state.fact(
                &guard(name),
                Data::Value(Value::String(id.to_string())),
                self.next,
                None,
            )?;
            journal.define(format!("callback:{name}"), spec)?;
            reg.saved.insert(name.clone(), *id);
        }
        reg.validate();
        self.save_with(state, Some(&journal))?;
        self.registry = Some(Arc::new(reg));
        Ok(self.head)
    }

    /// The record of the last committed execution, including a dirty result.
    pub fn record_id(&self, key: &Key) -> Result<Option<RecordId>> {
        if let Some(head) = self.head
            && self.registry.is_some()
        {
            return Ok(self.store.record_id(head, &serde_json::to_string(key)?)?);
        }
        Ok(None)
    }
}

impl LazyLocalEngine {
    pub fn register_definition(&mut self, spec: DerivationSpec) -> Result<()> {
        self.engine.register_definition(spec)
    }
    pub fn sync_definitions(&mut self) -> Result<Option<u64>> {
        if self.engine.registry.as_ref().is_some_and(|r| r.ready) {
            return Ok(self.head_generation());
        }
        self.load()?.sync_definitions()
    }
    pub fn record_id(&self, key: &Key) -> Result<Option<RecordId>> {
        self.engine.record_id(key)
    }
}

pub(super) fn formula_definition(output: &str, expr: &Value) -> Result<DerivationSpec> {
    Ok(DerivationSpec {
        name: output.into(),
        kind: "formula".into(),
        version: "1".into(),
        interface: "json".into(),
        output_schema: "json".into(),
        implementation: typed(expr).id()?,
        configuration: typed(expr),
        environment: Typed::Null,
        runtime: "local".into(),
        dependency_policy: "direct".into(),
        evaluator: "1".into(),
    })
}

pub(super) struct Tracker {
    store: Weak<Store>,
    parent: Option<u64>,
    registry: Arc<Registry>,
    pub journal: Journal,
    reader: Option<Box<RecordReader>>,
    // One immutable source and one output hint per batch. Resolve the
    // output record at finish because the evidence can change in place.
    source: Option<(NodeId, InputRef)>,
    output: Option<(NodeId, super::Payload)>,
}

impl Tracker {
    pub fn new(engine: &LocalEngine) -> Option<Self> {
        Some(Self {
            store: Arc::downgrade(&engine.store),
            parent: engine.head,
            registry: engine.registry.clone()?,
            journal: Journal::new(engine.head),
            reader: None,
            source: None,
            output: None,
        })
    }

    pub fn check(&self) -> Result<()> {
        self.registry.check()
    }

    fn previous(&mut self, name: &str) -> Result<Option<RecordId>> {
        if self.reader.is_none() {
            let store = self.store.upgrade().ok_or(LocalError::StaleBatch)?;
            let parent = self.parent.ok_or(LocalError::InvalidStore)?;
            self.reader = Some(Box::new(store.record_reader(parent)?));
        }
        Ok(self
            .reader
            .as_ref()
            .ok_or(LocalError::InvalidStore)?
            .get(name)?)
    }

    fn prior(&mut self, name: &str) -> Result<RecordId> {
        self.previous(name)?.ok_or(LocalError::InvalidStore)
    }

    pub(super) fn remember_output(&mut self, id: NodeId, key: Key, value: &Value) {
        if matches!(value, Value::Number(_) | Value::Bool(_) | Value::Null) {
            self.output = Some((
                id,
                super::Payload {
                    key,
                    data: Data::Value(value.clone()),
                },
            ));
        }
    }

    fn input(&mut self, input: super::Payload, id: NodeId) -> Result<InputRef> {
        let key = serde_json::to_string(&input.key)?;
        let (kind, observed) = match input.key {
            Key::Field { .. } => (ReadKind::Field, Observed::Node(id)),
            Key::Rows { .. } => (ReadKind::Membership, Observed::Node(id)),
            Key::Output { .. } => {
                let record = if let Some(record) = self.journal.pending(&key) {
                    record
                } else {
                    self.prior(&key)?
                };
                (ReadKind::Output, Observed::Record(record))
            }
        };
        Ok(InputRef {
            key: Typed::Text(key),
            kind,
            observed,
            value: match input.data {
                Data::Missing => None,
                Data::Value(value) => Some(typed(&value).id()?),
            },
            position: None,
            origin: "tracked".into(),
        })
    }

    fn formula_spec(&mut self, output: &str, expr: &Value) -> Result<SpecId> {
        let spec = formula_definition(output, expr)?;
        Ok(self.journal.define(format!("formula:{output}"), &spec)?)
    }

    pub fn capture(
        &mut self,
        state: &State,
        key: &Key,
        value: &Value,
        inputs: &mut Vec<NodeId>,
        reuse: bool,
        equal: bool,
    ) -> Result<()> {
        self.check()?;
        let Key::Output { name, arg } = key else {
            return Err(LocalError::InvalidStore);
        };
        let output = serde_json::to_string(key)?;
        let mut material = Vec::with_capacity(inputs.len());
        let mut formula_id = None;
        for &id in inputs.iter() {
            if let Some((cached, input)) = &self.source
                && id == *cached
            {
                material.push(input.clone());
                continue;
            }
            let input = if self
                .output
                .as_ref()
                .is_some_and(|(cached, _)| id == *cached)
            {
                self.output.take().ok_or(LocalError::InvalidStore)?.1
            } else {
                state.payload(id)?
            };
            if formula::visible(&input.key) {
                let input = self.input(input, id)?;
                if matches!(input.kind, ReadKind::Field) {
                    self.source = Some((id, input.clone()));
                }
                material.push(input);
            } else if input.key == formula::definition(key)? {
                let Data::Value(expr) = input.data else {
                    return Err(LocalError::InvalidStore);
                };
                formula_id = Some(self.formula_spec(&output, &expr)?);
            }
        }
        let spec = if let Some(id) = formula_id {
            id
        } else {
            let id = *self
                .registry
                .saved
                .get(name)
                .ok_or(LocalError::Definitions)?;
            let guard = *state
                .current
                .get(&guard(name))
                .ok_or(LocalError::Definitions)?;
            if !inputs.contains(&guard) {
                inputs.push(guard);
            }
            id
        };
        let args = arg.as_ref().map_or(Typed::Null, |s| Typed::Text(s.clone()));
        let build = Build {
            spec,
            output: Typed::Text(output.clone()),
            arguments: args,
            inputs: material,
        };
        let decision = if reuse {
            Decision::Reused(self.prior(&output)?)
        } else if equal {
            self.previous(&output)?
                .map_or(Decision::Executed, Decision::EqualValue)
        } else {
            Decision::Executed
        };
        let record = BuildRecord {
            build,
            value: typed(value).id()?,
            decision,
            receipts: vec![],
        };
        self.journal.record(output, &record)?;
        Ok(())
    }

    pub fn reuse(&mut self, state: &State, id: NodeId) -> Result<()> {
        let payload = state.payload(id)?;
        let Data::Value(value) = payload.data else {
            return Err(LocalError::InvalidStore);
        };
        self.capture(
            state,
            &payload.key,
            &value,
            &mut state.graph.manifest(id)?,
            true,
            false,
        )
    }
}
