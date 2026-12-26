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
#[serde(untagged, deny_unknown_fields)]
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
    /// Verified public archive or its local provider; bytes are held through the build.
    HeldPackage {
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
        ModSpec::Git { .. } => Err(format!(
            "{id}: stage the exact Git checkout and supply --git-source-dir"
        )),
        ModSpec::Published { version, source } if source == "mods" => Err(format!(
            "{id} {version}: stage the exact public release and supply --public-index-dir and --public-index-sha256"
        )),
        ModSpec::Published { version, source } => Err(format!(
            "{id} {version}: unsupported source {source:?}; use {{ path = \"...\" }}"
        )),
    }
}

pub(crate) fn resolve_crate(
    id: &str,
    dir: &Path,
    declarations: &ModDependencies,
) -> Result<Resolved, String> {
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
    fn public_mod_ids_and_dependency_count_match_the_native_loader() {
        let h = "0".repeat(64);
        for id in ["A", "minecraft", "_mod", "com0.foo", &"x".repeat(65)] {
            let listing = format!(
                "[[mods]]\nid={id:?}\nversion=\"1\"\nkind=\"drop-in\"\ndownload=\"https://github.com/devmogged/mods/releases/download/{id}-v1/{id}-1.mmc\"\nsize=1\nsha256={h:?}\n"
            );
            let index = crate::catalog::Catalog::pinned(
                listing.as_bytes(),
                &hex(&Sha256::digest(listing.as_bytes())),
            )
            .unwrap();
            assert!(
                matches!(index.select("mods", id, "1"), Err(Problem::Origin)),
                "{id}"
            );
        }
        let ids: Vec<String> = (0..33).map(|i| format!("helper-{i}")).collect();
        for (dependencies, expected) in [
            (
                ids[..32].iter().map(String::as_str).collect::<Vec<_>>(),
                true,
            ),
            (ids.iter().map(String::as_str).collect(), false),
            (vec!["UpperCase"], false),
            (vec!["a_b.c-1"], true),
        ] {
            let bytes = archive_with_dependencies(ID, VERSION, ABI, &dependencies, &[WINDOWS]);
            let index = format!("{}dependencies = {dependencies:?}\n", catalog(&bytes));
            let cat = crate::catalog::Catalog::pinned(
                index.as_bytes(),
                &hex(&Sha256::digest(index.as_bytes())),
            )
            .unwrap();
            let selected = std::iter::once(ID)
                .chain(dependencies.iter().copied())
                .collect();
            let result =
                cat.select("mods", ID, VERSION)
                    .unwrap()
                    .verify(&bytes, &[WINDOWS], &selected, ABI);
            assert_eq!(result.is_ok(), expected, "{dependencies:?}");
            if !expected {
                assert_eq!(result, Err(Problem::Dependencies));
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn local_archive_alias_is_not_a_provider_for_a_published_dependency() {
        use std::{
            fs,
            time::{SystemTime, UNIX_EPOCH},
        };
        let root = std::env::temp_dir().join(format!(
            "mmc-public-provider-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _cleanup = FixtureDirectory(root.clone());
        for name in ["engine", "api/src", "scripts", "staged"] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        fs::write(root.join("engine/Cargo.toml"), "").unwrap();
        fs::write(
            root.join("api/src/abi.rs"),
            "pub const ABI_VERSION: u32 = 1;",
        )
        .unwrap();
        fs::write(root.join("scripts/mod-dependencies.json"), "{}").unwrap();
        fs::write(root.join("pack.toml"), "[pack]\nid='sample'\nname='sample'\nversion='1'\n[mods]\nfixture-mod={source='mods',version='1.2.3'}\nhelper={mmc='helper.mmc'}\n[targets]\ntest='x86_64-unknown-linux-gnu'\n").unwrap();
        let dependent = archive_with_dependencies(ID, VERSION, ABI, &["helper"], &[LINUX]);
        let index = format!("{}dependencies=[\"helper\"]\n", catalog(&dependent));
        fs::write(root.join("staged/index.toml"), &index).unwrap();
        fs::write(root.join("staged/fixture-mod-1.2.3.mmc"), &dependent).unwrap();
        fs::write(
            root.join("helper.mmc"),
            archive("some-other-id", VERSION, &[LINUX]),
        )
        .unwrap();
        let err = crate::build::build(&crate::build::Options {
            pack_file: root.join("pack.toml"),
            profile: "pack".into(),
            targets: Vec::new(),
            force: false,
            git_source_dir: None,
            public_index: Some(crate::build::PublicIndex {
                directory: root.join("staged"),
                trusted_sha256: hex(&Sha256::digest(index)),
            }),
        })
        .unwrap_err();
        assert!(err.contains("helper") && err.contains("mod.json"), "{err}");
        assert!(!root.join("target/packs").exists());

        // A correctly named local provider is held across the build, not just
        // checked by name and reopened later.
        let expected = archive("helper", VERSION, &[LINUX]);
        fs::write(root.join("helper.mmc"), &expected).unwrap();
        let local = super::resolve(
            &root,
            "helper",
            &ModSpec::File {
                mmc: "helper.mmc".into(),
            },
            &ModDependencies::new(),
        )
        .unwrap();
        let mut mods = vec![
            Resolved {
                id: ID.into(),
                version: VERSION.into(),
                kind: Kind::HeldPackage {
                    bytes: dependent,
                    dependencies: vec!["helper".into()],
                },
                path: root.join("staged/fixture-mod-1.2.3.mmc"),
                hash: String::new(),
            },
            local,
        ];
        let mut budget = 4 << 20;
        crate::build::hold_public_providers(
            &mut mods,
            &[LINUX],
            &std::collections::BTreeSet::from([ID, "helper"]),
            ABI,
            &mut budget,
        )
        .unwrap();
        fs::write(root.join("helper.mmc"), b"later local replacement").unwrap();
        let Kind::HeldPackage { bytes, .. } = &mods[1].kind else {
            panic!("provider was not held")
        };
        assert_eq!(bytes, &expected);
        assert_eq!(budget, (4 << 20) - expected.len() as u64);

        // A path provider must not insulate a transitive prebuilt archive from
        // checking. Re-resolve here so the incorrect archive's own digest is
        // current: it is its internal identity, not a stale hash, that fails.
        fs::write(
            root.join("helper.mmc"),
            archive("different", VERSION, &[LINUX]),
        )
        .unwrap();
        let local = super::resolve(
            &root,
            "helper",
            &ModSpec::File {
                mmc: "helper.mmc".into(),
            },
            &ModDependencies::new(),
        )
        .unwrap();
        let mut chain = [
            held_node(ID, &["bridge"]),
            path_node("bridge", "bridge", &["helper"]),
            local,
        ];
        let err = provider_result(&mut chain).unwrap_err();
        assert!(err.contains("helper") && err.contains("mod.json"), "{err}");

        // A local crate's pack key must not rename its default SDK export.
        fs::create_dir_all(root.join("wayshrine/src")).unwrap();
        fs::write(
            root.join("wayshrine/Cargo.toml"),
            "[package]\nname='wayshrine'\nversion='1.0.0'\n[lib]\ncrate-type=['cdylib']\n",
        )
        .unwrap();
        fs::write(
            root.join("wayshrine/src/lib.rs"),
            "moddedmc_api::export_mod!(Wayshrine);",
        )
        .unwrap();
        let pack = root.join("pack.toml");
        let text = fs::read_to_string(&pack)
            .unwrap()
            .replace("mmc='helper.mmc'", "path='wayshrine'");
        fs::write(&pack, text).unwrap();
        let error = crate::build::build(&crate::build::Options {
            pack_file: pack,
            targets: Vec::new(),
            profile: "pack".into(),
            force: false,
            git_source_dir: None,
            public_index: Some(crate::build::PublicIndex {
                directory: root.join("staged"),
                trusted_sha256: hex(&Sha256::digest(
                    fs::read(root.join("staged/index.toml")).unwrap(),
                )),
            }),
        })
        .unwrap_err();
        assert!(
            error.contains("helper") && error.contains("wayshrine"),
            "{error}"
        );
        assert!(!root.join("target/packs").exists());
    }

    fn held_node(id: &str, deps: &[&str]) -> Resolved {
        Resolved {
            id: id.into(),
            version: VERSION.into(),
            kind: Kind::HeldPackage {
                bytes: Vec::new(),
                dependencies: deps.iter().map(|d| (*d).to_owned()).collect(),
            },
            path: format!("{id}.mmc").into(),
            hash: String::new(),
        }
    }

    fn path_node(id: &str, package: &str, deps: &[&str]) -> Resolved {
        let mut m = held_node(id, &[]);
        m.kind = Kind::DropIn {
            package: package.into(),
            lib: package.replace('-', "_"),
            dependencies: deps.iter().map(|d| (*d).to_owned()).collect(),
        };
        m
    }

    fn provider_result(mods: &mut [Resolved]) -> Result<(), String> {
        let ids: Vec<_> = mods.iter().map(|m| m.id.clone()).collect();
        let selected = ids.iter().map(String::as_str).collect();
        crate::build::hold_public_providers(mods, &[LINUX], &selected, ABI, &mut (4 << 20))
    }

    #[test]
    fn public_path_providers_require_their_source_id_and_transitive_dependencies() {
        let mut missing = [
            held_node("public", &["kitchen"]),
            path_node("kitchen", "kitchen", &["create"]),
        ];
        assert!(
            provider_result(&mut missing)
                .unwrap_err()
                .contains("create")
        );
        let mut alias = [
            held_node("public", &["helper"]),
            path_node("helper", "wayshrine", &[]),
        ];
        let error = provider_result(&mut alias).unwrap_err();
        assert!(
            error.contains("helper") && error.contains("wayshrine"),
            "{error}"
        );
        // Even a local-only cycle or alias in an unrelated component is not a public provider.
        let mut valid = [
            held_node("public", &["left", "right"]),
            path_node("left", "left", &["shared"]),
            path_node("right", "right", &["shared"]),
            path_node("shared", "shared", &[]),
            path_node("unrelated", "legacy-alias", &["unrelated"]),
        ];
        provider_result(&mut valid).unwrap();
    }

    #[test]
    fn cycles_among_public_or_mixed_providers_are_rejected_before_build() {
        let mut public = [held_node("a", &["b"]), held_node("b", &["a"])];
        assert!(provider_result(&mut public).unwrap_err().contains("cycle"));
        let mut mixed = [
            held_node("root", &["a"]),
            path_node("a", "a", &["b"]),
            path_node("b", "b", &["a"]),
        ];
        assert!(provider_result(&mut mixed).unwrap_err().contains("cycle"));
    }

    #[cfg(target_os = "linux")]
    struct FixtureDirectory(std::path::PathBuf);
    #[cfg(target_os = "linux")]
    impl Drop for FixtureDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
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
