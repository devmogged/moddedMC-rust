use std::{
    fs::File,
    io::{self, BufRead, BufReader, BufWriter, Read, Seek, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use sha2::Sha256;
use tempfile::NamedTempFile;

use super::{Pack, hex};

#[derive(Serialize, Deserialize)]
pub(super) struct Archive {
    inputs: [u8; 32],
    pub sha1: [u8; 20],
    pub sha256: [u8; 32],
    pub size: u64,
}

impl Archive {
    pub fn path(&self, cache: &Path) -> PathBuf {
        cache.join(format!("resource-pack-{}.zip", hex(&self.sha1)))
    }

    pub fn prepare(pack: &Pack, cache: &Path) -> io::Result<(Self, bool)> {
        let mut digest = Sha256::new();
        // Bump when changing ZIP options. Frame both fields so file boundaries affect the key.
        digest.update(b"moddedmc-resource-zip-v1");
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
            && let Ok(file) = File::open(saved.path(cache))
            && file.metadata().is_ok_and(|meta| meta.len() == saved.size)
            && Self::hashes(file).is_ok_and(|hashes| hashes == (saved.sha1, saved.sha256))
        {
            return Ok((saved, true));
        }

        let mut temp = NamedTempFile::new_in(cache)?;
        pack.write_zip(BufWriter::new(temp.as_file_mut()))?
            .flush()?;
        let size = temp.as_file().metadata()?.len();
        temp.as_file_mut().rewind()?;
        let (sha1, sha256) = Self::hashes(temp.as_file())?;
        let archive = Self {
            inputs,
            sha1,
            sha256,
            size,
        };
        temp.persist(archive.path(cache)).map_err(|e| e.error)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reuse_checks_asset_paths_bytes_and_archive_integrity() -> io::Result<()> {
        let cache = tempfile::tempdir()?;
        let mut pack = Pack::default();
        pack.files.insert("first".into(), b"ab".to_vec());
        let prepare = |pack: &Pack| Archive::prepare(pack, cache.path());
        let (initial, hit) = prepare(&pack)?;
        assert!(!hit);
        assert!(prepare(&pack)?.1);

        let path = initial.path(cache.path());
        File::options().write(true).open(&path)?.write_all(b"XX")?;
        let (repaired, hit) = prepare(&pack)?;
        assert!(!hit);
        assert_eq!(initial.sha256, repaired.sha256);
        assert!(prepare(&pack)?.1);

        pack.files.clear();
        pack.files.insert("firsta".into(), b"b".to_vec());
        let (renamed, hit) = prepare(&pack)?;
        assert!(!hit);
        assert_ne!(initial.sha256, renamed.sha256);
        pack.files.insert("firsta".into(), b"c".to_vec());
        assert!(!prepare(&pack)?.1);
        Ok(())
    }
}
