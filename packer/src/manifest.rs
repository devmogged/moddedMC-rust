//! `pack.toml` and the mods it names, resolved to something buildable. See docs/PACKS.md.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use serde::Deserialize;
use sha2::{Digest, Sha256};
use toml::{Table, Value};

/// Unknown tables such as `[server]` are rejected rather than silently ignored.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pack {
    pub pack: Meta,
    #[serde(default)]
    pub mods: BTreeMap<String, ModSpec>,
    #[serde(default)]
    pub targets: BTreeMap<String, String>,
}

#[derive(Deserialize)]
pub struct Meta {
    pub id: String,
    pub name: String,
    pub version: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum ModSpec {
    /// A crate on disk: a drop-in mod (cdylib).
    Path { path: PathBuf },
    /// A built `.mmc` file.
    File { mmc: PathBuf },
    /// A crate at a git revision.
    Git { git: String, rev: String },
    /// A mod from the devmogged mod index.
    Published { version: String, source: String },
}

pub enum Kind {
    /// Built as a library and shipped as `<id>.mmc` in the server's `mods/`.
    DropIn {
        package: String,
        lib: String,
        dependencies: Vec<String>,
    },
    /// A `.mmc` someone else built.
    Prebuilt,
    /// Caller-pinned public catalog input. Bytes were held and verified before the build.
    VerifiedPublished {
        bytes: Vec<u8>,
        dependencies: Vec<String>,
    },
}

pub struct Resolved {
    pub id: String,
    pub version: String,
    pub kind: Kind,
    /// The crate directory or the `.mmc` file.
    pub path: PathBuf,
    /// SHA-256 of the sources (or the file), so the lock changes when the mod does.
    pub hash: String,
}

pub fn load(path: &Path) -> Result<Pack, String> {
    let text =
        fs::read_to_string(path).map_err(|e| format!("can't read {}: {e}", path.display()))?;
    let pack: Pack = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    if pack.pack.id.is_empty()
        || !pack
            .pack
            .id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err(format!(
            "pack id {:?} must be letters, digits and dashes",
            pack.pack.id
        ));
    }
    if pack.targets.is_empty() {
        return Err("the pack has no [targets]".into());
    }
    for (kind, key) in pack
        .targets
        .keys()
        .map(|key| ("target", key))
        .chain(pack.mods.keys().map(|key| ("mod", key)))
    {
        if !safe_output_key(key) {
            return Err(format!(
                "{kind} id {key:?} must be a safe filename component"
            ));
        }
    }
    Ok(pack)
}

// Use a portable subset of filename characters and reject Windows device names,
// which remain reserved even when an extension is appended.
pub(crate) fn safe_output_key(key: &str) -> bool {
    if key.is_empty()
        || key.starts_with('.')
        || key.ends_with('.')
        || !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return false;
    }
    let stem = key
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !["COM", "LPT"].iter().any(|&prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|n| n.len() == 1 && matches!(n.as_bytes()[0], b'1'..=b'9'))
        })
}

pub type ModDependencies = BTreeMap<String, Vec<String>>;

pub fn load_dependencies(repo: &Path) -> Result<ModDependencies, String> {
    let path = repo.join("scripts/mod-dependencies.json");
    let bytes = fs::read(&path).map_err(|e| format!("can't read {}: {e}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn resolve(
    base: &Path,
    id: &str,
    spec: &ModSpec,
    declarations: &ModDependencies,
) -> Result<Resolved, String> {
    match spec {
        ModSpec::Path { path } => resolve_crate(id, &base.join(path), declarations),
        ModSpec::File { mmc } => {
            let path = base.join(mmc);
            let bytes =
                fs::read(&path).map_err(|e| format!("{id}: can't read {}: {e}", path.display()))?;
            let version =
                mmc_version(&bytes).map_err(|e| format!("{id}: {}: {e}", path.display()))?;
            Ok(Resolved {
                id: id.to_string(),
                version,
                kind: Kind::Prebuilt,
                hash: hex(&Sha256::digest(&bytes)),
                path,
            })
        }
        ModSpec::Git { git, rev } => Err(format!(
            "{id}: git sources ({git} at {rev}) aren't supported yet; check it out and use {{ path = \"...\" }}"
        )),
        ModSpec::Published { version, source } => Err(format!(
            "{id} {version}: nothing is published in the {source:?} index yet; use {{ path = \"...\" }}"
        )),
    }
}

fn resolve_crate(id: &str, dir: &Path, declarations: &ModDependencies) -> Result<Resolved, String> {
    let manifest = dir.join("Cargo.toml");
    let text = fs::read_to_string(&manifest)
        .map_err(|e| format!("{id}: can't read {}: {e}", manifest.display()))?;
    let table: Table = text
        .parse()
        .map_err(|e| format!("{}: {e}", manifest.display()))?;
    let package = table
        .get("package")
        .and_then(Value::as_table)
        .ok_or_else(|| format!("{}: no [package]", manifest.display()))?;
    let name = package
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{}: no package name", manifest.display()))?;
    let version = package
        .get("version")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            format!(
                "{}: give the package an explicit version, packs lock it",
                manifest.display()
            )
        })?;
    let lib_table = table.get("lib").and_then(Value::as_table);
    let lib = lib_table
        .and_then(|t| t.get("name"))
        .and_then(Value::as_str)
        .map_or_else(|| name.replace('-', "_"), str::to_owned);
    let is_cdylib = lib_table
        .and_then(|t| t.get("crate-type"))
        .and_then(Value::as_array)
        .is_some_and(|types| types.iter().any(|t| t.as_str() == Some("cdylib")));
    if !is_cdylib {
        return Err(format!(
            "{id}: {} is not a drop-in mod (expected crate-type cdylib)",
            manifest.display()
        ));
    }
    let dependencies = declarations.get(name).cloned().unwrap_or_default();
    if dependencies.len() > 32 {
        return Err(format!("{id}: too many dependencies (maximum 32)"));
    }
    for (index, dep) in dependencies.iter().enumerate() {
        if dep.is_empty()
            || !dep.bytes().all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-' | b'.')
            })
            || dep == id
            || dependencies[..index].contains(dep)
        {
            return Err(format!(
                "{id}: invalid, self or duplicate dependency: {dep}"
            ));
        }
    }
    let kind = Kind::DropIn {
        package: name.to_string(),
        lib,
        dependencies,
    };
    Ok(Resolved {
        id: id.to_string(),
        version: version.to_string(),
        kind,
        hash: hash_tree(dir)?,
        path: dir.to_path_buf(),
    })
}

