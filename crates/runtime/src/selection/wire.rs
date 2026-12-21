//! A separate opt-in selection envelope. Never add fields to legacy locks.
use super::{BTreeMap, INVALID, MISMATCH, Result, Scope, Selection, Source};
use crate::local::{
    LocalError,
    portable::{
        Proof, VerifiedContext,
        compact::{Checked, Compact},
    },
};
use elench_core::derivation::{LockId, Value};
use elench_store::bundle;
use serde::{Deserialize, Serialize};
use std::path::Path;

mod archive;
pub use archive::SelectionArchive;
mod decision;
mod pack;
const COMPACT: &str = "elench.selection.compact.v1";
const FORMAT: &str = "elench.selection.v1";
const LIMIT: LocalError = LocalError::Invalid("selection exceeds portable limits");
const CHUNK: usize = 8 * 1024 * 1024;

#[derive(Serialize, Deserialize, PartialEq)]
struct Body {
    format: String,
    generation: u64,
    candidates: usize,
    selected: usize,
    renderer: String,
    render_digest: String,
    chunks: Vec<(String, usize)>,
}
#[derive(Serialize, Deserialize)]
struct Manifest {
    id: String,
    body: Body,
}

impl Body {
    fn identity(&self) -> Result<String> {
        let fields = BTreeMap::from([(
            "selection-v1".into(),
            Value::Bytes(serde_json::to_vec(self)?),
        )]);
        Ok(LockId::of_manifest(&fields)?.to_string())
    }
}

fn describe(selection: &Selection, raw: &[u8]) -> Body {
    Body {
        format: FORMAT.into(),
        generation: selection.decision.lock.generation,
        candidates: selection.decision.candidates.len(),
        selected: selection.decision.lock.active_nodes.len(),
        renderer: selection.render.renderer.clone(),
        render_digest: bundle::digest(&selection.render.bytes),
        chunks: raw
            .chunks(CHUNK)
            .map(|bytes| (bundle::digest(bytes), bytes.len()))
            .collect(),
    }
}

pub(crate) fn save_local(path: &Path, selection: &Selection, proof: &Compact) -> Result<String> {
    pack::save(path, selection, proof)
}

fn publish(path: &Path, selection: &Selection, raw: &[u8], format: &str) -> Result<String> {
    if raw.len() > bundle::MAX_BYTES {
        return Err(LIMIT);
    }
    let mut body = describe(selection, raw);
    body.format = format.into();
    let data = body
        .chunks
        .iter()
        .zip(raw.chunks(CHUNK))
        .map(|((id, _), part)| (id.clone(), part.to_vec()))
        .collect();
    let manifest = Manifest {
        id: body.identity()?,
        body,
    };
    bundle::publish_packed(path, &serde_json::to_vec(&manifest)?, &data)?;
    Ok(manifest.id)
}

impl Selection {
    pub(crate) fn model_lock_id(&self) -> Result<String> {
        let raw = postcard::to_stdvec(&(self, None::<&Proof>)).map_err(|_| INVALID)?;
        if raw.len() > bundle::MAX_BYTES {
            return Err(LIMIT);
        }
        describe(self, &raw).identity()
    }

    /// Save a complete model graph with private inputs. For local
    /// derivations use the engine method to include build evidence.
    pub fn save_model(&self, path: impl AsRef<Path>) -> Result<String> {
        if !matches!(self.source, Source::Model(_)) {
            return Err(INVALID);
        }
        self.validate()?;
        let raw = postcard::to_stdvec(&(self, None::<&Proof>)).map_err(|_| INVALID)?;
        publish(path.as_ref(), self, &raw, FORMAT)
    }
}

pub struct Bundle {
    id: String,
    selection: Selection,
    proof: Option<VerifiedContext>,
    compact: Option<Checked>,
    decision_only: bool,
}

