//! A released reader opens redb for writing before it checks table types.
//! Put a distinct signature before the first database page so that its
//! initial file check fails before recovery or allocator writes.
use redb::{BackendError, StorageBackend, backends::FileBackend};
use std::{fs::File, io, ops::Bound, sync::OnceLock};

const PREFIX: u64 = 4096;
const MAGIC: &[u8; 16] = b"ELENCH-STRICT-01";

#[derive(Debug)]
pub(crate) struct StrictFile {
    file: FileBackend,
    offset: OnceLock<u64>,
}

type Result<T> = std::result::Result<T, BackendError>;

fn invalid() -> BackendError {
    BackendError::Io(io::Error::new(
        io::ErrorKind::InvalidData,
        "invalid strict file header",
    ))
}

impl StrictFile {
    pub(crate) fn new(file: File) -> Self {
        Self {
            file: FileBackend::new(file),
            offset: OnceLock::new(),
        }
    }

    // Identify the layout only after redb has the file lock. An existing
    // preview database retains its original layout and table type fence.
    fn offset(&self) -> Result<u64> {
        if let Some(offset) = self.offset.get() {
            return Ok(*offset);
        }
        let len = self.file.len()?;
        let offset = if len == 0 {
            PREFIX
        } else {
            let mut header = [0; MAGIC.len()];
            self.file.read(0, &mut header)?;
            if &header == MAGIC {
                if len <= PREFIX {
                    return Err(invalid());
                }
                PREFIX
            } else {
                0
            }
        };
        Ok(*self.offset.get_or_init(|| offset))
    }

    fn physical(&self, logical: u64) -> Result<u64> {
        logical.checked_add(self.offset()?).ok_or_else(invalid)
    }
}

// Keep redb's lock coordinates unchanged. This makes all readers and
// writers contend for the same file locks, including older binaries.
impl StorageBackend for StrictFile {
    fn len(&self) -> Result<u64> {
        let len = self.file.len()?;
        let offset = self.offset()?;
        if len == 0 {
            return Ok(0);
        }
        len.checked_sub(offset).ok_or_else(invalid)
    }

    fn read(&self, pos: u64, out: &mut [u8]) -> Result<()> {
        self.file.read(self.physical(pos)?, out)
    }

    fn set_len(&self, len: u64) -> Result<()> {
        let size = self.physical(len)?;
        let initialize = self.file.len()? == 0;
        self.file.set_len(size)?;
        if initialize {
            self.file.write(0, MAGIC)?;
        }
        Ok(())
    }

    fn write(&self, pos: u64, data: &[u8]) -> Result<()> {
        self.file.write(self.physical(pos)?, data)
    }

    fn sync_data(&self) -> Result<()> {
        self.file.sync_data()
    }
    fn close(&self) -> Result<()> {
        self.file.close()
    }
    fn try_lock_range(&self, a: Bound<u64>, b: Bound<u64>) -> Result<bool> {
        self.file.try_lock_range(a, b)
    }
    fn try_lock_shared_range(&self, a: Bound<u64>, b: Bound<u64>) -> Result<bool> {
        self.file.try_lock_shared_range(a, b)
    }
    fn lock_range(&self, a: Bound<u64>, b: Bound<u64>) -> Result<()> {
        self.file.lock_range(a, b)
    }
    fn lock_shared_range(&self, a: Bound<u64>, b: Bound<u64>) -> Result<()> {
        self.file.lock_shared_range(a, b)
    }
    fn unlock_range(&self, a: Bound<u64>, b: Bound<u64>) -> Result<()> {
        self.file.unlock_range(a, b)
    }
    fn query_lock_range(&self, a: Bound<u64>, b: Bound<u64>) -> Result<bool> {
        self.file.query_lock_range(a, b)
    }
}
