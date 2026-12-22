//! Explicit public-catalog input for pack builds. No network or extraction.

use std::{
    collections::BTreeSet,
    io::{Cursor, Read},
    path::Path,
};

#[cfg(target_os = "linux")]
use std::{
    fs::OpenOptions,
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::manifest::{hex, safe_output_key};

const MAX_INDEX: u64 = 4 << 20;
const MAX_PACKAGE: u64 = 64 << 20;
const MAX_MANIFEST: u64 = 64 << 10;
const MAX_ENTRIES: usize = 16_384;
pub const MAX_HELD_BYTES: u64 = 256 << 20;
const RELEASE_ROOT: &str = "https://github.com/devmogged/mods/releases/download";

#[derive(Debug, Eq, PartialEq)]
pub enum Problem {
    #[cfg(target_os = "linux")]
    Input,
    UnsupportedHost,
    Pin,
    Catalog,
    Source,
    NotListed,
    Duplicate,
    Origin,
    Size,
    Digest,
    Archive,
    Identity,
    Abi,
    Dependencies,
    Platform,
    Budget,
}

impl Problem {
    pub fn message(&self) -> &'static str {
        match self {
            #[cfg(target_os = "linux")]
            Self::Input => "input must be an accessible bounded regular file",
            Self::UnsupportedHost => "verified staged public-index builds require a Linux host",
            Self::Pin => "public index does not match the caller-held SHA-256",
            Self::Catalog => "public index is not a valid catalog",
            Self::Source => "only the public mods source is supported",
            Self::NotListed => "exact mod and version not listed in the public index",
            Self::Duplicate => "ambiguous public index release",
            Self::Origin => "not a canonical devmogged/mods drop-in release",
            Self::Size => "package size does not match the bounded catalog size",
            Self::Digest => "package SHA-256 does not match the catalog",
            Self::Archive => "invalid or unsupported package archive",
            Self::Identity => "mod.json does not match the selected mod and version",
            Self::Abi => "package manifest does not match the server ABI",
            Self::Dependencies => "catalog and package dependencies must match and be selected",
            Self::Platform => "package lacks a requested platform library",
            Self::Budget => "staged public packages exceed the aggregate byte budget",
        }
    }
}

#[derive(Deserialize)]
pub struct Catalog {
    #[serde(default)]
    mods: Vec<Release>,
}

#[derive(Deserialize)]
pub struct Release {
    id: String,
    version: String,
    kind: String,
    download: Option<String>,
    sha256: Option<String>,
    size: Option<u64>,
    #[serde(default)]
    dependencies: Vec<String>,
}

#[derive(Deserialize)]
struct PackageManifest {
    id: String,
    version: String,
    abi: u32,
    #[serde(default)]
    dependencies: Vec<String>,
}

// Match the host's native registration ID, not just a portable filename.
pub(crate) fn native_id(id: &str) -> bool {
    let stem = id.split('.').next().unwrap_or_default();
    id.len() <= 64
        && id != "minecraft"
        && safe_output_key(id)
        && id.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && !id.bytes().any(|b| b.is_ascii_uppercase())
        && !matches!(stem, "com0" | "lpt0")
}

fn digest_format(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn digest_matches(bytes: &[u8], expected: &str) -> bool {
    digest_format(expected) && hex(&Sha256::digest(bytes)).eq_ignore_ascii_case(expected)
}

#[cfg(target_os = "linux")]
fn checked_file(path: &Path, max: u64) -> Result<Vec<u8>, Problem> {
    // O_PATH obtains a reference without opening the underlying inode for I/O.
    // In particular, a FIFO/device is never opened as data before fstat.
    let probe = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(path)
        .map_err(|_| Problem::Input)?;
    let before = probe.metadata().map_err(|_| Problem::Input)?;
    if !before.is_file() || before.len() > max {
        return Err(Problem::Input);
    }

    // Reopen the held descriptor, not the caller's pathname. Fail closed if a
    // procfs descriptor link is unavailable.
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(format!("/proc/self/fd/{}", probe.as_raw_fd()))
        .map_err(|_| Problem::Input)?;
    let opened = file.metadata().map_err(|_| Problem::Input)?;
    if !opened.is_file()
        || opened.len() > max
        || opened.dev() != before.dev()
        || opened.ino() != before.ino()
    {
        return Err(Problem::Input);
    }
    drop(probe);

    let mut bytes = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Problem::Input)?;
    if bytes.len() as u64 > max {
        return Err(Problem::Input);
    }
    Ok(bytes)
}

