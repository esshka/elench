//! Ordered, bounded, content-defined pages. Only this format uses the larger limit.
use super::{Body, Bundle, Compact, INVALID, LIMIT, Manifest, Result, Selection, describe};
use elench_store::{StoreError, bundle};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
};

pub(super) const FORMAT: &str = "elench.selection.pages.v1";
const MAGIC: &[u8; 4] = b"ELS1";
const MIN: usize = 64 << 10;
const MAX: usize = 1 << 20;
const TOTAL: usize = 2 << 30;
const COUNT: usize = TOTAL / MIN;
const STORED: usize = MAX + MAX / 255 + 32;

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

pub(super) fn manifest(dir: &Path) -> Result<Vec<u8>> {
    let path = dir.join("context.lock");
    let read = || -> io::Result<Vec<u8>> {
        if !fs::symlink_metadata(dir)?.is_dir() || !fs::symlink_metadata(&path)?.is_file() {
            return Err(invalid());
        }
        let mut raw = Vec::new();
        File::open(path)?
            .take(bundle::MAX_MANIFEST as u64 + 1)
            .read_to_end(&mut raw)?;
        if raw.len() > bundle::MAX_MANIFEST {
            return Err(invalid());
        }
        Ok(raw)
    };
    Ok(read().map_err(StoreError::from)?)
}

pub(super) fn publish(
    path: &Path,
    write: impl FnOnce(&mut File) -> Result<Manifest>,
) -> Result<String> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if path.try_exists().map_err(StoreError::from)? {
        return Err(INVALID);
    }
    let stage = tempfile::tempdir_in(parent).map_err(StoreError::from)?;
    let mut file = File::create_new(stage.path().join("objects.pack")).map_err(StoreError::from)?;
    file.write_all(MAGIC).map_err(StoreError::from)?;
    let manifest = write(&mut file)?;
    let bytes = serde_json::to_vec(&manifest)?;
    if bytes.len() > bundle::MAX_MANIFEST {
        return Err(LIMIT);
    }
    file.sync_all().map_err(StoreError::from)?;
    drop(file);
    let commit = || -> io::Result<()> {
        let mut lock = File::create_new(stage.path().join("context.lock"))?;
        lock.write_all(&bytes)?;
        lock.sync_all()?;
        drop(lock);
        #[cfg(unix)]
        File::open(stage.path())?.sync_all()?;
        if path.try_exists()? {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        fs::rename(stage.path(), path)?;
        #[cfg(unix)]
        File::open(parent)?.sync_all()?;
        Ok(())
    };
    commit().map_err(StoreError::from)?;
    Ok(manifest.id)
}

// The low 17 bits depend only on recent bytes. A short edit can then
// change page boundaries locally without shifting all subsequent pages.
fn boundary(bytes: &[u8]) -> Option<usize> {
    let mut hash = 0_u32;
    for (i, &byte) in bytes.iter().take(MAX).enumerate() {
        let mixed = (u32::from(byte) + 1)
            .wrapping_mul(0x9e37_79b1)
            .rotate_left(11);
        hash = (hash << 1).wrapping_add(mixed);
        if i + 1 >= MIN && hash.trailing_zeros() >= 17 {
            return Some(i + 1);
        }
    }
    (bytes.len() >= MAX).then_some(MAX)
}

pub(super) trait Target {
    fn send(&mut self, id: &str, data: &[u8]) -> io::Result<()>;
}
impl Target for File {
    fn send(&mut self, _: &str, data: &[u8]) -> io::Result<()> {
        self.write_all(data)
    }
}
fn page(file: &mut dyn Target, body: &mut Body, bytes: &[u8]) -> io::Result<()> {
    if body.chunks.len() >= COUNT {
        return Err(invalid());
    }
    let data = lz4_flex::block::compress_prepend_size(bytes);
    let id = bundle::digest(&data);
    file.send(&id, &data)?;
    body.chunks.push((id, data.len()));
    Ok(())
}

