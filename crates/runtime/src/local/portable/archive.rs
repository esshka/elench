//! An archive is an explicit destination. Portable readers never search it.
use super::{
    ContextManifestV1, Key, LazyLocalEngine, Path, Result, VerifiedContext, bundle, verify,
};
use elench_store::{Added, LockArchive};

pub struct SharedLocks {
    store: LockArchive,
}

impl SharedLocks {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Ok(Self {
            store: LockArchive::open(path)?,
        })
    }

    /// Capture one immutable selection. Return the new payload cost.
    pub fn save(
        &mut self,
        db: &mut LazyLocalEngine,
        keys: Option<&[Key]>,
    ) -> Result<(ContextManifestV1, Added)> {
        let (manifest, blobs) = db.with_selection(keys, |part| part.snapshot(keys))?;
        verify::validate(&manifest, &blobs.data)?;
        let added = self
            .store
            .put(manifest.id(), &serde_json::to_vec(&manifest)?, &blobs.data)?;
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
