//! Portable local selections. The solver lock and the graph stay unchanged.
use super::LazyLocalEngine;
use super::{
    BTreeMap, BTreeSet, Key, LocalContext, LocalEngine, LocalError, LocalNode, NodeId, Path,
    derivation::typed, formula,
};
use elench_core::derivation::{LockId, Value as Typed};
use elench_store::{RecordReader, bundle};
use serde::{Deserialize, Serialize};

mod archive;
pub use archive::SharedLocks;
mod rebuild;
mod verify;
pub use rebuild::{Change, Comparison};
pub use verify::{VerifiedContext, replay, verify};

type Result<T> = std::result::Result<T, LocalError>;
const INVALID: LocalError = LocalError::Invalid("invalid portable lock");
const FORMAT: &str = "elench.local.v1";
const LIMIT: LocalError = LocalError::Invalid("portable lock limit exceeded");

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Selection {
    Solver,
    Explicit,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Revision {
    generation: Option<u64>,
    id: Option<String>,
    parent: Option<String>,
    registry: String,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Node,
    Spec,
    Build,
    Record,
    Render,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Blob {
    kind: Kind,
    bytes: usize,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Execution {
    spec: String,
    build: String,
    record: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Evidence {
    node: String,
    inputs: Vec<String>,
    execution: Option<Execution>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    format: String,
    encoding: String,
    omissions: Vec<String>,
    revision: Revision,
    selection: Selection,
    selected: Vec<String>,
    evidence: BTreeMap<String, Evidence>,
    render: String,
    objects: BTreeMap<String, Blob>,
}

fn omissions() -> Vec<String> {
    [
        "solver_trace",
        "prior_executions",
        "unselected_graph",
        "callback_code",
        "receipts",
    ]
    .map(str::to_owned)
    .into()
}
const ENCODING: &str = "json-local-v1/EL1/blake3-portable-v1";

impl Body {
    fn identity(&self) -> Result<String> {
        let Typed::Map(fields) = typed(&serde_json::to_value(self)?) else {
            return Err(INVALID);
        };
        Ok(LockId::of_manifest(&fields)?.to_string())
    }
}

/// A local snapshot and the inventory of its required blobs.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextManifestV1 {
    id: String,
    body: Body,
}

impl ContextManifestV1 {
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    #[must_use]
    pub fn nodes(&self) -> usize {
        self.body.evidence.len()
    }

    #[must_use]
    pub fn objects(&self) -> usize {
        self.body.objects.len()
    }
}

#[derive(Default)]
struct Blobs {
    bytes: usize,
    inventory: BTreeMap<String, Blob>,
    data: BTreeMap<String, Vec<u8>>,
}

impl Blobs {
    fn add(&mut self, kind: Kind, data: Vec<u8>) -> Result<String> {
        let id = bundle::digest(&data);
        if let Some(old) = self.inventory.get(&id) {
            if old.kind != kind {
                return Err(INVALID);
            }
            return Ok(id);
        }
        self.bytes = self.bytes.checked_add(data.len()).ok_or(LIMIT)?;
        if self.bytes > bundle::MAX_BYTES
            || data.len() > bundle::MAX_OBJECT
            || self.data.len() >= bundle::MAX_OBJECTS
        {
            return Err(LIMIT);
        }
        self.inventory.insert(
            id.clone(),
            Blob {
                kind,
                bytes: data.len(),
            },
        );
        self.data.insert(id.clone(), data);
        Ok(id)
    }
}

fn array<const N: usize>(v: &Typed) -> Result<&[Typed; N]> {
    let Typed::Array(a) = v else {
        return Err(INVALID);
    };
    a.as_slice().try_into().map_err(|_| INVALID)
}

fn bytes(v: &Typed) -> Result<&[u8; 32]> {
    let Typed::Bytes(b) = v else {
        return Err(INVALID);
    };
    b.as_slice().try_into().map_err(|_| INVALID)
}

impl LazyLocalEngine {
    /// Read only the selected dependency closure when the indexes permit it.
    pub fn capture_context(
        &mut self,
        path: impl AsRef<Path>,
        keys: Option<&[Key]>,
    ) -> Result<ContextManifestV1> {
        self.with_selection(keys, |engine| engine.capture_context(path, keys))
    }
}

impl LocalEngine {
    fn lock_revision(&self) -> Result<Revision> {
        let mut registry = BTreeMap::new();
        let mut revision = Revision {
            generation: self.head,
            id: None,
            parent: None,
            registry: String::new(),
        };
        if let Some(head) = self.head {
            let info = self.store.revision_header(head)?;
            revision.id = Some(info.id.to_string());
            revision.parent = self.store.parent_revision(head)?.map(|p| p.to_string());
            for (key, id) in info.definitions {
                registry.insert(key, Typed::from(id));
            }
        }
        revision.registry = Typed::Map(registry).id()?.to_string();
        Ok(revision)
    }

    fn execution(
        &self,
        key: &Key,
        blobs: &mut Blobs,
        reader: &mut Option<RecordReader>,
        prior: Option<&archive::Prior>,
    ) -> Result<Execution> {
        if reader.is_none() {
            *reader = Some(self.store.record_reader(self.head.ok_or(INVALID)?)?);
        }
        let id = reader
            .as_ref()
            .ok_or(INVALID)?
            .get(&serde_json::to_string(key)?)?
            .ok_or(INVALID)?;
        if let Some(cache) = prior
            && let Some(execution) = cache.reuse(id, blobs)?
        {
            return Ok(execution);
        }
        let record = self.store.object("record", id.as_bytes())?;
        let [build_id, _, _, _, _] = array(&record)?;
        let build = self.store.object("build", bytes(build_id)?)?;
        let [spec_id, _, _, _] = array(&build)?;
        let spec = self.store.object("spec", bytes(spec_id)?)?;
        Ok(Execution {
            spec: blobs.add(Kind::Spec, spec.encode()?)?,
            build: blobs.add(Kind::Build, build.encode()?)?,
            record: blobs.add(Kind::Record, record.encode()?)?,
        })
    }

    fn select(&self, keys: &[Key]) -> Result<LocalContext> {
        let mut unique = BTreeSet::new();
        let mut active_nodes = Vec::new();
        for key in keys {
            if !formula::visible(key) || !unique.insert(key) {
                return Err(LocalError::Invalid("private or duplicate key"));
            }
            let value = self
                .get(key)?
                .ok_or(LocalError::Invalid("unknown selection"))?;
            let id = self.state.current.get(key).ok_or(INVALID)?;
            active_nodes.push(LocalNode {
                id: id.to_string(),
                key: key.clone(),
                value,
                manifest: self.manifest(key)?,
            });
        }
        Ok(LocalContext {
            generation: self.head,
            active_nodes,
        })
    }

    /// Save the caller's ordered keys, or the complete local solver result
    /// for None. Include private inputs. Only use a trusted destination.
    pub fn capture_context(
        &self,
        path: impl AsRef<Path>,
        keys: Option<&[Key]>,
    ) -> Result<ContextManifestV1> {
        let (manifest, blobs) = self.snapshot(keys)?;
        verify::validate(&manifest, &blobs.data)?;
        bundle::publish_packed(path.as_ref(), &serde_json::to_vec(&manifest)?, &blobs.data)?;
        Ok(manifest)
    }

    fn snapshot(&self, keys: Option<&[Key]>) -> Result<(ContextManifestV1, Blobs)> {
        self.snapshot_with(keys, None)
    }

    fn snapshot_with(
        &self,
        keys: Option<&[Key]>,
        prior: Option<&archive::Prior>,
    ) -> Result<(ContextManifestV1, Blobs)> {
        if self.registry.is_none() {
            return Err(LocalError::Invalid("strict mode required"));
        }
        self.check_registry()?;
        let (selection, context) = if let Some(keys) = keys {
            (Selection::Explicit, self.select(keys)?)
        } else {
            (Selection::Solver, self.build_context_lock()?)
        };
        let mut blobs = Blobs::default();
        let render = blobs.add(Kind::Render, serde_json::to_vec(&context)?)?;
        let mut evidence = BTreeMap::new();
        let mut records = None;
        let selected: Vec<_> = context.active_nodes.into_iter().map(|n| n.id).collect();
        let mut pending: Vec<NodeId> = selected
            .iter()
            .map(|s| s.parse().map_err(|_| INVALID))
            .collect::<Result<_>>()?;
        while let Some(id) = pending.pop() {
            if evidence.contains_key(&id.to_string()) {
                continue;
            }
            if self.state.is_dirty(id) {
                return Err(LocalError::Dirty);
            }
            let node = self.state.graph.get(id).ok_or(INVALID)?;
            let payload = self.state.payload(id)?;
            if self.state.current.get(&payload.key) != Some(&id) || node.id() != id {
                return Err(INVALID);
            }
            let execution = if matches!(payload.key, Key::Output { .. }) {
                Some(self.execution(&payload.key, &mut blobs, &mut records, prior)?)
            } else {
                None
            };
            let inputs = self.state.graph.manifest(id)?;
            pending.extend(&inputs);
            evidence.insert(
                id.to_string(),
                Evidence {
                    node: blobs.add(Kind::Node, serde_json::to_vec(node)?)?,
                    inputs: inputs.iter().map(ToString::to_string).collect(),
                    execution,
                },
            );
        }
        let body = Body {
            format: FORMAT.into(),
            encoding: ENCODING.into(),
            omissions: omissions(),
            selection,
            selected,
            revision: self.lock_revision()?,
            evidence,
            render,
            objects: std::mem::take(&mut blobs.inventory),
        };
        let manifest = ContextManifestV1 {
            id: body.identity()?,
            body,
        };
        Ok((manifest, blobs))
    }
}

#[cfg(test)]
mod tests;

#[derive(Serialize, Deserialize)]
pub(crate) struct Proof {
    manifest: Vec<u8>,
    data: BTreeMap<String, Vec<u8>>,
}

impl Proof {
    pub(crate) fn check(self, selection: &crate::selection::Selection) -> Result<VerifiedContext> {
        let manifest = verify::decode(&self.manifest, None)?;
        if self.data.len() != manifest.objects()
            || manifest.body.objects.iter().any(|(id, meta)| {
                self.data
                    .get(id)
                    .is_none_or(|bytes| bytes.len() != meta.bytes || bundle::digest(bytes) != *id)
            })
        {
            return Err(INVALID);
        }
        let checked = verify::checked(manifest, self.data)?;
        if checked.rendered() != selection.render.bytes {
            return Err(INVALID);
        }
        let graph = elench_core::EvidenceGraph::restore(&selection.graph)?;
        for row in &checked.rows {
            if !selection.decision.lock.active_nodes.contains(&row.id)
                || graph
                    .manifest(row.id)?
                    .into_iter()
                    .ne(row.inputs.iter().map(|&i| checked.rows[i].id))
            {
                return Err(INVALID);
            }
        }
        Ok(checked)
    }
}

impl LocalEngine {
    /// Export the whole graph, including private and historical data,
    /// with the current solver decision and selected build evidence.
    pub fn capture_selection(&self, path: impl AsRef<Path>) -> Result<String> {
        if self.registry.is_none() {
            return Err(LocalError::Invalid("strict mode required"));
        }
        let trace = self.trace_context()?;
        let keys = trace
            .render
            .spans
            .iter()
            .map(|span| Ok(self.state.payload(span.id)?.key))
            .collect::<Result<Vec<_>>>()?;
        let (manifest, blobs) = self.snapshot(Some(&keys))?;
        verify::validate(&manifest, &blobs.data)?;
        if blobs.data.get(&manifest.body.render) != Some(&trace.render.bytes) {
            return Err(INVALID);
        }
        let proof = Proof {
            manifest: serde_json::to_vec(&manifest)?,
            data: blobs.data,
        };
        crate::selection::save(path.as_ref(), &trace, Some(&proof))
    }
}