// Entire pages can span serializer writes. Keep only one incomplete page.
struct Sink<'a> {
    file: &'a mut dyn Target,
    body: &'a mut Body,
    bytes: Vec<u8>,
    left: usize,
}
impl Write for Sink<'_> {
    fn write(&mut self, mut data: &[u8]) -> io::Result<usize> {
        let n = data.len();
        self.left = self.left.checked_sub(n).ok_or_else(invalid)?;
        while !data.is_empty() {
            let take = (MAX - self.bytes.len()).min(data.len());
            self.bytes.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.bytes.len() == MAX {
                let mut rest = self.bytes.as_slice();
                while let Some(len) = boundary(rest) {
                    page(self.file, self.body, &rest[..len])?;
                    rest = &rest[len..];
                }
                let remaining = rest.len();
                self.bytes.copy_within(MAX - remaining.., 0);
                self.bytes.truncate(remaining);
            }
        }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn encode<T: serde::Serialize>(value: &T, writer: impl Write) -> Result<()> {
    let mut buffer = io::BufWriter::with_capacity(MIN, writer);
    postcard::to_io(value, &mut buffer).map_err(|_| INVALID)?;
    buffer.flush().map_err(StoreError::from)?;
    Ok(())
}

pub(super) fn save(path: &Path, selection: &Selection, proof: &Compact) -> Result<String> {
    let mut body = describe(selection, &[]);
    body.format = FORMAT.into();
    save_payload(path, body, selection, &(selection, proof))
}

pub(super) fn save_payload(
    path: &Path,
    body: Body,
    selection: &Selection,
    payload: &impl serde::Serialize,
) -> Result<String> {
    publish(path, |file| write_payload(file, body, selection, payload))
}

pub(super) fn write_payload(
    file: &mut dyn Target,
    mut body: Body,
    selection: &Selection,
    payload: &impl serde::Serialize,
) -> Result<Manifest> {
    if selection
        .graph
        .nodes
        .iter()
        .any(|n| n.text.len() > bundle::MAX_OBJECT)
    {
        return Err(LIMIT);
    }
    let mut writer = Sink {
        file,
        body: &mut body,
        bytes: Vec::with_capacity(MAX),
        left: TOTAL,
    };
    encode(payload, &mut writer)?;
    let mut rest = writer.bytes.as_slice();
    while !rest.is_empty() {
        let len = boundary(rest).unwrap_or(rest.len());
        page(writer.file, writer.body, &rest[..len]).map_err(StoreError::from)?;
        rest = &rest[len..];
    }
    Ok(Manifest {
        id: body.identity()?,
        body,
    })
}

struct Pages<'a> {
    file: File,
    chunks: std::slice::Iter<'a, (String, usize)>,
    left: usize,
    page: io::Cursor<Vec<u8>>,
    digest: blake3::Hasher,
}

impl Read for Pages<'_> {
    fn read(&mut self, dest: &mut [u8]) -> io::Result<usize> {
        if dest.is_empty() {
            return Ok(0);
        }
        let n = self.page.read(dest)?;
        if n != 0 {
            return Ok(n);
        }
        let Some((id, len)) = self.chunks.next() else {
            return Ok(0);
        };
        let bytes = unpack(
            &mut self.file,
            id,
            *len,
            &mut self.left,
            self.chunks.len() == 0,
        )?;
        self.digest.update(&bytes);
        self.page = io::Cursor::new(bytes);
        self.page.read(dest)
    }
}

pub(super) fn read<T: serde::de::DeserializeOwned + serde::Serialize>(
    path: &Path,
    body: &Body,
) -> Result<T> {
    let mut reader = Pages {
        file: input(path, body).map_err(StoreError::from)?,
        chunks: body.chunks.iter(),
        left: TOTAL,
        page: io::Cursor::default(),
        digest: blake3::Hasher::new(),
    };
    let mut scratch = vec![0; bundle::MAX_OBJECT];
    let (value, _): (T, _) = postcard::from_io((&mut reader, &mut scratch)).map_err(|_| INVALID)?;
    if reader.read(&mut [0]).map_err(StoreError::from)? != 0 {
        return Err(INVALID);
    }
    let mut canonical = blake3::Hasher::new();
    encode(&value, &mut canonical)?;
    if canonical.finalize() != reader.digest.finalize() {
        return Err(INVALID);
    }
    Ok(value)
}

