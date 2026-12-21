//! Immutable local lock manifests and content-addressed objects in a separate archive or a strict store.
use super::{
    StoreError,
    bundle::{MAX_BYTES, MAX_MANIFEST, MAX_OBJECT, MAX_OBJECTS, digest},
    lift,
};
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition, TableHandle};
use std::{collections::BTreeMap, path::Path};
type Result<T> = std::result::Result<T, StoreError>;
const LOCKS: TableDefinition<&str, &[u8]> = TableDefinition::new("portable_locks_v1");
const OBJECTS: TableDefinition<&str, &[u8]> = TableDefinition::new("portable_objects_v1");

use std::sync::Arc;

pub struct LockArchive(Arc<Database>);

impl super::Store {
    /// Keep captures in the same strict database, independent of the graph head.
    pub fn lock_archive(&self) -> Result<LockArchive> {
        if !self.is_strict() {
            return Err(StoreError::Integrity);
        }
        Ok(LockArchive(Arc::clone(&self.db)))
    }
}

/// Counts refer to newly inserted object payloads. They exclude the manifest and database pages.
#[derive(serde::Serialize, Debug, Default)]
pub struct Added {
    pub objects: usize,
    pub bytes: usize,
}

impl LockArchive {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let db = lift(Database::create(path))?;
        let tx = lift(db.begin_write())?;
        for table in lift(tx.list_tables())? {
            if table.name() != LOCKS.name() && table.name() != OBJECTS.name() {
                return Err(StoreError::Integrity);
            }
        }
        lift(tx.open_table(LOCKS))?;
        lift(tx.open_table(OBJECTS))?;
        lift(tx.commit())?;
        Ok(Self(Arc::new(db)))
    }

    /// Commit the complete set and manifest together. Never replace existing bytes.
    pub fn put(
        &self,
        id: &str,
        manifest: &[u8],
        objects: &BTreeMap<String, Vec<u8>>,
    ) -> Result<Added> {
        if manifest.len() > MAX_MANIFEST || objects.len() > MAX_OBJECTS || id.len() != 64 {
            return Err(StoreError::Integrity);
        }
        let tx = lift(self.0.begin_write())?;
        let mut added = Added::default();
        let mut left = MAX_BYTES;
        {
            let mut blobs = lift(tx.open_table(OBJECTS))?;
            for (key, bytes) in objects {
                left = left.checked_sub(bytes.len()).ok_or(StoreError::Integrity)?;
                if bytes.len() > MAX_OBJECT || digest(bytes) != *key {
                    return Err(StoreError::Integrity);
                }
                if let Some(existing) = lift(blobs.get(key.as_str()))? {
                    if existing.value() != bytes {
                        return Err(StoreError::Integrity);
                    }
                    continue;
                }
                lift(blobs.insert(key.as_str(), bytes.as_slice()))?;
                added.objects += 1;
                added.bytes += bytes.len();
            }
            let mut locks = lift(tx.open_table(LOCKS))?;
            if let Some(existing) = lift(locks.get(id))? {
                if existing.value() != manifest || added.objects != 0 {
                    return Err(StoreError::Integrity);
                }
                return Ok(added);
            }
            lift(locks.insert(id, manifest))?;
        }
        #[cfg(test)]
        crate::tests::interrupt("archive-before");
        lift(tx.commit())?;
        #[cfg(test)]
        crate::tests::interrupt("archive-after");
        Ok(added)
    }

    pub fn manifest(&self, id: &str) -> Result<Vec<u8>> {
        let read = lift(self.0.begin_read())?;
        let table = lift(read.open_table(LOCKS))?;
        let row = lift(table.get(id))?.ok_or(StoreError::Integrity)?;
        if row.value().len() > MAX_MANIFEST {
            return Err(StoreError::Integrity);
        }
        Ok(row.value().to_vec())
    }

    pub fn objects<'a>(
        &self,
        inventory: impl Iterator<Item = (&'a str, usize)>,
    ) -> Result<BTreeMap<String, Vec<u8>>> {
        let read = lift(self.0.begin_read())?;
        let table = lift(read.open_table(OBJECTS))?;
        let mut data = BTreeMap::new();
        let mut left = MAX_BYTES;
        for (id, len) in inventory {
            left = left.checked_sub(len).ok_or(StoreError::Integrity)?;
            let row = lift(table.get(id))?.ok_or(StoreError::Integrity)?;
            let bytes = row.value();
            if len > MAX_OBJECT
                || data.len() >= MAX_OBJECTS
                || len != bytes.len()
                || digest(bytes) != id
            {
                return Err(StoreError::Integrity);
            }
            data.insert(id.into(), bytes.to_vec());
        }
        Ok(data)
    }
}

/// A bounded selection transaction. Drop it to discard all new pages.
pub struct SelectionWriter {
    tx: redb::WriteTransaction,
    added: Added,
    remaining: usize,
    pages: usize,
}

impl LockArchive {
    /// Start a separate transaction for an ELS1 manifest and its ordered pages.
    pub fn selection_writer(&self) -> Result<SelectionWriter> {
        Ok(SelectionWriter {
            tx: lift(self.0.begin_write())?,
            added: Added::default(),
            remaining: 3 << 30,
            pages: 0,
        })
    }
}

impl SelectionWriter {
    /// Check the page address before lookup. Existing pages are immutable.
    pub fn page(&mut self, id: &str, data: &[u8]) -> Result<()> {
        if data.len() > 2 << 20 || self.pages >= 131_072 || digest(data) != id {
            return Err(StoreError::Integrity);
        }
        self.remaining = self
            .remaining
            .checked_sub(data.len())
            .ok_or(StoreError::Integrity)?;
        self.pages += 1;
        let mut table = lift(self.tx.open_table(OBJECTS))?;
        if let Some(row) = lift(table.get(id))? {
            if row.value() != data {
                return Err(StoreError::Integrity);
            }
            return Ok(());
        }
        lift(table.insert(id, data))?;
        self.added.objects += 1;
        self.added.bytes += data.len();
        Ok(())
    }

    pub fn commit(self, id: &str, manifest: &[u8]) -> Result<Added> {
        if id.len() != 64 || manifest.len() > MAX_MANIFEST || self.pages == 0 {
            return Err(StoreError::Integrity);
        }
        {
            let mut table = lift(self.tx.open_table(LOCKS))?;
            if let Some(row) = lift(table.get(id))? {
                if row.value() != manifest || self.added.objects != 0 {
                    return Err(StoreError::Integrity);
                }
                return Ok(self.added);
            }
            lift(table.insert(id, manifest))?;
        }
        #[cfg(test)]
        crate::tests::interrupt("selection-before");
        lift(self.tx.commit())?;
        #[cfg(test)]
        crate::tests::interrupt("selection-after");
        Ok(self.added)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn collision_aborts_all_new_objects() {
        let dir = tempfile::tempdir().unwrap();
        let store = LockArchive::open(dir.path().join("archive")).unwrap();
        let id = "a".repeat(64);
        let first = digest(b"a");
        let second = digest(b"b");
        let one = BTreeMap::from([(first.clone(), b"a".to_vec())]);
        store.put(&id, b"old", &one).unwrap();
        assert!(
            store
                .put(
                    &id,
                    b"different",
                    &BTreeMap::from([(second.clone(), b"b".to_vec())])
                )
                .is_err()
        );
        assert_eq!(store.manifest(&id).unwrap(), b"old");
        assert!(
            store
                .objects(std::iter::once((second.as_str(), 1)))
                .is_err()
        );
        assert_eq!(
            store.objects(std::iter::once((first.as_str(), 1))).unwrap(),
            one
        );
    }
}
