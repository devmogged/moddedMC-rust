//! Native package preparation, extraction and conversion cache.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
};

use moddedmc_api::abi::ABI_VERSION;
use rayon::prelude::*;
use sha2::{Digest, Sha256};

use super::{CachedPackageKey, EXT};

const PLATFORM: &str = if cfg!(windows) {
    "windows"
} else if cfg!(target_os = "macos") {
    "macos"
} else {
    "linux"
};
const ARCH: &str = std::env::consts::ARCH;

pub(super) fn jar_stems(files: &[PathBuf]) -> HashSet<String> {
    files
        .iter()
        .filter(|p| p.extension().is_some_and(|ext| ext == "jar"))
        .map(|p| stem(p))
        .collect()
}

/// Every package present now keeps its extraction, even one that fails to load this time.
pub(super) fn live_cache_names(
    prepared: &HashMap<
        PathBuf,
        Result<(PathBuf, Option<crate::mmc_archive::PackageResources>), String>,
    >,
) -> HashSet<std::ffi::OsString> {
    prepared
        .values()
        .flatten()
        .flat_map(|(lib, pack)| {
            let dir = match pack {
                Some(crate::mmc_archive::PackageResources::Dir(path)) => Some(path),
                _ => None,
            };
            [Some(lib), dir]
        })
        .flatten()
        .filter_map(|path| path.file_name().map(ToOwned::to_owned))
        .collect()
}

/// Removes extractions of package versions that are no longer in `mods/`, so updating or
/// removing mods doesn't grow `.cache` forever. Converted jars are kept by name: they are slow to
/// rebuild and a jar whose dependencies are missing was never converted this run.
pub(super) fn prune_cache(
    cache: &Path,
    live: &HashSet<std::ffi::OsString>,
    jar_stems: &HashSet<String>,
) {
    let Ok(entries) = fs::read_dir(cache) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if live.contains(&name) {
            continue;
        }
        let Some(name) = name.to_str() else {
            continue;
        };
        let key = name
            .strip_suffix(EXT)
            .and_then(|key| key.strip_suffix('.'))
            .unwrap_or(name);
        if let Some((base, _)) = key.rsplit_once("-filtered-v1-")
            && live.contains(std::ffi::OsStr::new(base))
        {
            continue;
        }
        let Some((stem, hash)) = key.rsplit_once('-') else {
            continue;
        };
        if hash.len() != 16
            || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            || jar_stems.contains(stem)
        {
            continue;
        }
        let path = entry.path();
        // A library still mapped by another server on the same folder can't be removed; skip it.
        let _ = if path.is_dir() {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
    }
}

fn hash(bytes: &[u8]) -> String {
    short_hex(&Sha256::digest(bytes))
}

fn short_hex(digest: &[u8]) -> String {
    use std::fmt::Write;
    digest.iter().take(8).fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .map_or_else(|| "mod".into(), |s| s.to_string_lossy().into_owned())
}

const PACKAGE_KEYS_FILE: &str = "package-keys.json";

fn file_stamp(path: &Path) -> Option<(u64, u64, u32)> {
    let meta = fs::metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    Some((meta.len(), modified.as_secs(), modified.subsec_nanos()))
}

pub(super) fn inspect_packages(
    files: Vec<PathBuf>,
    cached_keys: &HashMap<String, CachedPackageKey>,
) -> Vec<crate::load_order::Candidate> {
    let inspected: Vec<_> = files
        .into_par_iter()
        .map(|path| {
            let is_mmc = path.extension().is_some_and(|ext| ext == "mmc");
            if is_mmc {
                let file_name = path
                    .file_name()
                    .map_or_default(|n| n.to_string_lossy().into_owned());
                if let (Some((len, mtime_secs, mtime_nanos)), Some(entry)) =
                    (file_stamp(&path), cached_keys.get(&file_name))
                    && entry.len == len
                    && entry.mtime_secs == mtime_secs
                    && entry.mtime_nanos == mtime_nanos
                    && entry.id.is_some()
                {
                    return (
                        path.clone(),
                        Ok(crate::load_order::Candidate {
                            path,
                            id: entry.id.clone(),
                            dependencies: entry.dependencies.clone(),
                        }),
                    );
                }
            }
            let res = crate::load_order::inspect(path.clone());
            (path, res)
        })
        .collect();
    let mut pending = Vec::with_capacity(inspected.len());
    for (path, res) in inspected {
        match res {
            Ok(candidate) => pending.push(candidate),
            Err(error) => tracing::error!(
                target: super::PACKAGE_LOG_TARGET,
                "moddedmc: {}: {error}",
                path.display()
            ),
        }
    }
    pending
}