#[cfg(not(target_os = "linux"))]
fn checked_file(_path: &Path, _max: u64) -> Result<Vec<u8>, Problem> {
    Err(Problem::UnsupportedHost)
}

impl Catalog {
    pub fn from_directory(dir: &Path, trusted_sha256: &str) -> Result<Self, Problem> {
        if !cfg!(target_os = "linux") {
            return Err(Problem::UnsupportedHost);
        }
        let bytes = checked_file(&dir.join("index.toml"), MAX_INDEX)?;
        Self::pinned(&bytes, trusted_sha256)
    }

    pub fn pinned(bytes: &[u8], trusted_sha256: &str) -> Result<Self, Problem> {
        if bytes.len() as u64 > MAX_INDEX || !digest_matches(bytes, trusted_sha256) {
            return Err(Problem::Pin);
        }
        let text = std::str::from_utf8(bytes).map_err(|_| Problem::Catalog)?;
        toml::from_str(text).map_err(|_| Problem::Catalog)
    }

    pub fn select(&self, source: &str, id: &str, version: &str) -> Result<&Release, Problem> {
        if source != "mods" {
            return Err(Problem::Source);
        }
        let mut choices = self
            .mods
            .iter()
            .filter(|row| row.id == id && row.version == version);
        let row = choices.next().ok_or(Problem::NotListed)?;
        if choices.next().is_some() {
            return Err(Problem::Duplicate);
        }
        if !native_id(id)
            || version.is_empty()
            || !version.as_bytes()[0].is_ascii_digit()
            || !version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b))
            || row.kind != "drop-in"
            || row.download.as_deref()
                != Some(format!("{RELEASE_ROOT}/{id}-v{version}/{id}-{version}.mmc").as_str())
        {
            return Err(Problem::Origin);
        }
        if !row.sha256.as_deref().is_some_and(digest_format) {
            return Err(Problem::Digest);
        }
        row.size
            .filter(|size| (1..=MAX_PACKAGE).contains(size))
            .ok_or(Problem::Size)?;
        Ok(row)
    }
}

impl Release {
    pub fn file_name(&self) -> String {
        format!("{}-{}.mmc", self.id, self.version)
    }

    pub fn dependencies(&self) -> &[String] {
        &self.dependencies
    }

    /// Hold the exact verified bytes through the build; do not reopen the input.
    pub fn capture(
        &self,
        directory: &Path,
        platforms: &[&str],
        selected_mods: &BTreeSet<&str>,
        host_abi: u32,
        remaining_budget: &mut u64,
    ) -> Result<(Vec<u8>, String), Problem> {
        let size = self.size.ok_or(Problem::Size)?;
        if size > *remaining_budget {
            return Err(Problem::Budget);
        }
        let bytes = checked_file(&directory.join(self.file_name()), size)?;
        let digest = self.verify(&bytes, platforms, selected_mods, host_abi)?;
        *remaining_budget -= size;
        Ok((bytes, digest))
    }

    pub fn verify(
        &self,
        bytes: &[u8],
        platforms: &[&str],
        selected_mods: &BTreeSet<&str>,
        host_abi: u32,
    ) -> Result<String, Problem> {
        let length = bytes.len() as u64;
        if length == 0 || length > MAX_PACKAGE || self.size != Some(length) {
            return Err(Problem::Size);
        }
        let digest = hex(&Sha256::digest(bytes));
        if !self
            .sha256
            .as_deref()
            .is_some_and(|expected| digest.eq_ignore_ascii_case(expected))
        {
            return Err(Problem::Digest);
        }
        let dependencies = inspect(
            bytes,
            &self.id,
            &self.version,
            platforms,
            selected_mods,
            host_abi,
        )?;
        let same = self.dependencies.len() == dependencies.len()
            && self.dependencies.iter().collect::<BTreeSet<_>>() == dependencies.iter().collect();
        if !same {
            return Err(Problem::Dependencies);
        }
        Ok(digest)
    }
}

