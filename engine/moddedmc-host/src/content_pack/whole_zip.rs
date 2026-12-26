//! Host preflight for an archive-only game offer. The client verifies both exact
//! archive digests and actual decoded bytes/CRCs before publishing its download.

use std::collections::HashSet;
use std::{fs, io, path::Path};

const MAX_ENTRIES: usize = 200_000;
const MAX_CENTRAL_BYTES: u64 = 32 * 1024 * 1024;
const MAX_EXPANDED_BYTES: u64 = 512 * 1024 * 1024;
const MAX_ENTRY_BYTES: u64 = 64 * 1024 * 1024;

fn safe_path(name: &str) -> bool {
    name == "pack.mcmeta"
        || (name.len() <= 512
            && name.starts_with("assets/")
            && name.split('/').all(|part| {
                !part.is_empty()
                    && part != "."
                    && part != ".."
                    && part.bytes().all(|c| {
                        c.is_ascii_lowercase()
                            || c.is_ascii_digit()
                            || matches!(c, b'_' | b'-' | b'.')
                    })
            }))
}

pub(super) fn validate_metadata(path: &Path, expected_size: u64) -> io::Result<()> {
    if fs::metadata(path)?.len() != expected_size {
        return Err(io::Error::other("whole ZIP size changed"));
    }
    // This is the host's own generated immutable pack. Avoid advertising an
    // archive that cannot fit the matching client's separate whole-ZIP bounds.
    let mut archive = super::open_asset_archive(path)?;
    if archive.is_empty()
        || archive.len() > MAX_ENTRIES
        || archive.offset() != 0
        || expected_size
            .checked_sub(archive.central_directory_start())
            .is_none_or(|bytes| bytes > MAX_CENTRAL_BYTES)
    {
        return Err(io::Error::other("whole ZIP directory exceeds its bounds"));
    }
    let mut names = HashSet::with_capacity(archive.len());
    let mut total = 0u64;
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index).map_err(io::Error::other)?;
        let name = std::str::from_utf8(entry.name_raw()).map_err(io::Error::other)?;
        if entry.is_dir()
            || !safe_path(name)
            || !names.insert(name.to_owned())
            || entry.size() > MAX_ENTRY_BYTES
        {
            return Err(io::Error::other("invalid whole ZIP path or entry size"));
        }
        total = total
            .checked_add(entry.size())
            .filter(|total| *total <= MAX_EXPANDED_BYTES)
            .ok_or_else(|| io::Error::other("whole ZIP expanded size exceeds its bounds"))?;
    }
    if !names.contains("pack.mcmeta") {
        return Err(io::Error::other("whole ZIP is missing pack metadata"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};

    #[test]
    fn permits_the_synthetic_large_object_but_not_an_invalid_resource_path() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("pack.zip");
        let create = |name: &str| -> io::Result<u64> {
            let mut zip = ZipWriter::new(fs::File::create(&path)?);
            let options =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            zip.start_file("pack.mcmeta", options)
                .map_err(io::Error::other)?;
            zip.write_all(b"{}")?;
            zip.start_file(name, options).map_err(io::Error::other)?;
            let zeros = vec![0; 64 * 1024];
            for _ in 0..128 {
                zip.write_all(&zeros)?;
            }
            zip.write_all(&[1])?;
            drop(zip.finish().map_err(io::Error::other)?);
            Ok(fs::metadata(&path)?.len())
        };
        let valid_size = create("assets/fixture/data/placeholder.txt")?;
        validate_metadata(&path, valid_size)?;
        assert!(validate_metadata(&path, valid_size + 1).is_err());
        let unsafe_size = create("assets/fixture/../bad.txt")?;
        assert!(validate_metadata(&path, unsafe_size).is_err());
        Ok(())
    }
}
