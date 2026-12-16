use std::{
    fs::{File, Metadata},
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use sha2::Sha256;
use tempfile::NamedTempFile;

use super::{Pack, hex};

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Archive {
    inputs: [u8; 32],
    pub sha1: [u8; 20],
    pub sha256: [u8; 32],
    pub size: u64,
    #[serde(default)]
    pub modified: Option<(u64, u32)>,
}

impl Archive {
    pub fn path(&self, cache: &Path) -> PathBuf {
        cache.join(format!("resource-pack-{}.zip", hex(&self.sha1)))
    }

    pub fn prepare(pack: &Pack, cache: &Path) -> io::Result<(Self, bool)> {
        let mut digest = Sha256::new();
        // Bump when changing ZIP options. Frame both fields so file boundaries affect the key.
        digest.update(b"moddedmc-resource-zip-v2");
        for (name, bytes) in &pack.files {
            digest.update((name.len() as u64).to_le_bytes());
            digest.update(name.as_bytes());
            digest.update((bytes.len() as u64).to_le_bytes());
            digest.update(bytes);
        }
        let inputs = digest.finalize().into();
        let index = cache.join("resource-pack-index.json");
        if let Some(saved) = File::open(&index)
            .ok()
            .and_then(|file| serde_json::from_reader::<_, Self>(file.take(2048)).ok())
            && saved.inputs == inputs
            && saved.is_intact(cache)
        {
            return Ok((saved, true));
        }

        let zip_bytes = pack.write_zip(io::Cursor::new(Vec::new()))?.into_inner();
        let size = zip_bytes.len() as u64;
        let mut temp = NamedTempFile::new_in(cache)?;
        let (write_res, (sha1, sha256)) = rayon::join(
            || temp.as_file_mut().write_all(&zip_bytes),
            || {
                rayon::join(
                    || -> [u8; 20] { Sha1::digest(&zip_bytes).into() },
                    || -> [u8; 32] { Sha256::digest(&zip_bytes).into() },
                )
            },
        );
        write_res?;
        let mut archive = Self {
            inputs,
            sha1,
            sha256,
            size,
            modified: None,
        };
        let path = archive.path(cache);
        let persisted = temp.persist(&path).map_err(|e| e.error)?;
        archive.modified = persisted.metadata().ok().and_then(|meta| file_mtime(&meta));
        // The resource pack can still be served when its reuse index cannot be published.
        let save = || -> io::Result<()> {
            let mut temp = NamedTempFile::new_in(cache)?;
            temp.write_all(&serde_json::to_vec(&archive)?)?;
            temp.persist(index).map_err(|e| e.error)?;
            Ok(())
        };
        if let Err(error) = save() {
            tracing::warn!("moddedmc: cannot save resource pack index: {error}");
        }
        Ok((archive, false))
    }

    /// Verifies that the persisted archive still exists with the recorded size.
    /// When the nanosecond modification timestamp also matches what we wrote, skip
    /// re-reading and re-hashing the multi-tens-of-MB ZIP on warm restarts; fall back
    /// to full SHA-1 + SHA-256 verification if the timestamp is absent or changed.
    pub(super) fn is_intact(&self, cache: &Path) -> bool {
        let Ok(file) = File::open(self.path(cache)) else {
            return false;
        };
        let Ok(meta) = file.metadata() else {
            return false;
        };
        if meta.len() != self.size {
            return false;
        }
        if self.modified.is_some() && file_mtime(&meta) == self.modified {
            return true;
        }
        Self::hashes(file).is_ok_and(|hashes| hashes == (self.sha1, self.sha256))
    }

    pub(super) fn hashes(file: impl Read) -> io::Result<([u8; 20], [u8; 32])> {
        let mut reader = BufReader::with_capacity(64 * 1024, file);
        let mut sha1 = Sha1::new();
        let mut sha256 = Sha256::new();
        loop {
            let bytes = reader.fill_buf()?;
            if bytes.is_empty() {
                break;
            }
            sha1.update(bytes);
            sha256.update(bytes);
            let len = bytes.len();
            reader.consume(len);
        }
        Ok((sha1.finalize().into(), sha256.finalize().into()))
    }
}

fn file_mtime(meta: &Metadata) -> Option<(u64, u32)> {
    let duration = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some((duration.as_secs(), duration.subsec_nanos()))
}