/// Verify the archive metadata that the native loader will consume.
fn inspect(
    bytes: &[u8],
    id: &str,
    version: &str,
    platforms: &[&str],
    selected_mods: &BTreeSet<&str>,
    host_abi: u32,
) -> Result<Vec<String>, Problem> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| Problem::Archive)?;
    if zip.len() > MAX_ENTRIES {
        return Err(Problem::Archive);
    }
    let mut names = BTreeSet::new();
    for index in 0..zip.len() {
        let entry = zip.by_index_raw(index).map_err(|_| Problem::Archive)?;
        let name = entry.name().map_err(|_| Problem::Archive)?;
        let path = name.trim_end_matches('/');
        if entry.is_symlink()
            || entry.enclosed_name().is_none()
            || name.ends_with("//")
            || name.contains(['\\', ':', '\0'])
            || path.split('/').any(|part| matches!(part, "" | "." | ".."))
            || !names.insert(path.to_owned())
        {
            return Err(Problem::Archive);
        }
    }
    let mut manifest = Vec::new();
    {
        let entry = zip.by_name("mod.json").map_err(|_| Problem::Archive)?;
        if !entry.is_file() || entry.size() > MAX_MANIFEST {
            return Err(Problem::Archive);
        }
        entry
            .take(MAX_MANIFEST + 1)
            .read_to_end(&mut manifest)
            .map_err(|_| Problem::Archive)?;
    }
    if manifest.len() as u64 > MAX_MANIFEST {
        return Err(Problem::Archive);
    }
    let parsed: PackageManifest =
        serde_json::from_slice(&manifest).map_err(|_| Problem::Archive)?;
    if parsed.id != id || parsed.version != version || !native_id(id) {
        return Err(Problem::Identity);
    }
    if parsed.abi != host_abi {
        return Err(Problem::Abi);
    }
    let actual: BTreeSet<_> = parsed.dependencies.iter().map(String::as_str).collect();
    if parsed.dependencies.len() > 32
        || actual.len() != parsed.dependencies.len()
        || actual
            .iter()
            .any(|dep| !native_id(dep) || *dep == id || !selected_mods.contains(dep))
    {
        return Err(Problem::Dependencies);
    }
    if platforms.is_empty()
        || platforms.iter().any(|name| {
            !zip.by_name(name)
                .is_ok_and(|entry| entry.is_file() && entry.size() > 0)
        })
    {
        return Err(Problem::Platform);
    }

    Ok(parsed.dependencies)
}

/// Snapshot an already-selected local provider before any outputs are modified.
/// The local file is not in the public index: its receipt is its resolved digest.
pub fn hold_local_provider(
    m: &crate::manifest::Resolved,
    platforms: &[&str],
    selected_mods: &BTreeSet<&str>,
    host_abi: u32,
    remaining: &mut u64,
) -> Result<(Vec<u8>, Vec<String>), Problem> {
    let bytes = checked_file(&m.path, MAX_PACKAGE.min(*remaining))?;
    if !digest_matches(&bytes, &m.hash) {
        return Err(Problem::Digest);
    }
    let deps = inspect(
        &bytes,
        &m.id,
        &m.version,
        platforms,
        selected_mods,
        host_abi,
    )?;
    *remaining -= bytes.len() as u64;
    Ok((bytes, deps))
}

/// A reused output must still equal the exact held package, not just exist.
pub fn cache_matches(path: &Path, held: &[u8]) -> bool {
    checked_file(path, held.len() as u64).is_ok_and(|bytes| bytes.as_slice() == held)
}

#[cfg(all(test, target_os = "linux"))]
mod file_tests {
    use super::*;

    #[test]
    fn a_staged_regular_input_is_captured_with_its_exact_bytes_and_cap() {
        use std::{
            fs,
            os::unix::fs::symlink,
            time::{SystemTime, UNIX_EPOCH},
        };

        let serial = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "moddedmc-catalog-file-{}-{serial}",
            std::process::id()
        ));
        fs::create_dir(&dir).unwrap();
        struct Remove(std::path::PathBuf);
        impl Drop for Remove {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _remove = Remove(dir.clone());
        let file = dir.join("staged.toml");
        let link = dir.join("redirect.toml");
        fs::write(&file, b"held").unwrap();
        symlink(&file, &link).unwrap();
        assert_eq!(checked_file(&file, 4), Ok(b"held".to_vec()));
        assert_eq!(checked_file(&file, 3), Err(Problem::Input));
        assert_eq!(checked_file(&link, 4), Err(Problem::Input));
        assert_eq!(checked_file(&dir, 4), Err(Problem::Input));
    }

    #[test]
    fn a_special_file_is_rejected_before_reading_or_size_checks() {
        assert_eq!(checked_file(Path::new("/dev/null"), 1), Err(Problem::Input));
    }
}