/// The version in a `.mmc`'s `mod.json`.
fn mmc_version(bytes: &[u8]) -> Result<String, String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| format!("not a .mmc: {e}"))?;
    let entry = archive
        .by_name("mod.json")
        .map_err(|_| "no mod.json".to_string())?;
    let manifest: serde_json::Value =
        serde_json::from_reader(entry).map_err(|e| format!("bad mod.json: {e}"))?;
    manifest["version"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "mod.json has no version".into())
}

/// Hash of every file under `dir` except build output, in a stable order.
pub fn hash_tree(dir: &Path) -> Result<String, String> {
    let mut files = Vec::new();
    collect(dir, dir, &mut files)?;
    files.sort();
    let mut hasher = Sha256::new();
    for relative in files {
        let bytes =
            fs::read(dir.join(&relative)).map_err(|e| format!("can't read {relative}: {e}"))?;
        hasher.update(relative.as_bytes());
        hasher.update([0]);
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
    }
    Ok(hex(&hasher.finalize()))
}

pub fn collect(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("can't list {}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        if name == "target" || name.to_string_lossy().starts_with('.') {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            collect(root, &path, out)?;
        } else if let Ok(relative) = path.strip_prefix(root) {
            out.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(())
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod public_index_tests {
    use super::*;
    use crate::catalog::Problem;
    use std::io::{Cursor, Write};

    const ID: &str = "fixture-mod";
    const VERSION: &str = "1.2.3";
    const PUBLIC_RELEASE: &str = concat!(
        "https://github.com/devmogged/mods/releases/download/",
        "fixture-mod-v1.2.3/fixture-mod-1.2.3.mmc",
    );
    const WINDOWS: &str = "windows-x86_64.dll";
    const LINUX: &str = "linux-x86_64.so";
    const ABI: u32 = 1;

    fn archive(id: &str, version: &str, platforms: &[&str]) -> Vec<u8> {
        archive_with_dependencies(id, version, ABI, &[], platforms)
    }

    fn archive_with_dependencies(
        id: &str,
        version: &str,
        abi: u32,
        dependencies: &[&str],
        platforms: &[&str],
    ) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let stored = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zip.start_file("mod.json", stored).unwrap();
        let manifest = serde_json::json!({
            "id": id,
            "version": version,
            "abi": abi,
            "dependencies": dependencies,
        });
        zip.write_all(manifest.to_string().as_bytes()).unwrap();
        for platform in platforms {
            zip.start_file(*platform, stored).unwrap();
            zip.write_all(b"fixture payload, not executable").unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn row(url: &str, size: usize, digest: &str) -> String {
        format!(
            "[[mods]]\nid = {ID:?}\nversion = {VERSION:?}\nkind = \"drop-in\"\n\
            download = {url:?}\nsize = {size}\nsha256 = {digest:?}\n"
        )
    }

    fn catalog(bytes: &[u8]) -> String {
        row(PUBLIC_RELEASE, bytes.len(), &hex(&Sha256::digest(bytes)))
    }

    fn selected(
        source: &str,
        version: &str,
        index: &[u8],
        trusted_index_sha256: &str,
        artifact: &[u8],
        platforms: &[&str],
    ) -> Result<(String, String), crate::catalog::Problem> {
        let catalog = crate::catalog::Catalog::pinned(index, trusted_index_sha256)?;
        let release = catalog.select(source, ID, version)?;
        let hash = release.verify(
            artifact,
            platforms,
            &std::collections::BTreeSet::from([ID]),
            ABI,
        )?;
        Ok((version.to_string(), hash))
    }

    fn selected_public(
        index: &str,
        artifact: &[u8],
        platforms: &[&str],
    ) -> Result<(String, String), crate::catalog::Problem> {
        let index = index.as_bytes();
        selected(
            "mods",
            VERSION,
            index,
            &hex(&Sha256::digest(index)),
            artifact,
            platforms,
        )
    }

    #[test]
    fn official_exact_index_and_artifact_are_resolved_for_all_requested_platforms() {
        let bytes = archive(ID, VERSION, &[WINDOWS, LINUX]);
        assert_eq!(
            selected_public(&catalog(&bytes), &bytes, &[WINDOWS, LINUX]),
            Ok((VERSION.to_string(), hex(&Sha256::digest(&bytes)))),
        );
    }

    #[test]
    fn unfamiliar_source_untrusted_index_or_inexact_version_is_refused() {
        let bytes = archive(ID, VERSION, &[WINDOWS]);
        let index = catalog(&bytes);
        let trusted = hex(&Sha256::digest(index.as_bytes()));
        for (source, request, digest, expected) in [
            ("private", VERSION, trusted.as_str(), Problem::Source),
            ("external", VERSION, trusted.as_str(), Problem::Source),
            ("mods", "1.2", trusted.as_str(), Problem::NotListed),
            ("mods", VERSION, "untrusted", Problem::Pin),
        ] {
            assert_eq!(
                selected(
                    source,
                    request,
                    index.as_bytes(),
                    digest,
                    &bytes,
                    &[WINDOWS]
                ),
                Err(expected),
            );
        }
    }

    #[test]
    fn changed_catalog_is_refused_even_with_valid_original_sha_pin() {
        let bytes = archive(ID, VERSION, &[WINDOWS]);
        let original = catalog(&bytes);
        let trusted = hex(&Sha256::digest(original.as_bytes()));
        let changed = format!("{original}# same valid catalog rows, different bytes\n");
        assert_eq!(
            selected(
                "mods",
                VERSION,
                changed.as_bytes(),
                &trusted,
                &bytes,
                &[WINDOWS]
            ),
            Err(Problem::Pin),
        );
    }

    #[test]
    fn duplicate_rows_wrong_size_digest_and_unapproved_download_are_refused() {
        let bytes = archive(ID, VERSION, &[WINDOWS]);
        let good = catalog(&bytes);
        let digest = hex(&Sha256::digest(&bytes));
        for (bad, expected) in [
            (format!("{good}\n{good}"), Problem::Duplicate),
            (row(PUBLIC_RELEASE, bytes.len() + 1, &digest), Problem::Size),
            (
                row(PUBLIC_RELEASE, bytes.len(), &"0".repeat(64)),
                Problem::Digest,
            ),
            (
                row("https://example.invalid/fixture.mmc", bytes.len(), &digest),
                Problem::Origin,
            ),
        ] {
            assert_eq!(selected_public(&bad, &bytes, &[WINDOWS]), Err(expected));
        }
    }

    #[test]
    fn even_pinned_packages_need_matching_manifest_and_requested_platform_members() {
        for (bytes, expected) in [
            (
                archive("wrong-mod", VERSION, &[WINDOWS, LINUX]),
                Problem::Identity,
            ),
            (archive(ID, "9.9.9", &[WINDOWS, LINUX]), Problem::Identity),
            (archive(ID, VERSION, &[WINDOWS]), Problem::Platform),
            (
                archive_with_dependencies(ID, VERSION, ABI + 1, &[], &[WINDOWS, LINUX]),
                Problem::Abi,
            ),
            (b"not a zip file".to_vec(), Problem::Archive),
        ] {
            assert_eq!(
                selected_public(&catalog(&bytes), &bytes, &[WINDOWS, LINUX]),
                Err(expected),
            );
        }
    }

    #[test]
    fn public_catalog_dependencies_are_bound_to_the_same_package_and_selected_pack() {
        let bytes = archive_with_dependencies(ID, VERSION, ABI, &["helper-mod"], &[WINDOWS]);
        let no_dependency_row = catalog(&bytes);
        assert_eq!(
            selected_public(&no_dependency_row, &bytes, &[WINDOWS]),
            Err(Problem::Dependencies),
        );
        let index = format!("{no_dependency_row}dependencies = [\"helper-mod\"]\n");
        let trusted = hex(&Sha256::digest(index.as_bytes()));
        let catalog = crate::catalog::Catalog::pinned(index.as_bytes(), &trusted).unwrap();
        let release = catalog.select("mods", ID, VERSION).unwrap();
        assert_eq!(
            selected_public(&index, &bytes, &[WINDOWS]),
            Err(Problem::Dependencies),
        );
        assert_eq!(
            release.verify(
                &bytes,
                &[WINDOWS],
                &std::collections::BTreeSet::from([ID, "helper-mod"]),
                ABI,
            ),
            Ok(hex(&Sha256::digest(&bytes))),
        );
    }
}
