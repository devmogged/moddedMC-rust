//! Zero-extraction access to `.mmc` package `assets/`, `data/`, and `pack.mcmeta` entries.
//!
//! Instead of extracting tens of thousands of small resource files onto disk (which dominates
//! fresh-boot latency on Windows NTFS), the host extracts only the native library and serves
//! `assets/` and `data/` directly from the `.mmc` ZIP archive.

use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{Cursor, Read, Seek},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use pumpkin_core::data::datapack::DatapackArchive;
use rayon::prelude::*;
use zip::ZipArchive;

/// Resource handle attached to a loaded mod: either a bare directory (dev/tests) or a `.mmc` ZIP.
#[derive(Clone)]
pub enum PackageResources {
    #[allow(dead_code)]
    Dir(PathBuf),
    Archive(Arc<MmcArchive>),
}

/// An indexed `.mmc` ZIP archive whose `assets/`, `data/`, and `pack.mcmeta` entries are read
/// directly without extracting loose files to disk.
pub struct MmcArchive {
    /// Content-addressed package key (`<stem>-<sha256_16>`).
    pub key: String,
    /// On-disk path to the `.mmc` archive.
    pub path: PathBuf,
    /// Archive-root notice written by pack-mod.ps1. Never indexed as gameplay data.
    pub(crate) root_notice: Option<(usize, u64)>,
    /// Sorted list of all `data/...` and `pack.mcmeta` paths.
    data_paths: Box<[Box<str>]>,
    /// Parallel `(zip_entry_index, uncompressed_size)` for `data_paths`.
    data_meta: Box<[(u32, u64)]>,
    /// Sorted list of all `assets/...` paths.
    asset_paths: Box<[Box<str>]>,
    /// Parallel `(zip_entry_index, uncompressed_size)` for `asset_paths`.
    asset_meta: Box<[(u32, u64)]>,
    /// Lazily opened file-backed ZIP reader reused across single-entry asset reads during
    /// `content_pack` build without holding the entire `.mmc` (including the native library) in RAM.
    reader: Mutex<Option<ZipArchive<File>>>,
}

