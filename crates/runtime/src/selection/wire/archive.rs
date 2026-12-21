//! The archive stores the same pages and manifest as a standalone export.
use super::{Compact, INVALID, Manifest, Result, describe, pack};
use crate::LocalEngine;
use elench_store::{Added, LockArchive, StoreError};
use std::{io::Write, path::Path};

type Parts = Vec<Vec<(String, usize)>>;
struct Split {
    tx: elench_store::SelectionWriter,
    parts: Parts,
}

impl pack::Target for Split {
    fn send(&mut self, _: &str, data: &[u8]) -> std::io::Result<()> {
        let mut parts = Vec::new();
        let mut hash = 0u32;
        let mut start = 0;
        for (i, &byte) in data.iter().enumerate() {
            let mixed = (u32::from(byte) + 1).wrapping_mul(0x9e37_79b1) >> 19;
            hash = (hash << 1).wrapping_add(mixed);
            let end = i + 1;
            if end == data.len()
                || end - start >= 65536
                || (end - start >= 4096 && hash.trailing_zeros() >= 13)
            {
                let part = &data[start..end];
                let id = elench_store::bundle::digest(part);
                self.tx.page(&id, part).map_err(std::io::Error::other)?;
                parts.push((id, part.len()));
                start = end;
                hash = 0;
            }
        }
        self.parts.push(parts);
        Ok(())
    }
}

pub struct SelectionArchive {
    store: LockArchive,
    last: Option<(Vec<u8>, String)>,
}

impl SelectionArchive {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Ok(Self {
            store: LockArchive::open(path)?,
            last: None,
        })
    }

    /// Reuse the last immutable revision only after checking all its pages.
    /// An edit always runs a new solve and checks all selected records.
    pub fn save(&mut self, db: &LocalEngine) -> Result<(String, Added)> {
        let revision = db.selection_revision()?;
        if let Some((key, id)) = &self.last
            && *key == revision
        {
            self.copy(id, &mut std::io::sink())?;
            return Ok((id.clone(), Added::default()));
        }
        let selection = db.trace_context()?;
        let proof = Compact::capture(db, &selection)?;
        let mut body = describe(&selection, &[]);
        body.format = pack::FORMAT.into();
        let mut tx = Split {
            tx: self.store.selection_writer()?,
            parts: vec![],
        };
        let manifest = pack::write_payload(&mut tx, body, &selection, &(&selection, &proof))?;
        let added = tx
            .tx
            .commit(&manifest.id, &serde_json::to_vec(&(&manifest, &tx.parts))?)?;
        self.last = Some((revision, manifest.id.clone()));
        Ok((manifest.id, added))
    }

    fn copy(&self, id: &str, dst: &mut impl Write) -> Result<Manifest> {
        let bytes = self.store.manifest(id)?;
        let (manifest, parts): (Manifest, Parts) = serde_json::from_slice(&bytes)?;
        if serde_json::to_vec(&(&manifest, &parts))? != bytes
            || parts.len() != manifest.body.chunks.len()
            || manifest.id != id
            || manifest.body.identity()? != id
            || manifest.body.format != pack::FORMAT
            || manifest.body.chunks.len() > 32_768
            || manifest.body.chunks.is_empty()
        {
            return Err(INVALID);
        }
        for ((key, len), page) in manifest.body.chunks.iter().zip(parts) {
            if *len > 2 << 20
                || page.len() > 514
                || page.iter().any(|(_, n)| *n > 65536)
                || page.iter().map(|(_, n)| *n).sum::<usize>() != *len
            {
                return Err(INVALID);
            }
            let objects = self
                .store
                .objects(page.iter().map(|(id, n)| (id.as_str(), *n)))?;
            let mut raw = Vec::with_capacity(*len);
            for (id, _) in page {
                raw.extend_from_slice(objects.get(&id).ok_or(INVALID)?);
            }
            if elench_store::bundle::digest(&raw) != *key {
                return Err(INVALID);
            }
            dst.write_all(&raw).map_err(StoreError::from)?;
        }
        Ok(manifest)
    }

    /// Transfer one immutable lock. The receiver needs no access to the archive.
    pub fn export(&self, id: &str, path: impl AsRef<Path>) -> Result<()> {
        pack::publish(path.as_ref(), |file| self.copy(id, file))?;
        Ok(())
    }
}
