//! Stage small edits in a graph of live nodes. A clean generation has
//! no live edges to obsolete inputs. Keep historical links outside this
//! graph and add them back when the store writes the delta.

use elench_core::GraphBase;
use elench_store::{Adjacency, AdjacencyIndex, IndexedValue, LocalIndex, LocalPatch};
use std::sync::Weak;

use super::{
    Arc, BTreeMap, BTreeSet, Changes, Edit, Key, LazyLocalEngine, LocalBatch, LocalEngine,
    LocalError, NodeId, Recomputed, Records, SOURCE, State, Store, Value, lazy,
};

// Bound random reads before a calculation starts. Larger walks use the
// full engine. Once application code runs, never restart a calculation.
const LIMIT: usize = 4096;

pub(super) struct Sparse {
    store: Weak<Store>,
    values: Arc<LocalIndex>,
    links: Arc<AdjacencyIndex>,
    previous: BTreeMap<NodeId, NodeId>,
    pub(super) base: Option<GraphBase>,
}

// Preserve the exact stored number representation when rebuilding a node ID.
#[derive(serde::Serialize)]
struct Encoded<'a> {
    key: &'a Key,
    data: &'a serde_json::value::RawValue,
}

enum Load {
    Read(Key),
    Insert(Key, String, Adjacency, Vec<Key>),
}

impl Sparse {
    // Load ancestors in dependency order. A new input can be outside the
    // original manifest. Use a stack so a deep chain needs no recursion.
    pub(super) fn fetch(&mut self, state: &mut State, key: &Key) -> Result<(), LocalError> {
        if state.current.get(key).is_some() {
            return Ok(());
        }
        let store = self.store.upgrade().ok_or(LocalError::StaleBatch)?;
        let mut pending = vec![Load::Read(key.clone())];
        let mut visiting = BTreeSet::new();
        while let Some(step) = pending.pop() {
            match step {
                Load::Read(input) => {
                    if state.current.get(&input).is_some() {
                        continue;
                    }
                    if !visiting.insert(input.clone())
                        || (self.base.is_none() && state.graph.len() + pending.len() >= LIMIT)
                    {
                        return Err(LocalError::InvalidStore);
                    }
                    let bytes = serde_json::to_vec(&input)?;
                    let value = match store.indexed_value(&self.values, &bytes)? {
                        IndexedValue::Missing if input == *key => return Ok(()),
                        IndexedValue::Value(data) if !data.is_empty() => data,
                        _ => return Err(LocalError::InvalidStore),
                    };
                    let row = store
                        .adjacency(&self.links, &bytes)?
                        .ok_or(LocalError::InvalidStore)?;
                    let inputs = row
                        .inputs
                        .iter()
                        .map(|bytes| serde_json::from_slice::<Key>(bytes))
                        .collect::<Result<Vec<_>, _>>()?;
                    let text = serde_json::to_string(&Encoded {
                        key: &input,
                        data: serde_json::from_slice(&value)?,
                    })?;
                    let children = inputs.clone();
                    pending.push(Load::Insert(input, text, row, inputs));
                    pending.extend(children.into_iter().map(Load::Read));
                }
                Load::Insert(input, text, row, inputs) => {
                    visiting.remove(&input);
                    let id = if matches!(input, Key::Output { .. }) {
                        let deps = inputs
                            .iter()
                            .map(|k| {
                                state
                                    .current
                                    .get(k)
                                    .copied()
                                    .ok_or(LocalError::InvalidStore)
                            })
                            .collect::<Result<Vec<_>, _>>()?;
                        state.graph.insert_derived(text, row.timestamp, &deps)?
                    } else {
                        state.graph.insert_fact(text, SOURCE, row.timestamp, 1.0)?
                    };
                    if let Some(old) = row.previous {
                        self.previous.insert(id, old);
                    }
                    state.current.insert(&input, id, state.graph.len() - 1);
                }
            }
        }
        Ok(())
    }

    fn expand(&mut self, engine: &mut LocalEngine, edits: &[Edit]) -> Result<(), LocalError> {
        let mut todo: Vec<_> = edits
            .iter()
            .map(|e| serde_json::to_vec(&e.key))
            .collect::<Result<_, _>>()?;
        let mut seen = BTreeSet::new();
        while let Some(input) = todo.pop() {
            if !seen.insert(input.clone()) {
                continue;
            }
            let users = engine
                .store
                .reader_candidates(&self.links, &input, LIMIT)?
                .ok_or(LocalError::InvalidStore)?;
            for user in users {
                if seen.contains(&user) {
                    continue;
                }
                let row = engine
                    .store
                    .adjacency(&self.links, &user)?
                    .ok_or(LocalError::InvalidStore)?;
                if row.inputs.contains(&input) {
                    let key: Key = serde_json::from_slice(&user)?;
                    self.fetch(&mut engine.state, &key)?;
                    if engine.state.current.get(&key).is_none() {
                        return Err(LocalError::InvalidStore);
                    }
                    todo.push(user);
                }
            }
        }
        Ok(())
    }
}

impl LazyLocalEngine {
    fn empty_fragment(
        &self,
        links: Arc<AdjacencyIndex>,
    ) -> Result<(LocalEngine, Sparse), LocalError> {
        let store = &self.engine.store;
        let part = LocalEngine {
            registry: self.engine.registry.clone(),
            store: Arc::clone(store),
            state: State::default(),
            head: self.engine.head,
            revision: Arc::clone(&self.engine.revision),
            next: i64::try_from(store.next_generation_id()?)
                .map_err(|_| LocalError::InvalidStore)?,
        };
        let sparse = Sparse {
            store: Arc::downgrade(store),
            values: self.index.clone().ok_or(LocalError::InvalidStore)?,
            links,
            previous: BTreeMap::new(),
            base: None,
        };
        Ok((part, sparse))
    }

