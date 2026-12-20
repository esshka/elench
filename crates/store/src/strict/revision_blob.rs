//! Keep a large canonical revision out of the small definition table.
//! Stream checks over the original bytes. Only explicit object reads
//! need to assemble the complete encoding.

use super::{Digest, Result, StoreError, lift};
use redb::{ReadTransaction, ReadableTable, TableDefinition, WriteTransaction};

const CHUNK: usize = 64 * 1024;
const PARTS: TableDefinition<(&Digest, u64), &[u8]> =
    TableDefinition::new("strict_revision_chunks");
// Canonical values always start with EL. A descriptor has a distinct prefix.
pub(super) const MARKER: &[u8] = b"R7";

pub(super) fn init(tx: &WriteTransaction) -> Result<()> {
    lift(tx.open_table(PARTS))?;
    Ok(())
}

pub(super) fn store(tx: &WriteTransaction, id: &Digest, bytes: Vec<u8>) -> Result<Vec<u8>> {
    if bytes.len() <= CHUNK {
        return Ok(bytes);
    }
    let mut parts = lift(tx.open_table(PARTS))?;
    for (index, chunk) in bytes.chunks(CHUNK).enumerate() {
        let packed = lz4_flex::block::compress(chunk);
        lift(parts.insert((id, index as u64), packed.as_slice()))?;
    }
    let mut descriptor = MARKER.to_vec();
    descriptor.extend((bytes.len() as u64).to_le_bytes());
    Ok(descriptor)
}

fn visit(
    read: &ReadTransaction,
    id: &Digest,
    raw: &[u8],
    mut consume: impl FnMut(&[u8]),
) -> Result<()> {
    let Some(length) = raw.strip_prefix(MARKER) else {
        consume(raw);
        return Ok(());
    };
    let len = u64::from_le_bytes(length.try_into().map_err(|_| StoreError::Integrity)?);
    if len <= CHUNK as u64 {
        return Err(StoreError::Integrity);
    }
    let table = lift(read.open_table(PARTS))?;
    let mut buffer = vec![0; CHUNK];
    let mut left = len;
    for index in 0..len.div_ceil(CHUNK as u64) {
        let piece = lift(table.get((id, index)))?.ok_or(StoreError::Integrity)?;
        let n = lz4_flex::block::decompress_into(piece.value(), &mut buffer)
            .map_err(|_| StoreError::Integrity)?;
        if n as u64 != left.min(CHUNK as u64) {
            return Err(StoreError::Integrity);
        }
        consume(&buffer[..n]);
        left -= n as u64;
    }
    Ok(())
}

pub(super) fn verify(read: &ReadTransaction, id: &Digest, raw: &[u8]) -> Result<()> {
    let mut hasher = blake3::Hasher::new_derive_key("elench derivation revision v1");
    visit(read, id, raw, |bytes| {
        hasher.update(bytes);
    })?;
    if hasher.finalize().as_bytes() != id {
        return Err(StoreError::Integrity);
    }
    Ok(())
}

pub(super) fn unpack(read: &ReadTransaction, id: &Digest, raw: &[u8]) -> Result<Vec<u8>> {
    let mut result = Vec::new();
    visit(read, id, raw, |chunk| result.extend_from_slice(chunk))?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;
    use elench_core::derivation::{RecordId, Revision};
    use redb::ReadableDatabase;

    #[test]
    fn revision_parts_verify_exact_bytes_and_detect_a_missing_chunk() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_strict(dir.path().join("strict")).unwrap();
        let mut revision = Revision::default();
        for n in 0_u32..4096 {
            let key = blake3::hash(&n.to_le_bytes());
            revision.records.insert(
                format!("row-{n}"),
                Some(RecordId::from_bytes(*key.as_bytes())),
            );
        }
        let (rid, body) = revision.encode().unwrap();
        assert!(body.len() > 2 * CHUNK);
        let tx = store.db.begin_write().unwrap();
        let marker = super::store(&tx, rid.as_bytes(), body.clone()).unwrap();
        assert!(marker.starts_with(MARKER));
        tx.open_table(super::super::OBJECTS)
            .unwrap()
            .insert(rid.as_bytes(), marker.as_slice())
            .unwrap();
        tx.commit().unwrap();
        let read = store.db.begin_read().unwrap();
        verify(&read, rid.as_bytes(), &marker).unwrap();
        assert_eq!(
            store
                .object("revision", rid.as_bytes())
                .unwrap()
                .encode()
                .unwrap(),
            body
        );
        assert!(verify(&read, rid.as_bytes(), b"R7").is_err());
        drop(read);
        let tx = store.db.begin_write().unwrap();
        tx.open_table(PARTS)
            .unwrap()
            .remove((rid.as_bytes(), 1))
            .unwrap();
        tx.commit().unwrap();
        let read = store.db.begin_read().unwrap();
        assert!(verify(&read, rid.as_bytes(), &marker).is_err());
        assert!(store.object("revision", rid.as_bytes()).is_err());
    }
}
