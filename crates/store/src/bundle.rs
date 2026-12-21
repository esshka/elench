//! Publish a self-contained directory. Paths come from verified digests only.
use crate::StoreError;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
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
    let parent = parent_for_export(path, manifest, objects)?;
    let stage = tempfile::tempdir_in(parent)?;
    let dir = stage.path().join("objects");
    fs::create_dir(&dir)?;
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
    publish_manifest(&stage, manifest, path, parent)
}

fn parent_for_export<'a>(
    path: &'a Path,
    manifest: &[u8],
    objects: &BTreeMap<String, Vec<u8>>,
) -> Result<&'a Path> {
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
    let mut left = MAX_BYTES;
    for (id, data) in objects {
        left = left.checked_sub(data.len()).ok_or(StoreError::Integrity)?;
        if data.len() > MAX_OBJECT || digest(data) != *id {
            return Err(StoreError::Integrity);
        }
    }
    Ok(parent)
}

fn publish_manifest(
    stage: &tempfile::TempDir,
    manifest: &[u8],
    path: &Path,
    parent: &Path,
) -> Result<()> {
    write(&stage.path().join("context.lock"), manifest)?;
    sync_dir(stage.path())?;
    #[cfg(test)]
    crate::tests::interrupt("rename-before");
    fs::rename(stage.path(), path)?;
    #[cfg(test)]
    crate::tests::interrupt("rename-after");
    sync_dir(parent)
}

const MAGIC: &[u8; 4] = b"ELP1";

/// Pack objects in manifest digest order. The v1 inventory already gives
/// each length and digest. No additional path or offset is trusted.
pub fn publish_packed(
    path: &Path,
    manifest: &[u8],
    objects: &BTreeMap<String, Vec<u8>>,
) -> Result<()> {
    let parent = parent_for_export(path, manifest, objects)?;
    let stage = tempfile::tempdir_in(parent)?;
    let file = File::create_new(stage.path().join("objects.pack"))?;
    let mut out = io::BufWriter::new(file);
    out.write_all(MAGIC)?;
    for bytes in objects.values() {
        out.write_all(bytes)?;
    }
    out.flush()?;
    out.get_ref().sync_all()?;
    drop(out);
    publish_manifest(&stage, manifest, path, parent)
}

/// Read only regular files below a fixed bundle directory.
pub struct Reader {
    dir: std::path::PathBuf,
    left: usize,
    pack: Option<io::BufReader<File>>,
}

fn read_file(path: &Path, limit: usize) -> Result<Vec<u8>> {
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
        if !fs::symlink_metadata(path)?.is_dir() {
            return Err(StoreError::Integrity);
        }
        let packed = path.join("objects.pack");
        let pack = match fs::symlink_metadata(&packed) {
            Ok(meta) => {
                if !meta.is_file() || meta.len() > MAX_BYTES as u64 + 4 || dir.try_exists()? {
                    return Err(StoreError::Integrity);
                }
                let mut input = io::BufReader::new(File::open(packed)?);
                let mut header = [0; 4];
                input.read_exact(&mut header)?;
                if &header != MAGIC {
                    return Err(StoreError::Integrity);
                }
                Some(input)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if !fs::symlink_metadata(&dir)?.is_dir() {
                    return Err(StoreError::Integrity);
                }
                None
            }
            Err(e) => return Err(e.into()),
        };
        let manifest = read_file(&path.join("context.lock"), MAX_MANIFEST)?;
        Ok((
            Self {
                dir,
                pack,
                left: MAX_BYTES,
            },
            manifest,
        ))
    }

    /// Reject trailing bytes after the last required object.
    pub fn finish(mut self) -> Result<()> {
        if let Some(input) = &mut self.pack
            && input.read(&mut [0])? != 0
        {
            return Err(StoreError::Integrity);
        }
        Ok(())
    }

    /// Read the next entry in ascending digest order.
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
        let bytes = if let Some(input) = &mut self.pack {
            let mut bytes = vec![0; len];
            input.read_exact(&mut bytes)?;
            bytes
        } else {
            read_file(&self.dir.join(id), len)?
        };
        if bytes.len() != len || digest(&bytes) != id {
            return Err(StoreError::Integrity);
        }
        Ok(bytes)
    }
}
