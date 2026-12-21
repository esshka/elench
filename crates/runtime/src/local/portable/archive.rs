//! An archive is an explicit destination. Portable readers never search it.
use super::{BTreeMap, Blobs, Execution, INVALID, Kind};
use super::{
    ContextManifestV1, Key, LazyLocalEngine, Path, Result, VerifiedContext, bundle, verify,
};
use elench_core::derivation::RecordId;
use elench_store::{Added, LockArchive};

// Keep one small, fully verified object set. A record ID binds the build,
// spec, value and observed evidence. A node ID alone does not.
pub(super) struct Prior {
    executions: BTreeMap<RecordId, Execution>,
    data: BTreeMap<String, Vec<u8>>,
}

impl Prior {
    pub(super) fn reuse(&self, id: RecordId, blobs: &mut Blobs) -> Result<Option<Execution>> {
        let Some(exec) = self.executions.get(&id) else {
            return Ok(None);
        };
        let mut copy = |kind, key: &str| -> Result<String> {
            if blobs.data.contains_key(key) {
                return Ok(key.into());
            }
            blobs.add(kind, self.data.get(key).ok_or(INVALID)?.clone())
        };
        Ok(Some(Execution {
            spec: copy(Kind::Spec, &exec.spec)?,
            build: copy(Kind::Build, &exec.build)?,
            record: copy(Kind::Record, &exec.record)?,
        }))
    }
}

pub struct SharedLocks {
    store: LockArchive,
    prior: Option<Prior>,
}

impl SharedLocks {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Ok(Self {
            store: LockArchive::open(path)?,
            prior: None,
        })
    }

    /// Store scoped locks in the same database. No path comes from the client.
    pub fn in_store(db: &LazyLocalEngine) -> Result<Self> {
        Ok(Self {
            store: db.engine.store.lock_archive()?,
            prior: None,
        })
    }

    /// Capture one immutable selection. Return the new payload cost.
    pub fn save(
        &mut self,
        db: &mut LazyLocalEngine,
        keys: Option<&[Key]>,
    ) -> Result<(ContextManifestV1, Added)> {
        let (manifest, blobs) =
            db.with_selection(keys, |part| part.snapshot_with(keys, self.prior.as_ref()))?;
        let rows = verify::validate(&manifest, &blobs.data)?;
        let added = self
            .store
            .put(manifest.id(), &serde_json::to_vec(&manifest)?, &blobs.data)?;
        self.prior = if blobs.bytes <= 8 * 1024 * 1024 && rows.len() <= 4096 {
            let executions = rows
                .into_iter()
                .filter_map(|row| {
                    let record = row.record?;
                    let entry = manifest
                        .body
                        .evidence
                        .get(&row.id.to_string())?
                        .execution
                        .as_ref()?;
                    Some((
                        record,
                        Execution {
                            record: entry.record.clone(),
                            build: entry.build.clone(),
                            spec: entry.spec.clone(),
                        },
                    ))
                })
                .collect();
            Some(Prior {
                executions,
                data: blobs.data,
            })
        } else {
            None
        };
        Ok((manifest, added))
    }

    pub fn read(&self, id: &str) -> Result<VerifiedContext> {
        let manifest = verify::decode(&self.store.manifest(id)?, Some(id))?;
        let data = self.store.objects(
            manifest
                .body
                .objects
                .iter()
                .map(|(key, info)| (key.as_str(), info.bytes)),
        )?;
        verify::checked(manifest, data)
    }

    pub fn export(&self, id: &str, path: impl AsRef<Path>) -> Result<()> {
        let raw = self.store.manifest(id)?;
        let manifest = verify::decode(&raw, Some(id))?;
        let data = self.store.objects(
            manifest
                .body
                .objects
                .iter()
                .map(|(key, info)| (key.as_str(), info.bytes)),
        )?;
        verify::validate(&manifest, &data)?;
        Ok(bundle::publish_packed(path.as_ref(), &raw, &data)?)
    }
}
