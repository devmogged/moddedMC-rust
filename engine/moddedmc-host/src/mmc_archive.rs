//! Zero-extraction access to `.mmc` package `assets/`, `data/`, and `pack.mcmeta` entries.
//!
//! Instead of extracting tens of thousands of small resource files onto disk (which dominates
//! fresh-boot latency on Windows NTFS), the host extracts only the native library and serves
//! `assets/` and `data/` directly from the `.mmc` ZIP archive.

use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

#[cfg(unix)]
use std::os::unix::fs::FileExt as _;
#[cfg(windows)]
use std::os::windows::fs::FileExt as _;

use pumpkin_core::data::datapack::DatapackArchive;
use rayon::prelude::*;
use zip::ZipArchive;

const POSITIONAL_BUF_SIZE: usize = 8192;

/// Lock-free positional reader over a shared `File` handle with a small per-clone read buffer.
/// Lets parallel Rayon workers clone a `ZipArchive` and read only requested entries from the OS
/// page cache without loading the entire `.mmc` archive (including the native binary) into RAM.
struct PositionalFile {
    file: Arc<File>,
    len: u64,
    pos: u64,
    buf: Vec<u8>,
    buf_start: u64,
    buf_len: usize,
}

impl PositionalFile {
    fn open(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        Ok(Self {
            file: Arc::new(file),
            len,
            pos: 0,
            buf: Vec::new(),
            buf_start: 0,
            buf_len: 0,
        })
    }

    fn read_at_exact_pos(file: &File, offset: u64, dst: &mut [u8]) -> io::Result<usize> {
        #[cfg(unix)]
        {
            file.read_at(dst, offset)
        }
        #[cfg(windows)]
        {
            file.seek_read(dst, offset)
        }
    }
}

impl Clone for PositionalFile {
    fn clone(&self) -> Self {
        Self {
            file: Arc::clone(&self.file),
            len: self.len,
            pos: self.pos,
            buf: Vec::new(),
            buf_start: 0,
            buf_len: 0,
        }
    }
}

impl Read for PositionalFile {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() || self.pos >= self.len {
            return Ok(0);
        }
        let buf_end = self.buf_start.saturating_add(self.buf_len as u64);
        if self.pos >= self.buf_start && self.pos < buf_end {
            let start = (self.pos - self.buf_start) as usize;
            let avail = self.buf_len - start;
            let n = avail.min(out.len());
            out[..n].copy_from_slice(&self.buf[start..start + n]);
            self.pos += n as u64;
            return Ok(n);
        }
        if out.len() >= POSITIONAL_BUF_SIZE {
            let n = Self::read_at_exact_pos(&self.file, self.pos, out)?;
            self.pos += n as u64;
            return Ok(n);
        }
        if self.buf.len() < POSITIONAL_BUF_SIZE {
            self.buf.resize(POSITIONAL_BUF_SIZE, 0);
        }
        let n = Self::read_at_exact_pos(&self.file, self.pos, &mut self.buf)?;
        self.buf_start = self.pos;
        self.buf_len = n;
        let copy = n.min(out.len());
        out[..copy].copy_from_slice(&self.buf[..copy]);
        self.pos += copy as u64;
        Ok(copy)
    }
}

impl Seek for PositionalFile {
    fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
        let next = match style {
            SeekFrom::Start(offset) => offset,
            SeekFrom::End(delta) => self
                .len
                .checked_add_signed(delta)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek before start"))?,
            SeekFrom::Current(delta) => self
                .pos
                .checked_add_signed(delta)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek before start"))?,
        };
        self.pos = next;
        Ok(next)
    }
}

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
    /// Lazily opened buffered file-backed ZIP reader reused across single-entry asset reads during
    /// `content_pack` build without holding the entire `.mmc` (including the native library) in RAM.
    reader: Mutex<Option<ZipArchive<BufReader<File>>>>,
}

impl MmcArchive {
    /// Indexes a `.mmc` archive already loaded into memory without retaining the raw `.mmc` bytes
    /// (which also include the large native library). Subsequent bulk reads hit the OS page cache.
    #[cfg(test)]
    pub fn from_bytes(key: String, path: PathBuf, bytes: &[u8]) -> Result<Arc<Self>, String> {
        let mut zip = ZipArchive::new(io::Cursor::new(bytes)).map_err(|error| error.to_string())?;
        Self::index_zip(key, path, &mut zip)
    }