pub(super) fn load_package_keys(cache: &Path) -> HashMap<String, CachedPackageKey> {
    let Ok(bytes) = fs::read(cache.join(PACKAGE_KEYS_FILE)) else {
        return HashMap::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn save_package_keys(cache: &Path, keys: &HashMap<String, CachedPackageKey>) {
    let Ok(bytes) = serde_json::to_vec(keys) else {
        return;
    };
    let Ok(mut temp) = tempfile::Builder::new().make_in(cache, |path| {
        fs::File::options().write(true).create_new(true).open(path)
    }) else {
        return;
    };
    if std::io::Write::write_all(&mut temp, &bytes).is_ok() {
        let _ = temp.persist(cache.join(PACKAGE_KEYS_FILE));
    }
}

/// Hashes `.mmc` archives and extracts only their native libraries in parallel before
/// dependency-ordered loading. `assets/` and `data/` entries are indexed and served directly
/// from the `.mmc` ZIP archive without writing loose files to disk.
pub(super) fn prepare_packages(
    pending: &[crate::load_order::Candidate],
    cache: &Path,
    cached_keys: &HashMap<String, CachedPackageKey>,
) -> HashMap<PathBuf, Result<(PathBuf, Option<crate::mmc_archive::PackageResources>), String>> {
    if !pending
        .iter()
        .any(|c| c.path.extension().is_some_and(|ext| ext == "mmc"))
    {
        return HashMap::new();
    }
    let _ = fs::create_dir_all(cache);
    let results: Vec<_> = pending
        .par_iter()
        .filter(|candidate| candidate.path.extension().is_some_and(|ext| ext == "mmc"))
        .map(|candidate| {
            let path = &candidate.path;
            let file_name = path
                .file_name()
                .map_or_default(|n| n.to_string_lossy().into_owned());
            let stamp = file_stamp(path);
            if let (Some((len, mtime_secs, mtime_nanos)), Some(entry)) =
                (stamp, cached_keys.get(&file_name))
                && entry.len == len
                && entry.mtime_secs == mtime_secs
                && entry.mtime_nanos == mtime_nanos
            {
                let out = cache.join(format!("{}.{EXT}", entry.key));
                if out.exists()
                    && let Ok(archive) =
                        crate::mmc_archive::MmcArchive::from_file(entry.key.clone(), path.clone())
                {
                    let backfill = (entry.id != candidate.id
                        || entry.dependencies != candidate.dependencies)
                        .then(|| {
                            (
                                file_name.clone(),
                                CachedPackageKey {
                                    len,
                                    mtime_secs,
                                    mtime_nanos,
                                    key: entry.key.clone(),
                                    id: candidate.id.clone(),
                                    dependencies: candidate.dependencies.clone(),
                                },
                            )
                        });
                    return (
                        path.clone(),
                        Ok((
                            out,
                            Some(crate::mmc_archive::PackageResources::Archive(archive)),
                        )),
                        backfill,
                    );
                }
            }
            match extract_package_with_key(path, cache) {
                Ok((out, pack, key)) => {
                    let updated = stamp.map(|(len, mtime_secs, mtime_nanos)| {
                        (
                            file_name,
                            CachedPackageKey {
                                len,
                                mtime_secs,
                                mtime_nanos,
                                key,
                                id: candidate.id.clone(),
                                dependencies: candidate.dependencies.clone(),
                            },
                        )
                    });
                    (path.clone(), Ok((out, pack)), updated)
                }
                Err(error) => (path.clone(), Err(error), None),
            }
        })
        .collect();

    let mut out = HashMap::with_capacity(results.len());
    let mut updated_keys = None;
    for (path, res, updated) in results {
        out.insert(path, res);
        if let Some((name, entry)) = updated {
            updated_keys
                .get_or_insert_with(|| cached_keys.clone())
                .insert(name, entry);
        }
    }
    let current: HashSet<String> = pending
        .iter()
        .filter_map(|c| c.path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    let stale = cached_keys.keys().any(|name| !current.contains(name));
    if updated_keys.is_some() || stale {
        let mut keys = updated_keys.unwrap_or_else(|| cached_keys.clone());
        keys.retain(|name, _| current.contains(name));
        save_package_keys(cache, &keys);
    }
    out
}

fn stream_sha256(path: &Path) -> Result<[u8; 32], String> {
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().into())
}

fn extract_package_with_key(
    path: &Path,
    cache: &Path,
) -> Result<
    (
        PathBuf,
        Option<crate::mmc_archive::PackageResources>,
        String,
    ),
    String,
> {
    let digest = stream_sha256(path)?;
    let key = package_key(path, &digest);
    let out = cache.join(format!("{key}.{EXT}"));
    if out.exists() {
        let archive = crate::mmc_archive::MmcArchive::from_file(key.clone(), path.to_path_buf())?;
        return Ok((
            out,
            Some(crate::mmc_archive::PackageResources::Archive(archive)),
            key,
        ));
    }
    extract_file(path, &key, cache)
}

fn package_key(path: &Path, digest: &[u8]) -> String {
    format!("{}-{}", stem(path), short_hex(digest))
}

fn extract_file(
    path: &Path,
    key: &str,
    cache: &Path,
) -> Result<
    (
        PathBuf,
        Option<crate::mmc_archive::PackageResources>,
        String,
    ),
    String,
> {
    let out = cache.join(format!("{key}.{EXT}"));
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let mut manifest = String::new();
    zip.by_name("mod.json")
        .map_err(|_| "not a mod package: no mod.json".to_owned())?
        .read_to_string(&mut manifest)
        .map_err(|e| e.to_string())?;
    let manifest: serde_json::Value =
        serde_json::from_str(&manifest).map_err(|e| format!("mod.json: {e}"))?;
    if manifest["abi"].as_u64() != Some(u64::from(ABI_VERSION)) {
        return Err(format!(
            "built for mod ABI {}, this server has {ABI_VERSION}",
            manifest["abi"]
        ));
    }
    let name = format!("{PLATFORM}-{ARCH}.{EXT}");
    fs::create_dir_all(cache).map_err(|e| e.to_string())?;
    let (lib_res, arc_res) = rayon::join(
        || -> Result<(), String> {
            let mut library = zip
                .by_name(&name)
                .map_err(|_| format!("has no build for this platform ({name})"))?;
            let mut temp = tempfile::Builder::new()
                .make_in(cache, |path| {
                    fs::File::options().write(true).create_new(true).open(path)
                })
                .map_err(|e| e.to_string())?;
            std::io::copy(&mut library, &mut temp).map_err(|e| e.to_string())?;
            temp.persist(&out).map_err(|e| e.to_string())?;
            Ok(())
        },
        || crate::mmc_archive::MmcArchive::from_file(key.to_owned(), path.to_path_buf()),
    );
    lib_res?;
    let archive = arc_res?;
    Ok((
        out,
        Some(crate::mmc_archive::PackageResources::Archive(archive)),
        key.to_owned(),
    ))
}

/// Converts a Fabric `.jar` into a native mod, once per jar content.
pub(super) fn convert(path: &Path, cache: &Path) -> Result<PathBuf, String> {
    let mut bytes = fs::read(path).map_err(|e| e.to_string())?;
    let name = stem(path);
    let Some(script) = converter() else {
        // Without the converter, a conversion made earlier is the only way to load this jar.
        return newest_conversion(cache, &name).ok_or_else(|| {
            "Fabric mods need the converter: set MODDEDMC_CONVERTER to recompiler/build-mod.ps1"
                .to_owned()
        });
    };
    // A changed converter, shim or fabric-host makes a new library, so they are in the key.
    converter_stamp(&script, &mut bytes);
    let out = cache.join(format!("{name}-{}.{EXT}", hash(&bytes)));
    if out.exists() {
        remove_other_conversions(cache, &name, &out);
        return Ok(out);
    }
    tracing::info!(
        target: super::PACKAGE_LOG_TARGET,
        "moddedmc: converting {} to native code (first start with this jar only)",
        path.display()
    );
    // shortcut: the converter is a PowerShell script from the repo checkout; ship a converter bundle for servers without one.
    let status = Command::new(if cfg!(windows) { "powershell" } else { "pwsh" })
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .arg("-Jar")
        .arg(path)
        .arg("-OutFile")
        .arg(&out)
        .status()
        .map_err(|e| format!("cannot run {}: {e}", script.display()))?;
    if status.success() && out.exists() {
        remove_other_conversions(cache, &name, &out);
        Ok(out)
    } else {
        Err(format!("conversion failed ({status})"))
    }
}

/// Earlier conversions of the jar named `stem`: `<stem>-<16 hex>.<EXT>` in `cache`.
fn conversions(cache: &Path, stem: &str) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(cache) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().and_then(|e| e.to_str()) == Some(EXT)
                && path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(|s| s.strip_prefix(stem)?.strip_prefix('-'))
                    .is_some_and(|hash| {
                        hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit())
                    })
        })
        .collect()
}