impl MmcArchive {
    /// Indexes a `.mmc` archive already loaded into memory without retaining the raw `.mmc` bytes
    /// (which also include the large native library). Subsequent bulk reads hit the OS page cache.
    #[cfg(test)]
    pub fn from_bytes(key: String, path: PathBuf, bytes: &[u8]) -> Result<Arc<Self>, String> {
        let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|error| error.to_string())?;
        Self::index_zip(key, path, &mut zip)
    }

    /// Indexes a `.mmc` archive by reading only its ZIP central directory from disk.
    pub fn from_file(key: String, path: PathBuf) -> Result<Arc<Self>, String> {
        let file = File::open(&path).map_err(|error| error.to_string())?;
        let mut zip = ZipArchive::new(file).map_err(|error| error.to_string())?;
        Self::index_zip(key, path, &mut zip)
    }

    fn index_zip<R: Read + Seek>(
        key: String,
        path: PathBuf,
        zip: &mut ZipArchive<R>,
    ) -> Result<Arc<Self>, String> {
        let mut data_entries: Vec<(Box<str>, u32, u64)> = Vec::new();
        let mut asset_entries: Vec<(Box<str>, u32, u64)> = Vec::new();
        let mut root_notice = None;
        for index in 0..zip.len() {
            let entry = zip.by_index_raw(index).map_err(|error| error.to_string())?;
            let Some(relative) = entry.enclosed_name() else {
                let name = entry.name().unwrap_or_default();
                return Err(format!("unsafe path in mod package: {name}"));
            };
            if entry.is_dir() {
                continue;
            }
            let rel = normalize_relative(&relative);
            let is_data = rel.starts_with("data/") || rel == "pack.mcmeta";
            let is_asset = rel.starts_with("assets/");
            if !is_data && !is_asset {
                if entry.name_raw() == b"LICENSE.md" {
                    root_notice.get_or_insert((index, entry.size()));
                }
                continue;
            }
            let Ok(index_u32) = u32::try_from(index) else {
                return Err(format!("too many entries in mod package: {index}"));
            };
            let item = (rel.into_boxed_str(), index_u32, entry.size());
            if is_data {
                data_entries.push(item);
            } else {
                asset_entries.push(item);
            }
        }
        // Stable sort preserves first occurrence in the ZIP so dedup keeps the earliest index.
        data_entries.sort_by(|a, b| a.0.cmp(&b.0));
        data_entries.dedup_by(|a, b| a.0 == b.0);
        asset_entries.sort_by(|a, b| a.0.cmp(&b.0));
        asset_entries.dedup_by(|a, b| a.0 == b.0);
        let (data_paths, data_meta): (Vec<_>, Vec<_>) = data_entries
            .into_iter()
            .map(|(p, idx, sz)| (p, (idx, sz)))
            .unzip();
        let (asset_paths, asset_meta): (Vec<_>, Vec<_>) = asset_entries
            .into_iter()
            .map(|(p, idx, sz)| (p, (idx, sz)))
            .unzip();
        Ok(Arc::new(Self {
            key,
            path,
            root_notice,
            data_paths: data_paths.into_boxed_slice(),
            data_meta: data_meta.into_boxed_slice(),
            asset_paths: asset_paths.into_boxed_slice(),
            asset_meta: asset_meta.into_boxed_slice(),
            reader: Mutex::new(None),
        }))
    }

    /// Closes the cached file-backed ZIP reader once startup pack building finishes.
    pub fn close_reader(&self) {
        *self.reader.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    #[must_use]
    pub const fn has_data(&self) -> bool {
        !self.data_paths.is_empty()
    }

    #[must_use]
    pub const fn has_assets(&self) -> bool {
        !self.asset_paths.is_empty()
    }

    #[must_use]
    pub fn has_entry(&self, rel: &str) -> bool {
        self.entry_meta(rel).is_some()
    }

    #[must_use]
    pub fn entry_meta(&self, rel: &str) -> Option<(usize, u64)> {
        let (paths, meta) = if rel.starts_with("assets/") {
            (&self.asset_paths, &self.asset_meta)
        } else {
            (&self.data_paths, &self.data_meta)
        };
        let pos = paths.binary_search_by(|p| p.as_ref().cmp(rel)).ok()?;
        let (index, size) = meta[pos];
        Some((index as usize, size))
    }

    #[must_use]
    pub fn data_paths(&self) -> &[Box<str>] {
        &self.data_paths
    }

    #[must_use]
    pub fn asset_paths(&self) -> &[Box<str>] {
        &self.asset_paths
    }

    /// Reads one entry by ZIP index, enforcing `max_bytes` against both declared and inflated size.
    #[must_use]
    pub fn read_index_capped(&self, index: usize, max_bytes: u64) -> Option<Vec<u8>> {
        let mut slot = self.reader.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.is_none() {
            let file = File::open(&self.path).ok()?;
            *slot = Some(ZipArchive::new(file).ok()?);
        }
        let zip = slot.as_mut()?;
        read_zip_index(zip, index, max_bytes)
    }

    /// Reads one entry by pack-relative `/` path, enforcing `max_bytes`.
    #[must_use]
    pub fn read_entry_capped(&self, rel: &str, max_bytes: u64) -> Option<Vec<u8>> {
        let (index, size) = self.entry_meta(rel)?;
        if size > max_bytes {
            return None;
        }
        self.read_index_capped(index, max_bytes)
    }

    /// Reads a batch of `(key, zip_index)` pairs in parallel from a transient ZIP buffer.
    #[must_use]
    pub fn read_batch_capped(
        &self,
        items: &[(String, usize)],
        max_bytes: u64,
    ) -> Vec<(String, Vec<u8>)> {
        if items.is_empty() {
            return Vec::new();
        }
        let Ok(bytes) = std::fs::read(&self.path) else {
            return Vec::new();
        };
        let bytes: Arc<[u8]> = bytes.into();
        let Ok(zip) = ZipArchive::new(Cursor::new(bytes)) else {
            return Vec::new();
        };
        items
            .par_iter()
            .map_init(
                || zip.clone(),
                |zip, (key, index)| {
                    read_zip_index(zip, *index, max_bytes).map(|data| (key.clone(), data))
                },
            )
            .flatten()
            .collect()
    }

    /// Bulk-reads the specified pack-relative paths in parallel from a transient ZIP buffer.
    pub fn read_paths_parallel<S: AsRef<str>>(
        &self,
        paths: &[S],
        _release_after: bool,
    ) -> Vec<(String, Vec<u8>)> {
        if paths.is_empty() {
            return Vec::new();
        }
        let Ok(bytes) = std::fs::read(&self.path) else {
            return Vec::new();
        };
        let bytes: Arc<[u8]> = bytes.into();
        let Ok(zip) = ZipArchive::new(Cursor::new(bytes)) else {
            return Vec::new();
        };
        let indexed: Vec<(&str, usize)> = paths
            .iter()
            .filter_map(|path| {
                let s = path.as_ref();
                self.entry_meta(s).map(|(idx, _)| (s, idx))
            })
            .collect();
        indexed
            .par_iter()
            .map_init(
                || zip.clone(),
                |zip, &(path, idx)| {
                    read_zip_index(zip, idx, u64::MAX).map(|data| (path.to_owned(), data))
                },
            )
            .flatten()
            .collect()
    }
}

impl DatapackArchive for MmcArchive {
    fn paths(&self) -> Vec<String> {
        self.data_paths.iter().map(ToString::to_string).collect()
    }