    /// Indexes a `.mmc` archive by reading only its ZIP central directory from disk.
    pub fn from_file(key: String, path: PathBuf) -> Result<Arc<Self>, String> {
        let file = File::open(&path).map_err(|error| error.to_string())?;
        let mut zip = ZipArchive::new(BufReader::with_capacity(16 * 1024, file))
            .map_err(|error| error.to_string())?;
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
            *slot = Some(ZipArchive::new(BufReader::with_capacity(16 * 1024, file)).ok()?);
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

    /// Reads a batch of `(key, zip_index)` pairs in parallel using positional I/O so the native
    /// library embedded in the `.mmc` archive is never copied into heap memory.
    #[must_use]
    pub fn read_batch_capped(
        &self,
        items: &[(String, usize)],
        max_bytes: u64,
    ) -> Vec<(String, Vec<u8>)> {
        if items.is_empty() {
            return Vec::new();
        }
        let Ok(file) = PositionalFile::open(&self.path) else {
            return Vec::new();
        };
        let Ok(zip) = ZipArchive::new(file) else {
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

    /// Bulk-reads the specified pack-relative paths in parallel using positional I/O.
    pub fn read_paths_parallel<S: AsRef<str>>(
        &self,
        paths: &[S],
        _release_after: bool,
    ) -> Vec<(String, Vec<u8>)> {
        self.map_paths_parallel(paths, |path, data| (path.to_owned(), data))
    }

    /// Visits the specified pack-relative paths in parallel using positional I/O, passing each
    /// entry's inflated bytes to `visit` so callers can scan without retaining all bytes in RAM.
    pub fn map_paths_parallel<S, T, F>(&self, paths: &[S], visit: F) -> Vec<T>
    where
        S: AsRef<str>,
        T: Send,
        F: Fn(&str, Vec<u8>) -> T + Sync,
    {
        if paths.is_empty() {
            return Vec::new();
        }
        let Ok(file) = PositionalFile::open(&self.path) else {
            return Vec::new();
        };
        let Ok(zip) = ZipArchive::new(file) else {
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
                    read_zip_index(zip, idx, u64::MAX).map(|data| visit(path, data))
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

    #[test]
    fn positional_file_reads_small_and_large_entries_in_parallel() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let mmc = dir.path().join("bulk.mmc");
        let small = br#"{"small":true}"#.to_vec();
        // Exceeds POSITIONAL_BUF_SIZE (8192 bytes) to exercise both buffered and direct positional reads.
        let large: Vec<u8> = (0..32_768usize)
            .map(|i| (i.wrapping_mul(31) & 0xff) as u8)
            .collect();
        let native_blob = vec![0x7fu8; 64 * 1024];
        write_test_zip(
            &mmc,
            &[
                ("native/linux-x86_64/libbulk.so", &native_blob),
                ("data/bulk/recipe/small.json", &small),
                ("data/bulk/loot_table/large.bin", &large),
                ("assets/bulk/models/small.json", &small),
                ("assets/bulk/textures/large.png", &large),
            ],
        )?;
        let archive = MmcArchive::from_file("bulk-0123456789abcdef".into(), mmc)
            .map_err(std::io::Error::other)?;
        let (small_idx, _) = archive
            .entry_meta("assets/bulk/models/small.json")
            .ok_or_else(|| std::io::Error::other("missing small entry"))?;
        let (large_idx, _) = archive
            .entry_meta("assets/bulk/textures/large.png")
            .ok_or_else(|| std::io::Error::other("missing large entry"))?;

        let mut batch = archive.read_batch_capped(
            &[("small".into(), small_idx), ("large".into(), large_idx)],
            64 * 1024,
        );
        batch.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(batch.len(), 2);
        assert_eq!(batch[0], ("large".into(), large.clone()));
        assert_eq!(batch[1], ("small".into(), small.clone()));

        // Capped batch drops entries exceeding max_bytes.
        let capped = archive.read_batch_capped(
            &[("small".into(), small_idx), ("large".into(), large_idx)],
            1024,
        );
        assert_eq!(capped, vec![("small".into(), small.clone())]);

        let mut data = archive.read_all();
        data.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            data,
            vec![
                ("data/bulk/loot_table/large.bin".into(), large),
                ("data/bulk/recipe/small.json".into(), small),
            ]
        );
        Ok(())
    }
}