fn newest_conversion(cache: &Path, stem: &str) -> Option<PathBuf> {
    conversions(cache, stem)
        .into_iter()
        .max_by_key(|path| fs::metadata(path).and_then(|m| m.modified()).ok())
}

/// Each jar keeps only its current conversion, so updating a jar doesn't grow `.cache`.
fn remove_other_conversions(cache: &Path, stem: &str, current: &Path) {
    for old in conversions(cache, stem) {
        if old != current {
            // A library another server on this folder still maps can't be removed; skip it.
            let _ = fs::remove_file(old);
        }
    }
}

/// Adds the converter script and the newest change time of the shim and fabric-host sources.
fn converter_stamp(script: &Path, bytes: &mut Vec<u8>) {
    bytes.extend_from_slice(&fs::read(script).unwrap_or_default());
    let recompiler = script.parent().unwrap_or(Path::new("."));
    let mut newest = std::time::UNIX_EPOCH;
    let mut stack = vec![
        recompiler.join("fabric-shim"),
        recompiler.join("fabric-host"),
    ];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = entry.file_name();
            if name == "build" || name == "target" || name == ".gradle" {
                continue;
            }
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => stack.push(path),
                Ok(_) => {
                    if let Ok(at) = entry.metadata().and_then(|m| m.modified()) {
                        newest = newest.max(at);
                    }
                }
                Err(_) => {}
            }
        }
    }
    let nanos = newest
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    bytes.extend_from_slice(&nanos.to_le_bytes());
}

