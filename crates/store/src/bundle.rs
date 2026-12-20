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
    }
    // Commit independent blobs concurrently. Wait for all file barriers
    // before publishing a directory entry for the manifest.
    let entries: Vec<_> = objects.iter().collect();
    std::thread::scope(|scope| -> Result<()> {
        let mut jobs = Vec::new();
        let dir = &dir;
        for group in entries.chunks(entries.len().div_ceil(8).max(1)) {
            jobs.push(
                std::thread::Builder::new().spawn_scoped(scope, move || -> Result<()> {
                    for &(id, data) in group {
                        write(&dir.join(id), data)?;
                    }
                    Ok(())
                })?,
            );
        }
        for job in jobs {
            job.join().map_err(|_| StoreError::Integrity)??;
        }
        Ok(())
    })?;
    sync_dir(&dir)?;
    write(&stage.path().join("context.lock"), manifest)?;
    sync_dir(stage.path())?;
    fs::rename(stage.path(), path)?;
    sync_dir(parent)
}

/// Read only regular files below a fixed bundle directory.
pub struct Reader {
    dir: std::path::PathBuf,
    left: usize,
}

fn read_file(path: &Path, limit: usize) -> Result<Vec<u8>> {
    use std::io::Read;
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err(StoreError::Integrity);
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(StoreError::Integrity);
    }
    Ok(bytes)
}

impl Reader {
    pub fn open(path: &Path) -> Result<(Self, Vec<u8>)> {
        let dir = path.join("objects");
        if !fs::symlink_metadata(path)?.is_dir() || !fs::symlink_metadata(&dir)?.is_dir() {
            return Err(StoreError::Integrity);
        }
        let manifest = read_file(&path.join("context.lock"), MAX_MANIFEST)?;
        Ok((
            Self {
                dir,
                left: MAX_BYTES,
            },
            manifest,
        ))
    }

    pub fn object(&mut self, id: &str, len: usize) -> Result<Vec<u8>> {
        if id.len() != 64
            || !id
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            || len > MAX_OBJECT
        {
            return Err(StoreError::Integrity);
        }
        self.left = self.left.checked_sub(len).ok_or(StoreError::Integrity)?;
        let bytes = read_file(&self.dir.join(id), len)?;
        if bytes.len() != len || digest(&bytes) != id {
            return Err(StoreError::Integrity);
        }
        Ok(bytes)
    }
}