pub(super) fn input(path: &Path, body: &Body) -> io::Result<File> {
    let pack = path.join("objects.pack");
    let len = body.chunks.iter().try_fold(4_usize, |n, (_, size)| {
        if !(5..=STORED).contains(size) {
            return Err(invalid());
        }
        n.checked_add(*size).ok_or_else(invalid)
    })?;
    let meta = fs::symlink_metadata(&pack)?;
    if body.chunks.is_empty()
        || body.chunks.len() > COUNT
        || !meta.is_file()
        || meta.len() != len as u64
        || path.join("objects").try_exists()?
    {
        return Err(invalid());
    }
    let mut file = File::open(pack)?;
    let mut magic = [0; 4];
    file.read_exact(&mut magic)?;
    if &magic != MAGIC {
        return Err(invalid());
    }
    Ok(file)
}

fn unpack(
    file: &mut File,
    id: &str,
    len: usize,
    left: &mut usize,
    last: bool,
) -> io::Result<Vec<u8>> {
    let mut compressed = vec![0; len];
    file.read_exact(&mut compressed)?;
    if bundle::digest(&compressed) != id {
        return Err(invalid());
    }
    let (size, block) = lz4_flex::block::uncompressed_size(&compressed).map_err(|_| invalid())?;
    if size > MAX || size == 0 || (!last && size < MIN) {
        return Err(invalid());
    }
    *left = left.checked_sub(size).ok_or_else(invalid)?;
    let mut bytes = vec![0; size];
    if lz4_flex::block::decompress_into(block, &mut bytes).map_err(|_| invalid())? != size
        || boundary(&bytes).map_or(!last, |n| n != size)
    {
        return Err(invalid());
    }
    Ok(bytes)
}

pub(super) fn open(path: &Path, manifest: Manifest) -> Result<Bundle> {
    let body = &manifest.body;
    let (selection, proof): (Selection, Compact) = read(path, body)?;
    let mut expected = describe(&selection, &[]);
    expected.format = FORMAT.into();
    expected.chunks.clone_from(&body.chunks);
    if *body != expected {
        return Err(INVALID);
    }
    let graph = selection.validate()?;
    let checked = proof.check(&selection, &graph)?;
    Ok(Bundle {
        id: manifest.id,
        selection,
        proof: None,
        compact: Some(checked),
        decision_only: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Seek;

    #[test]
    fn refuse_oversize_page_even_with_correct_digest() {
        let mut file = tempfile::tempfile().unwrap();
        let data = [255, 255, 255, 255, 0];
        file.write_all(&data).unwrap();
        file.rewind().unwrap();
        let mut left = TOTAL;
        assert!(
            unpack(
                &mut file,
                &bundle::digest(&data),
                data.len(),
                &mut left,
                true
            )
            .is_err()
        );
        assert_eq!(left, TOTAL);
    }

    #[test]
    fn page_limits_and_final_short_page() {
        let bytes = vec![42; 2 * MAX];
        assert_eq!(boundary(&bytes), Some(MAX));
        assert_eq!(boundary(&bytes[..MIN - 1]), None);
        let mut file = tempfile::tempfile().unwrap();
        let data = lz4_flex::block::compress_prepend_size(&bytes[..100]);
        file.write_all(&data).unwrap();
        let mut left = 100;
        for last in [false, true, true] {
            file.rewind().unwrap();
            let before = left;
            assert_eq!(
                unpack(
                    &mut file,
                    &bundle::digest(&data),
                    data.len(),
                    &mut left,
                    last
                )
                .is_ok(),
                last && before == 100
            );
        }
    }
}
