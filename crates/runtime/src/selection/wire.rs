//! A separate opt-in selection envelope. Never add fields to legacy locks.
use super::{BTreeMap, INVALID, MISMATCH, Result, Scope, Selection, Source};
use crate::local::{
    LocalError,
    portable::{Proof, VerifiedContext},
};
use elench_core::derivation::{LockId, Value};
use elench_store::bundle;
use serde::{Deserialize, Serialize};
use std::path::Path;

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

pub(crate) fn save(path: &Path, selection: &Selection, proof: Option<&Proof>) -> Result<String> {
    selection.validate()?;
    let raw = postcard::to_stdvec(&(selection, proof)).map_err(|_| INVALID)?;
    if raw.len() > bundle::MAX_BYTES {
        return Err(LIMIT);
    }
    let body = describe(selection, &raw);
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
    /// Save a complete model graph with private inputs. For local
    /// derivations use the engine method to include build evidence.
    pub fn save_model(&self, path: impl AsRef<Path>) -> Result<String> {
        if !matches!(self.source, Source::Model(_)) {
            return Err(INVALID);
        }
        save(path.as_ref(), self, None)
    }
}

pub struct Bundle {
    id: String,
    selection: Selection,
    proof: Option<VerifiedContext>,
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
        if scope == Scope::Full
            && let Some(proof) = &self.proof
            && proof.rebuild_with(evaluate)? != self.replay()
        {
            return Err(MISMATCH);
        }
        Ok(self.selection.reselect(scope)?.bytes)
    }
}

/// Check the inventory, canonical bytes, graph constraints, choice
/// transitions and render. No executable from the package is loaded.
pub fn open(path: impl AsRef<Path>, expected: Option<&str>) -> Result<Bundle> {
    let (mut reader, bytes) = bundle::Reader::open(path.as_ref())?;
    let manifest: Manifest = serde_json::from_slice(&bytes)?;
    let body = &manifest.body;
    if serde_json::to_vec(&manifest)? != bytes
        || body.format != FORMAT
        || body.identity()? != manifest.id
        || expected.is_some_and(|s| s != manifest.id)
        || body.chunks.len() > bundle::MAX_BYTES / CHUNK
    {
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
    })
}