/// `MODDEDMC_CONVERTER`, else `recompiler/build-mod.ps1` in a checkout above the server binary.
fn converter() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("MODDEDMC_CONVERTER") {
        return Some(path.into());
    }
    let exe = std::env::current_exe().ok()?;
    exe.ancestors()
        .map(|dir| dir.join("recompiler").join("build-mod.ps1"))
        .find(|p| p.exists())
}

#[cfg(test)]
#[test]
fn prune_cache_keeps_live_jars_and_other_files() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let cache = dir.path();
    let old = "create-ed4f1a1ddaf394ef";
    let new = "create-1fc389f8b14246fa";
    let removed = "farmersdelight-42ee861ea8945fea";
    let jar = "fabricmod-0123456789abcdef";
    for name in [old, new, removed] {
        fs::create_dir(cache.join(name))?;
        fs::write(cache.join(format!("{name}.{EXT}")), b"lib")?;
    }
    let old_filtered = format!("{old}-filtered-v1-0123456789abcdef");
    let new_filtered = format!("{new}-filtered-v1-fedcba9876543210");
    fs::create_dir(cache.join(&old_filtered))?;
    fs::create_dir(cache.join(&new_filtered))?;
    fs::write(cache.join(format!("{jar}.{EXT}")), b"lib")?;
    fs::write(cache.join(PACKAGE_KEYS_FILE), b"{}")?;
    fs::write(cache.join("notes-0123"), b"x")?;

    let live = [new.to_owned(), format!("{new}.{EXT}")]
        .into_iter()
        .map(std::ffi::OsString::from)
        .collect();
    prune_cache(cache, &live, &HashSet::from(["fabricmod".to_owned()]));

    let mut left = fs::read_dir(cache)?
        .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect::<std::io::Result<Vec<_>>>()?;
    left.sort();
    let mut want = vec![
        new.to_owned(),
        new_filtered,
        format!("{new}.{EXT}"),
        format!("{jar}.{EXT}"),
        PACKAGE_KEYS_FILE.to_owned(),
        "notes-0123".to_owned(),
    ];
    want.sort();
    assert_eq!(left, want);
    Ok(())
}

#[cfg(test)]
#[test]
fn a_jar_keeps_only_its_current_conversion() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let cache = dir.path();
    let old = cache.join(format!("sethome-0123456789abcdef.{EXT}"));
    let current = cache.join(format!("sethome-fedcba9876543210.{EXT}"));
    let other = cache.join(format!("sethome-extra-0123456789abcdef.{EXT}"));
    for path in [&old, &current, &other] {
        fs::write(path, b"")?;
    }
    assert_eq!(conversions(cache, "sethome").len(), 2);
    remove_other_conversions(cache, "sethome", &current);
    assert!(!old.exists());
    assert!(current.exists());
    assert!(other.exists(), "another jar's conversion stays");
    Ok(())
}
