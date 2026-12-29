//! A read-only view of a store file. It never writes to the file, and a process that has
//! the file open with `Store::open_shared` can write at the same time.

use std::fs::File;
use std::path::Path;

use redb::{Builder, ConcurrencyMode, Database, ReadOnlyDatabase, ReadableDatabase, ReadableTable};

use super::delta::MAX_DEPTH;
use super::strict::{STRICT_META, StrictFile};
use super::{
    GENERATIONS, Generation, META, StoreError, lift, read_generation, read_head, read_ids, retry,
};

pub struct StoreReader {
    db: ReadOnlyDatabase,
    strict: bool,
    /// The data is from a repaired copy.
    #[cfg(test)]
    is_repaired: bool,
}

#[cfg(test)]
mod tests;

pub(super) fn shared() -> Builder {
    let mut builder = Database::builder();
    builder.set_concurrency_mode(ConcurrencyMode::SingleWriter);
    builder
}

impl StoreReader {
    /// Opens a compatible or a strict store. `StoreError::is_locked` is true if a process
    /// has the file open for more than one second and does not share it.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        retry(|| Self::open_now(path.as_ref()))
    }

    fn open_now(path: &Path) -> Result<Self, StoreError> {
        let file = File::open(path)?;
        let mut opened = Self::attach(file.try_clone()?, &shared());
        if opened.as_ref().is_err_and(StoreError::is_unsupported) {
            opened = Self::attach(file.try_clone()?, &Database::builder());
        }
        match opened {
            Err(StoreError::Database(redb::Error::RepairAborted)) => Self::repaired(file),
            opened => opened,
        }
    }

    fn attach(file: File, builder: &Builder) -> Result<Self, StoreError> {
        // The backend finds the strict header itself. A file with no header stays as it is.
        let db = lift(builder.open_read_only_with_backend(StrictFile::new(file, true)))?;
        let strict = {
            let read = lift(db.begin_read())?;
            read.open_table(STRICT_META).is_ok()
        };
        Ok(Self {
            db,
            strict,
            #[cfg(test)]
            is_repaired: false,
        })
    }

    /// A process that was killed leaves a file that needs a repair. The repair writes, so
    /// it uses a copy. The copy has no name: the system erases it when the reader closes.
    fn repaired(mut file: File) -> Result<Self, StoreError> {
        let before = file.metadata()?;
        let mut copy = tempfile::tempfile()?;
        std::io::Seek::rewind(&mut file)?;
        std::io::copy(&mut file, &mut copy)?;
        let after = file.metadata()?;
        if (before.len(), before.modified()?) != (after.len(), after.modified()?) {
            // A new process opened the file during the copy.
            return Err(StoreError::Database(redb::Error::DatabaseAlreadyOpen));
        }
        let writer = StrictFile::new(copy.try_clone()?, true);
        drop(lift(Database::builder().create_with_backend(writer))?);
        let reader = Self::attach(copy, &Database::builder())?;
        #[cfg(test)]
        let reader = Self {
            is_repaired: true,
            ..reader
        };
        Ok(reader)
    }

    /// `None` for a store with no generation.
    pub fn head_generation(&self) -> Result<Option<u64>, StoreError> {
        let meta = if self.strict { STRICT_META } else { META };
        read_head(&lift(self.db.begin_read())?, meta)
    }

    /// All stored generation numbers, in increasing order.
    pub fn generation_ids(&self) -> Result<Vec<u64>, StoreError> {
        read_ids(&lift(self.db.begin_read())?)
    }

    /// A digest of the stored bytes of a generation. In one file, a number has one
    /// generation. After a restore of an old copy, a number can have a different one.
    pub fn fingerprint(&self, id: u64) -> Result<[u8; 32], StoreError> {
        let read = lift(self.db.begin_read())?;
        let generations = lift(read.open_table(GENERATIONS))?;
        let mut digest = blake3::Hasher::new();
        // ponytail: this includes the records that a graph is built from, but not after a
        // rollback to a much older generation. Go through the parents if this occurs.
        for row in lift(generations.range(id.saturating_sub(MAX_DEPTH.into())..=id))? {
            digest.update(lift(row)?.1.value());
        }
        Ok(*digest.finalize().as_bytes())
    }

    pub fn generation(&self, id: u64) -> Result<Generation, StoreError> {
        Ok(read_generation(&lift(self.db.begin_read())?, id, self.strict)?.0)
    }
}