    fn read(&self, rel_path: &str) -> Option<Vec<u8>> {
        self.read_entry_capped(rel_path, u64::MAX)
    }

    fn read_all(&self) -> Vec<(String, Vec<u8>)> {
        self.read_paths_parallel(&self.data_paths, true)
    }
}

/// An in-memory filtered view over an [`MmcArchive`] produced by `pack_item_filter` without
/// copying thousands of loose files to disk.
pub struct FilteredMmcArchive {
    base: Arc<MmcArchive>,
    paths: Vec<String>,
    excluded: HashSet<String>,
    overrides: HashMap<String, Vec<u8>>,
}

impl FilteredMmcArchive {
    #[must_use]
    pub const fn new(
        base: Arc<MmcArchive>,
        paths: Vec<String>,
        excluded: HashSet<String>,
        overrides: HashMap<String, Vec<u8>>,
    ) -> Self {
        Self {
            base,
            paths,
            excluded,
            overrides,
        }
    }
}

impl DatapackArchive for FilteredMmcArchive {
    fn paths(&self) -> Vec<String> {
        self.paths.clone()
    }

    fn read(&self, rel_path: &str) -> Option<Vec<u8>> {
        if self.excluded.contains(rel_path) {
            return None;
        }
        if let Some(bytes) = self.overrides.get(rel_path) {
            return Some(bytes.clone());
        }
        self.base.read(rel_path)
    }

    fn read_all(&self) -> Vec<(String, Vec<u8>)> {
        let mut passthrough = Vec::with_capacity(self.paths.len());
        let mut out = Vec::with_capacity(self.paths.len());
        for path in &self.paths {
            if self.excluded.contains(path) {
                continue;
            }
            if let Some(bytes) = self.overrides.get(path) {
                out.push((path.clone(), bytes.clone()));
            } else {
                passthrough.push(path.clone());
            }
        }
        out.extend(self.base.read_paths_parallel(&passthrough, true));
        out.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        out
    }
}

fn normalize_relative(path: &Path) -> String {
    path.components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn read_zip_index<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    index: usize,
    max_bytes: u64,
) -> Option<Vec<u8>> {
    let entry = zip.by_index(index).ok()?;
    let declared = entry.size();
    if declared > max_bytes {
        return None;
    }
    let cap = usize::try_from(declared.min(16 * 1024 * 1024)).ok()?;
    let mut bytes = Vec::with_capacity(cap);
    if max_bytes == u64::MAX {
        let mut reader = entry;
        reader.read_to_end(&mut bytes).ok()?;
        return Some(bytes);
    }
    entry
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= max_bytes).then_some(bytes)
}

/// Writes a test `.mmc` ZIP archive for unit tests.
#[cfg(test)]
pub fn write_test_zip(path: &Path, entries: &[(&str, &[u8])]) -> std::io::Result<()> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let file = File::create(path)?;
    let mut writer = zip::ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, bytes) in entries {
        writer
            .start_file(*name, options)
            .map_err(std::io::Error::other)?;
        writer.write_all(bytes)?;
    }
    writer.finish().map_err(std::io::Error::other)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mmc_archive_reads_assets_and_datapack_without_extraction() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let mmc = dir.path().join("sample.mmc");
        write_test_zip(
            &mmc,
            &[
                ("mod.json", br#"{"id":"sample","abi":1}"#),
                (
                    "pack.mcmeta",
                    br#"{"pack":{"pack_format":61,"description":"s"}}"#,
                ),
                ("data/sample/recipe/bar.json", br#"{"type":"test"}"#),
                ("assets/sample/lang/en_us.json", br#"{"a":"b"}"#),
            ],
        )?;
        let raw = std::fs::read(&mmc)?;
        let archive = MmcArchive::from_bytes("sample-0123456789abcdef".into(), mmc, &raw)
            .map_err(std::io::Error::other)?;
        assert!(archive.has_data());
        assert!(archive.has_assets());
        assert_eq!(
            archive.asset_paths(),
            &[Box::<str>::from("assets/sample/lang/en_us.json")]
        );
        assert_eq!(
            archive.data_paths(),
            &[
                Box::<str>::from("data/sample/recipe/bar.json"),
                Box::<str>::from("pack.mcmeta")
            ]
        );
        assert_eq!(
            archive.read("data/sample/recipe/bar.json"),
            Some(br#"{"type":"test"}"#.to_vec())
        );
        let all = archive.read_all();
        assert_eq!(all.len(), 2);
        // Cached bytes were released after read_all; subsequent on-demand reads still work from disk.
        assert_eq!(
            archive.read("data/sample/recipe/bar.json"),
            Some(br#"{"type":"test"}"#.to_vec())
        );
        Ok(())
    }
}
