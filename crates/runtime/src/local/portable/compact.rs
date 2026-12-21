//! One copy of the graph. Reconstruct canonical builds from direct inputs.
use super::{INVALID, LocalEngine, Result, Revision, formula, rebuild, verify};
use crate::{
    local::{Data, Key, LocalBatch, Payload},
    selection::{Selection, Source},
};
use elench_core::{
    EvidenceGraph, NodeId, NodeKind,
    derivation::{Decision, SpecId},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize, Deserialize)]
pub(crate) struct Compact {
    revision: Revision,
    specs: BTreeMap<String, Vec<u8>>,
    records: BTreeMap<NodeId, [u8; 32]>,
    changes: BTreeMap<NodeId, Vec<u8>>,
}

pub(crate) struct Checked {
    rows: Vec<verify::Row>,
    selected: Vec<Key>,
    generation: Option<u64>,
}

impl Checked {
    pub(crate) fn rebuild_with(
        &self,
        evaluate: impl FnMut(SpecId, LocalBatch, &Key) -> Result<(LocalBatch, serde_json::Value)>,
    ) -> Result<Vec<u8>> {
        rebuild::rebuild_rows(&self.rows, &self.selected, self.generation, evaluate)
    }
}

impl Compact {
    pub(crate) fn capture(db: &LocalEngine, selection: &Selection) -> Result<Self> {
        let mut proof = Self {
            revision: db.lock_revision()?,
            specs: BTreeMap::new(),
            records: BTreeMap::new(),
            changes: BTreeMap::new(),
        };
        // Read the output index in page order, even for a graph larger than its cache.
        let mut keys = Vec::new();
        for span in &selection.render.spans {
            let key = db.state.payload(span.id)?.key;
            if matches!(key, Key::Output { .. }) {
                keys.push((serde_json::to_string(&key)?, span.id));
            }
        }
        if !keys.is_empty() {
            keys.sort_unstable();
            let reader = db.store.record_reader(db.head.ok_or(INVALID)?)?;
            for (name, id) in keys {
                let record = reader.get(&name)?.ok_or(INVALID)?;
                proof.records.insert(id, *record.as_bytes());
            }
        }
        proof.walk(selection, db.graph(), Some(db))?;
        Ok(proof)
    }

    fn spec(&mut self, private: &Payload, db: Option<&LocalEngine>) -> Result<Vec<u8>> {
        let key = serde_json::to_string(&private.key)?;
        if let Some(raw) = self.specs.get(&key) {
            return Ok(raw.clone());
        }
        let db = db.ok_or(INVALID)?;
        let Data::Value(value) = &private.data else {
            return Err(INVALID);
        };
        let Key::Field { record, field, .. } = &private.key else {
            return Err(INVALID);
        };
        let raw = if field == "formula" {
            super::super::derivation::formula_definition(record, value)?
                .body()
                .encode()?
        } else {
            let id: NodeId = value
                .as_str()
                .ok_or(INVALID)?
                .parse()
                .map_err(|_| INVALID)?;
            db.store.object("spec", id.as_bytes())?.encode()?
        };
        self.specs.insert(key, raw.clone());
        Ok(raw)
    }

    fn check_record(
        &mut self,
        row: &mut verify::Row,
        prior: &[verify::Row],
        db: Option<&LocalEngine>,
    ) -> Result<()> {
        let id = row.id;
        let expected = *self.records.get(&id).ok_or(INVALID)?;
        let changed = self
            .changes
            .get(&id)
            .map(|raw| verify::decision(raw))
            .transpose()?;
        let mut record = verify::expected_record(
            row,
            prior,
            changed.unwrap_or(Decision::Executed),
            |private| self.spec(private, db),
        )?;
        // The common executed record needs no extra store object reads.
        if record.id.as_bytes() != &expected
            && let Some(db) = db
        {
            let raw = db.store.object("record", &expected)?.encode()?;
            record = verify::expected_record(row, prior, verify::decision(&raw)?, |private| {
                self.spec(private, None)
            })?;
            self.changes.insert(id, raw);
        }
        if record.id.as_bytes() != &expected
            || self.changes.get(&id).is_some_and(|r| r != &record.record)
        {
            return Err(INVALID);
        }
        Ok(())
    }

    pub(crate) fn check(mut self, selection: &Selection, graph: &EvidenceGraph) -> Result<Checked> {
        self.walk(selection, graph, None)
    }

    fn walk(
        &mut self,
        selection: &Selection,
        graph: &EvidenceGraph,
        db: Option<&LocalEngine>,
    ) -> Result<Checked> {
        let Source::Local { generation } = selection.source else {
            return Err(INVALID);
        };
        let rev = &self.revision;
        if generation != rev.generation
            || generation.is_some() != rev.id.is_some()
            || generation.is_none() && (rev.parent.is_some() || !selection.graph.nodes.is_empty())
        {
            return Err(INVALID);
        }
        for value in rev.id.iter().chain(&rev.parent).chain([&rev.registry]) {
            verify::canonical_id(value)?;
        }
        let mut rows = Vec::new();
        let mut resolved = BTreeMap::new();
        let mut pending: Vec<_> = selection
            .render
            .spans
            .iter()
            .map(|s| (s.id, false))
            .collect();
        let mut outputs = 0;
        let mut specs = BTreeSet::new();
        while let Some((id, finish)) = pending.pop() {
            if resolved.contains_key(&id) {
                continue;
            }
            if !selection.decision.lock.active_nodes.contains(&id) {
                return Err(INVALID);
            }
            let inputs = graph.manifest(id)?;
            if !finish && !inputs.is_empty() {
                pending.push((id, true));
                pending.extend(inputs.into_iter().map(|k| (k, false)));
                continue;
            }
            let inputs = inputs
                .iter()
                .map(|k| resolved.get(k).copied().ok_or(INVALID))
                .collect::<Result<Vec<_>>>()?;
            let node = graph.get(id).ok_or(INVALID)?;
            let derived = matches!(node.kind, NodeKind::DerivedMemory { .. });
            let mut row = verify::node_row(node, inputs, derived)?;
            if derived {
                self.check_record(&mut row, &rows, db)?;
                outputs += 1;
                for &i in &row.inputs {
                    let key = &rows[i].payload.key;
                    if !formula::visible(key) {
                        specs.insert(serde_json::to_string(key)?);
                    }
                }
            }
            resolved.insert(id, rows.len());
            rows.push(row);
        }
        if outputs != self.records.len()
            || specs.len() != self.specs.len()
            || self.changes.keys().any(|k| !self.records.contains_key(k))
        {
            return Err(INVALID);
        }
        let selected = selection
            .render
            .spans
            .iter()
            .map(|s| rows[resolved[&s.id]].payload.key.clone())
            .collect();
        Ok(Checked {
            rows,
            selected,
            generation,
        })
    }
}
