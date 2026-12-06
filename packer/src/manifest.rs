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
fn safe_output_key(key: &str) -> bool {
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
mod tests {
    use super::*;

    #[test]
    fn load_rejects_unsafe_output_keys() {
        let dir = std::env::temp_dir().join(format!("moddedmc-pack-keys-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("pack.toml");
        for key in [
            "",
            ".",
            "..",
            "../outside",
            "a/b",
            "a\\b",
            "/absolute",
            "C:drive",
            "NUL",
            "COM1.txt",
            "trailing.",
            "trailing ",
            "stream:alt",
        ] {
            for (target, mod_id) in [(key, "safe-mod"), ("safe-target", key)] {
                fs::write(&path, format!(
                    "[pack]\nid = \"example\"\nname = \"Example\"\nversion = \"1\"\n[targets]\n{target:?} = \"x86_64-pc-windows-msvc\"\n[mods]\n{mod_id:?} = {{ mmc = \"mod.mmc\" }}\n"
                )).unwrap();
                let result = load(&path);
                if result.is_ok() {
                    fs::remove_dir_all(&dir).unwrap();
                    panic!("unsafe target/mod accepted: {target:?}/{mod_id:?}");
                }
            }
        }
        fs::write(&path, "[pack]\nid = \"example\"\nname = \"Example\"\nversion = \"1\"\n[targets]\nlinux_x86-64 = \"x86_64-unknown-linux-gnu\"\n[mods]\n\"safe.mod-1\" = { mmc = \"mod.mmc\" }\n").unwrap();
        let result = load(&path);
        fs::write(
            &path,
            "[pack]\nid = \"example\"\nname = \"Example\"\nversion = \"1\"\n[server]\nonline-mode = false\n",
        )
        .unwrap();
        let unsupported = load(&path);
        fs::remove_dir_all(&dir).unwrap();
        assert!(result.is_ok());
        assert!(
            unsupported.is_err(),
            "[server] is not applied, so it must not parse"
        );
    }
}
