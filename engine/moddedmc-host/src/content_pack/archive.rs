use std::{
    fs::{File, Metadata},
    io::{self, BufRead, BufReader, BufWriter, Read, Seek, Write},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use sha2::Sha256;
use tempfile::NamedTempFile;

use super::{HashedPackFile, Pack, hex};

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

    #[cfg(all(test, windows))]
    pub fn prepare(pack: &Pack, cache: &Path) -> io::Result<(Self, bool)> {
        let cloned = Pack {
            files: pack.files.clone(),
            ..Pack::default()
        };
        let (archive, reused, _) = Self::prepare_and_hash(cloned, cache)?;
        Ok((archive, reused))
    }

    /// Computes per-file SHA-256 digests once in parallel (reused for both the ZIP reuse key and
    /// the companion asset catalog), streams the merged ZIP directly to disk without buffering the
    /// full archive in RAM, and drops uncompressed file bytes as soon as each chunk is compressed.
    pub fn prepare_and_hash(
        pack: Pack,
        cache: &Path,
    ) -> io::Result<(Self, bool, Vec<HashedPackFile>)> {
        let files: Vec<(String, Vec<u8>)> = pack.files.into_iter().collect();
        let per_file: Vec<([u8; 32], usize)> = files
            .par_iter()
            .map(|(_, bytes)| (Sha256::digest(bytes).into(), bytes.len()))
            .collect();

        let mut digest = Sha256::new();
        // Bump when changing ZIP options or input digest framing.
        digest.update(b"moddedmc-resource-zip-v3");
        for ((name, _), (file_sha256, size)) in files.iter().zip(&per_file) {
            digest.update((name.len() as u64).to_le_bytes());
            digest.update(name.as_bytes());
            digest.update((*size as u64).to_le_bytes());
            digest.update(file_sha256);
        }
        let inputs: [u8; 32] = digest.finalize().into();

        let index = cache.join("resource-pack-index.json");
        if let Some(saved) = File::open(&index)
            .ok()
            .and_then(|file| serde_json::from_reader::<_, Self>(file.take(2048)).ok())
            && saved.inputs == inputs
            && saved.is_intact(cache)
        {
            let hashed = files
                .into_iter()
                .zip(per_file)
                .map(|((path, _bytes), (digest, size))| HashedPackFile { path, digest, size })
                .collect();
            return Ok((saved, true, hashed));
        }

        let mut temp = NamedTempFile::new_in(cache)?;
        let hashed = {
            let writer = BufWriter::with_capacity(256 * 1024, temp.as_file_mut());
            let (mut writer, hashed) = Pack::write_zip_consuming(files, per_file, writer)?;
            writer.flush()?;
            hashed
        };
        let file = temp.as_file_mut();
        let size = file.stream_position()?;
        file.rewind()?;
        let (sha1, sha256) = Self::hashes(file)?;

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
        Ok((archive, false, hashed))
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