    fn selected_fragment(&mut self, keys: &[Key]) -> Result<Option<LocalEngine>, LocalError> {
        let Some(links) = self.links()? else {
            return Ok(None);
        };
        let (mut part, mut sparse) = self.empty_fragment(links)?;
        for key in keys {
            sparse.fetch(&mut part.state, key)?;
            if part.state.current.get(key).is_none() {
                return Ok(None);
            }
        }
        Ok(Some(part))
    }

    // Never retry publication. Recover the full graph only if the read
    // index is unavailable, the walk is too large or a node is dirty.
    pub(super) fn with_selection<T>(
        &mut self,
        keys: Option<&[Key]>,
        run: impl FnOnce(&LocalEngine) -> Result<T, LocalError>,
    ) -> Result<T, LocalError> {
        self.engine.check_registry()?;
        if let Some(keys) = keys
            && self.index.is_some()
        {
            match self.selected_fragment(keys) {
                Ok(Some(part)) => return run(&part),
                Ok(None) | Err(LocalError::InvalidStore) => (),
                Err(err) => return Err(err),
            }
        }
        run(self.load()?)
    }

    fn fragment(
        &mut self,
        document: &str,
        records: &Records,
        clean: bool,
    ) -> Result<Option<(LocalBatch, Vec<Key>)>, LocalError> {
        if records.is_empty() || records.values().map(BTreeMap::len).sum::<usize>() > LIMIT {
            return Ok(None);
        }
        let Some(links) = self.links()?.filter(|index| index.can_patch()) else {
            return Ok(None);
        };
        let (mut part, mut sparse) = self.empty_fragment(links)?;
        for (record, fields) in records {
            let mut present = false;
            for field in fields.keys() {
                let key = Key::field(document, record, field);
                sparse.fetch(&mut part.state, &key)?;
                present |= part.get(&key)?.is_some();
            }
            if !present {
                let rows = Key::rows(document);
                sparse.fetch(&mut part.state, &rows)?;
                if part.state.current.get(&rows).is_none() {
                    return Ok(None);
                }
            }
        }
        let edits = part.patch_fields(document, records.clone())?;
        sparse.expand(&mut part, &edits)?;
        sparse.base = Some(part.state.graph.track_changes());
        let (mut batch, changed) = LocalBatch::with_edits(&part, edits, clean)?;
        batch.sparse = Some(Box::new(sparse));
        Ok(Some((batch, changed)))
    }

    fn stage(
        &mut self,
        document: &str,
        records: Records,
        clean: bool,
    ) -> Result<(LocalBatch, Vec<Key>), LocalError> {
        if self.index.is_some() {
            match self.fragment(document, &records, clean) {
                Ok(Some(result)) => return Ok(result),
                Ok(None) | Err(LocalError::InvalidStore) => (),
                Err(error) => return Err(error),
            }
        }
        let engine = self.load()?;
        LocalBatch::with_edits(engine, engine.patch_edits(document, records)?, clean)
    }

    /// Stage an atomic patch. Drop the batch to discard the changes.
    pub fn prepare_patch(
        &mut self,
        document: &str,
        records: Records,
    ) -> Result<(LocalBatch, Vec<Key>), LocalError> {
        self.stage(document, records, true)
    }

    /// Commit all edits and calculated results in a single generation.
    pub fn commit(&mut self, mut batch: LocalBatch) -> Result<Option<u64>, LocalError> {
        let Some(sparse) = batch.sparse.take() else {
            return self.engine.commit(batch);
        };
        let timestamp = batch.time;
        if let Some((state, journal)) = batch.finalize(&self.engine)? {
            let change = LocalPatch {
                graph: &state.graph,
                base: sparse.base.as_ref().ok_or(LocalError::InvalidStore)?,
                previous: &sparse.previous,
                values: &sparse.values,
                links: &sparse.links,
                timestamp,
            };
            let (id, values, links) = self
                .engine
                .store
                .commit_patch(change, lazy::project, journal.as_ref())?
                .ok_or(LocalError::StaleBatch)?;
            self.index = Some(Arc::new(values));
            self.links = Some(Arc::new(links));
            self.engine.head = Some(id);
            self.engine.revision = Arc::new(());
        }
        Ok(self.head_generation())
    }

    /// Change fields on one record and defer recompute.
    pub fn patch(
        &mut self,
        document: &str,
        record: &str,
        fields: BTreeMap<String, Value>,
    ) -> Result<Changes, LocalError> {
        self.patch_many(document, BTreeMap::from([(record.into(), fields)]))
    }

    /// Change several records and defer recompute.
    pub fn patch_many(&mut self, document: &str, records: Records) -> Result<Changes, LocalError> {
        let (batch, changed) = self.stage(document, records, false)?;
        let dirty = batch.dirty()?;
        Ok(Changes {
            generation: self.commit(batch)?,
            changed,
            dirty,
        })
    }

    /// Apply one edit and refresh all dirty outputs.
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

    /// Apply all edits and refresh dirty outputs before publication.
    pub fn patch_many_and_recompute(
        &mut self,
        document: &str,
        records: Records,
        calculate: impl FnMut(&mut LocalBatch, &Key) -> Result<Value, LocalError>,
    ) -> Result<Recomputed, LocalError> {
        let (mut batch, changed) = self.prepare_patch(document, records)?;
        let processed = batch.calculate(calculate)?;
        Ok(Recomputed {
            generation: self.commit(batch)?,
            changed,
            processed,
        })
    }
}
