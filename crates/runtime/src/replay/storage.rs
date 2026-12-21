//! Immutable, typed, single-object envelopes. Require an independently supplied ID.
use super::{Result, decode, encode, invalid};
use elench_store::bundle;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{collections::BTreeMap, path::Path};

#[derive(Serialize, Deserialize)]
struct Manifest {
    format: String,
    bytes: usize,
    object: String,
}
fn failure(e: impl std::fmt::Display) -> crate::OracleError {
    invalid(format!("receipt storage: {e}"))
}
pub(crate) fn save(path: &Path, kind: &str, data: &impl Serialize) -> Result<String> {
    let raw = encode(data)?;
    let object = bundle::digest(&raw);
    let manifest = serde_json::to_vec(&Manifest {
        format: kind.to_owned(),
        bytes: raw.len(),
        object: object.clone(),
    })
    .map_err(failure)?;
    let id = bundle::digest(&manifest);
    bundle::publish_packed(path, &manifest, &BTreeMap::from([(object, raw)])).map_err(failure)?;
    Ok(id)
}
pub(crate) fn open<T: Serialize + DeserializeOwned>(
    path: &Path,
    kind: &str,
    expected: &str,
) -> Result<T> {
    let (mut reader, bytes) = bundle::Reader::open(path).map_err(failure)?;
    let m: Manifest = serde_json::from_slice(&bytes).map_err(failure)?;
    if m.format != kind
        || bundle::digest(&bytes) != expected
        || serde_json::to_vec(&m).map_err(failure)? != bytes
    {
        return Err(invalid("receipt identity mismatch"));
    }
    let data = reader.object(&m.object, m.bytes).map_err(failure)?;
    reader.finish().map_err(failure)?;
    decode(&data)
}
