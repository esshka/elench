//! Rebuild the recorded selection from source facts in an empty workspace.
use super::super::{Data, LocalBatch};
use super::{
    INVALID, Key, LocalEngine, LocalError, Result, Selection, VerifiedContext, formula,
    verify::{self, Row},
};
use elench_core::derivation::SpecId;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const MISMATCH: LocalError = LocalError::Invalid("rebuild mismatch");
const UNSUPPORTED: LocalError = LocalError::Invalid("unsupported callback rebuild");

#[derive(Debug, Serialize)]
pub struct Change {
    pub key: Key,
    pub reason: &'static str,
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Comparison {
    pub changes: Vec<Change>,
    pub selection_changed: bool,
    pub render_changed: bool,
    pub generation_changed: bool,
}

impl Comparison {
    /// An unrelated write can change the generation in the JSON envelope.
    #[must_use]
    pub fn current(&self) -> bool {
        !self.selection_changed && self.changes.is_empty()
    }
}

impl VerifiedContext {
    fn selected(&self) -> Vec<Key> {
        let by_id: BTreeMap<_, _> = self
            .rows
            .iter()
            .map(|r| (r.id.to_string(), &r.payload.key))
            .collect();
        self.manifest
            .body
            .selected
            .iter()
            .map(|id| by_id[id].clone())
            .collect()
    }

    /// Evaluate only built-in formulas. No imported code can run.
    pub fn rebuild(&self) -> Result<Vec<u8>> {
        self.rebuild_with(|_, _, _| Err(UNSUPPORTED))
    }

    /// The caller must resolve the exact supplied spec ID in a trusted
    /// local registry. Return the same read scope and the computed value.
    pub fn rebuild_with(
        &self,
        evaluate: impl FnMut(SpecId, LocalBatch, &Key) -> Result<(LocalBatch, Value)>,
    ) -> Result<Vec<u8>> {
        let raw = rebuild_rows(
            &self.rows,
            &self.selected(),
            self.manifest.body.revision.generation,
            evaluate,
        )?;
        if raw != self.rendered() {
            return Err(MISMATCH);
        }
        Ok(raw)
    }

    fn visible(&self) -> BTreeMap<&Key, &Row> {
        self.rows
            .iter()
            .filter(|r| formula::visible(&r.payload.key))
            .map(|r| (&r.payload.key, r))
            .collect()
    }

    fn reads(&self, row: &Row) -> BTreeSet<&Key> {
        row.inputs
            .iter()
            .map(|&i| &self.rows[i].payload.key)
            .filter(|k| formula::visible(k))
            .collect()
    }

    /// Compare keys in dependency order. A root change precedes its effects.
    #[must_use]
    pub fn diff(&self, after: &Self) -> Comparison {
        let left = self.visible();
        let right = after.visible();
        let mut changes = Vec::new();
        let mut seen = BTreeSet::new();
        for row in after.rows.iter().chain(&self.rows) {
            let key = &row.payload.key;
            if !formula::visible(key) || !seen.insert(key) {
                continue;
            }
            let a = left.get(key);
            let b = right.get(key);
            let mut add = |reason, before, after| {
                changes.push(Change {
                    key: key.clone(),
                    reason,
                    before,
                    after,
                });
            };
            match (a, b) {
                (Some(a), Some(b)) => {
                    if a.spec != b.spec {
                        add(
                            "definition",
                            a.spec.map(|v| v.to_string()),
                            b.spec.map(|v| v.to_string()),
                        );
                    }
                    if self.reads(a) != after.reads(b) {
                        add(
                            "direct_reads",
                            Some(a.id.to_string()),
                            Some(b.id.to_string()),
                        );
                    }
                    if a.id != b.id {
                        let reason = if a.record.is_none() {
                            "source"
                        } else {
                            "output"
                        };
                        add(reason, Some(a.id.to_string()), Some(b.id.to_string()));
                    }
                    if a.record != b.record {
                        add(
                            "evidence",
                            a.record.map(|v| v.to_string()),
                            b.record.map(|v| v.to_string()),
                        );
                    }
                }
                (Some(a), None) => add("removed", Some(a.id.to_string()), None),
                (None, Some(b)) => add("added", None, Some(b.id.to_string())),
                (None, None) => unreachable!(),
            }
        }
        Comparison {
            changes,
            selection_changed: self.manifest.body.selection != after.manifest.body.selection
                || self.selected() != after.selected(),
            render_changed: self.rendered() != after.rendered(),
            generation_changed: self.manifest.body.revision.generation
                != after.manifest.body.revision.generation,
        }
    }

    /// Compare an explicit selection without opening unrelated nodes.
    pub fn check_current_lazy(&self, engine: &mut super::LazyLocalEngine) -> Result<Comparison> {
        let selected = self.selected();
        let keys =
            (self.manifest.body.selection == Selection::Explicit).then_some(selected.as_slice());
        engine.with_selection(keys, |part| self.check_current(part))
    }

    /// Re-select from the current strict revision. Fail closed on a dirty
    /// output, unresolved callback or missing explicit key.
    pub fn check_current(&self, engine: &LocalEngine) -> Result<Comparison> {
        let selected = self.selected();
        let keys = match self.manifest.body.selection {
            Selection::Explicit => Some(selected.as_slice()),
            Selection::Solver => None,
        };
        let (manifest, mut blobs) = engine.snapshot(keys)?;
        let rows = verify::validate(&manifest, &blobs.data)?;
        let rendered = blobs.data.remove(&manifest.body.render).ok_or(INVALID)?;
        Ok(self.diff(&Self {
            manifest,
            rows,
            rendered,
        }))
    }
}

pub(super) fn rebuild_rows(
    rows: &[Row],
    selected: &[Key],
    generation: Option<u64>,
    mut evaluate: impl FnMut(SpecId, LocalBatch, &Key) -> Result<(LocalBatch, Value)>,
) -> Result<Vec<u8>> {
    let dir = tempfile::tempdir().map_err(elench_store::StoreError::from)?;
    let mut db = LocalEngine::open(dir.path().join("scratch"))?;
    for row in rows.iter().filter(|r| r.record.is_none()) {
        let (id, _) = db.state.fact(
            &row.payload.key,
            row.payload.data.clone(),
            row.timestamp,
            None,
        )?;
        if id != row.id {
            return Err(MISMATCH);
        }
    }
    let mut batch = db.batch();
    for row in rows.iter().filter(|r| r.record.is_some()) {
        let key = &row.payload.key;
        batch.time = row.timestamp;
        batch.begin(key.clone())?;
        let private = row
            .inputs
            .iter()
            .map(|&i| &rows[i].payload.key)
            .find(|k| !formula::visible(k))
            .ok_or(INVALID)?;
        let value = if *private == formula::definition(key)? {
            formula::calculate(&mut batch, key)?
        } else {
            batch.read(private.clone(), Data::Missing)?;
            let (returned, value) = evaluate(row.spec.ok_or(INVALID)?, batch, key)?;
            batch = returned;
            value
        };
        if batch.finish(value)? != row.id {
            return Err(MISMATCH);
        }
    }
    db.commit(batch)?;
    for row in rows.iter().filter(|r| r.record.is_some()) {
        let expected: Vec<_> = row.inputs.iter().map(|&i| rows[i].id).collect();
        if db.graph().manifest(row.id)? != expected {
            return Err(MISMATCH);
        }
    }
    let mut rebuilt = db.select(selected)?;
    rebuilt.generation = generation;
    let raw = serde_json::to_vec(&rebuilt)?;
    Ok(raw)
}