impl Bundle {
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }
    #[must_use]
    pub const fn selection(&self) -> &Selection {
        &self.selection
    }
    #[must_use]
    pub fn replay(&self) -> &[u8] {
        &self.selection.render.bytes
    }

    /// A local full rebuild also needs every approved evaluator.
    pub fn rebuild(&self, scope: Scope) -> Result<Vec<u8>> {
        self.rebuild_with(scope, |_, _, _| {
            Err(LocalError::Invalid("unsupported callback rebuild"))
        })
    }

    pub fn rebuild_with(
        &self,
        scope: Scope,
        evaluate: impl FnMut(
            elench_core::derivation::SpecId,
            crate::local::LocalBatch,
            &crate::local::Key,
        ) -> Result<(crate::local::LocalBatch, serde_json::Value)>,
    ) -> Result<Vec<u8>> {
        self.check_scope(scope)?;
        if scope == Scope::Full {
            let raw = if let Some(p) = &self.proof {
                Some(p.rebuild_with(evaluate)?)
            } else if let Some(p) = &self.compact {
                Some(p.rebuild_with(evaluate)?)
            } else {
                None
            };
            if raw.is_some_and(|r| r != self.replay()) {
                return Err(MISMATCH);
            }
        }
        Ok(self.selection.reselect(scope)?.bytes)
    }
}

/// Check the inventory, canonical bytes, graph constraints, choice
/// transitions and render. No executable from the package is loaded.
pub fn open(path: impl AsRef<Path>, expected: Option<&str>) -> Result<Bundle> {
    let path = path.as_ref();
    let bytes = pack::manifest(path)?;
    let manifest: Manifest = serde_json::from_slice(&bytes)?;
    let body = &manifest.body;
    if serde_json::to_vec(&manifest)? != bytes
        || !matches!(
            body.format.as_str(),
            FORMAT | COMPACT | pack::FORMAT | decision::FORMAT
        )
        || body.identity()? != manifest.id
        || expected.is_some_and(|s| s != manifest.id)
    {
        return Err(INVALID);
    }
    if body.format == decision::FORMAT {
        return decision::open(path, manifest);
    }
    if body.format == pack::FORMAT {
        return pack::open(path, manifest);
    }
    if body.chunks.len() > bundle::MAX_BYTES / CHUNK {
        return Err(LIMIT);
    }
    let (mut reader, second) = bundle::Reader::open(path)?;
    if bytes != second {
        return Err(INVALID);
    }
    let inventory: BTreeMap<_, _> = body.chunks.iter().cloned().collect();
    let mut chunks = BTreeMap::new();
    for (id, len) in inventory {
        if len > CHUNK {
            return Err(LIMIT);
        }
        chunks.insert(id.clone(), reader.object(&id, len)?);
    }
    reader.finish()?;
    let mut raw = Vec::new();
    for (id, len) in &body.chunks {
        let part = chunks.get(id).ok_or(INVALID)?;
        if part.len() != *len {
            return Err(INVALID);
        }
        raw.extend_from_slice(part);
    }
    drop(chunks);
    if body.format == COMPACT {
        let (selection, proof): (Selection, Compact) =
            postcard::from_bytes(&raw).map_err(|_| INVALID)?;
        let mut actual = describe(&selection, &raw);
        actual.format = COMPACT.into();
        if actual != *body
            || postcard::to_stdvec(&(&selection, &proof)).map_err(|_| INVALID)? != raw
        {
            return Err(INVALID);
        }
        drop(raw);
        let graph = selection.validate()?;
        let checked = proof.check(&selection, &graph)?;
        return Ok(Bundle {
            id: manifest.id,
            selection,
            proof: None,
            compact: Some(checked),
            decision_only: false,
        });
    }
    let (selection, proof): (Selection, Option<Proof>) =
        postcard::from_bytes(&raw).map_err(|_| INVALID)?;
    if describe(&selection, &raw) != *body
        || postcard::to_stdvec(&(&selection, &proof)).map_err(|_| INVALID)? != raw
    {
        return Err(INVALID);
    }
    drop(raw);
    selection.validate()?;
    let proof = match (&selection.source, proof) {
        (Source::Model(_), None) => None,
        (Source::Local { .. }, Some(p)) => Some(p.check(&selection)?),
        _ => return Err(INVALID),
    };
    Ok(Bundle {
        id: manifest.id,
        selection,
        proof,
        compact: None,
        decision_only: false,
    })
}
