//! Publish a self-contained directory. Paths come from verified digests only.
use crate::StoreError;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

type Result<T> = std::result::Result<T, StoreError>;

pub const MAX_MANIFEST: usize = 16 << 20;
pub const MAX_OBJECTS: usize = 65_536;
pub const MAX_BYTES: usize = 256 << 20;
pub const MAX_OBJECT: usize = 32 << 20;

#[must_use]
pub fn digest(data: &[u8]) -> String {
    blake3::Hash::from_bytes(blake3::derive_key("elench portable blob v1", data)).to_string()
}

fn write(path: &Path, data: &[u8]) -> Result<()> {
    let mut file = File::create_new(path)?;
    file.write_all(data)?;
    file.sync_all()?;
    Ok(())
}

fn sync_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// The destination must be new. A failed write cannot replace an old lock.
pub fn publish(path: &Path, manifest: &[u8], objects: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if path.try_exists()? {
        return Err(io::Error::from(io::ErrorKind::AlreadyExists).into());
    }
    if manifest.len() > MAX_MANIFEST || objects.len() > MAX_OBJECTS {
        return Err(StoreError::Integrity);
    }
    let stage = tempfile::tempdir_in(parent)?;
    let dir = stage.path().join("objects");
    fs::create_dir(&dir)?;
    let mut left = MAX_BYTES;
    for (id, data) in objects {
        left = left.checked_sub(data.len()).ok_or(StoreError::Integrity)?;
        if data.len() > MAX_OBJECT || digest(data) != *id {
            return Err(StoreError::Integrity);
        }
        write(&dir.join(id), data)?;
    }
    sync_dir(&dir)?;
    write(&stage.path().join("context.lock"), manifest)?;
    sync_dir(stage.path())?;
    fs::rename(stage.path(), path)?;
    sync_dir(parent)
}
