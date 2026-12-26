//! Building a pack for its targets: the stock server, `.mmc` files and a `pack.lock`.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Instant,
};

use sha2::{Digest, Sha256};

use crate::{
    catalog::{self, Catalog},
    git_source::StagedSources,
    manifest::{self, Kind, ModSpec, Resolved, hex},
};

pub struct Options {
    pub pack_file: PathBuf,
    pub targets: Vec<String>,
    pub profile: String,
    pub force: bool,
    pub public_index: Option<PublicIndex>,
    pub git_source_dir: Option<PathBuf>,
}

pub struct PublicIndex {
    pub directory: PathBuf,
    pub trusted_sha256: String,
}

const BUILDER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Where a Rust target puts things and what its `.mmc` entry is called.
struct Platform {
    triple: String,
    os: &'static str,
    arch: String,
    lib_prefix: &'static str,
    lib_ext: &'static str,
    exe_ext: &'static str,
}

impl Platform {
    /// The library entry a `.mmc` carries for this platform, as the host looks it up.
    fn mmc_entry(&self) -> String {
        format!("{}-{}.{}", self.os, self.arch, self.lib_ext)
    }

    fn new(triple: &str) -> Result<Self, String> {
        let arch = triple.split('-').next().unwrap_or_default().to_string();
        let (os, lib_prefix, lib_ext, exe_ext) = if triple.contains("windows") {
            ("windows", "", "dll", ".exe")
        } else if triple.contains("linux") {
            ("linux", "lib", "so", "")
        } else if triple.contains("apple") {
            ("macos", "lib", "dylib", "")
        } else {
            return Err(format!("unsupported target {triple}"));
        };
        Ok(Self {
            triple: triple.to_string(),
            os,
            arch,
            lib_prefix,
            lib_ext,
            exe_ext,
        })
    }
}

pub fn build(options: &Options) -> Result<(), String> {
    let pack_file = fs::canonicalize(&options.pack_file)
        .map_err(|e| format!("can't find {}: {e}", options.pack_file.display()))?;
    // Windows canonical paths are `\\?\N:\...`, which cargo can't read in a manifest.
    let pack_file = pack_file
        .to_str()
        .and_then(|p| p.strip_prefix(r"\\?\"))
        .map_or(pack_file.clone(), PathBuf::from);
    let base = pack_file
        .parent()
        .ok_or("pack.toml has no folder")?
        .to_path_buf();
    let repo = find_repo(&base)?;
    let pack = manifest::load(&pack_file)?;
    let declarations = manifest::load_dependencies(&repo)?;
    let names: Vec<String> = if options.targets.is_empty() {
        pack.targets.keys().cloned().collect()
    } else {
        options.targets.clone()
    };
    let public = options
        .public_index
        .as_ref()
        .filter(|_| pack.mods.values().any(is_public_source));
    let catalog = public
        .map(|source| Catalog::from_directory(&source.directory, &source.trusted_sha256))
        .transpose()
        .map_err(|p| format!("public index: {}", p.message()))?;
    let required_entries = if catalog.is_some() {
        names
            .iter()
            .map(|name| {
                let triple = pack
                    .targets
                    .get(name)
                    .ok_or_else(|| format!("the pack has no target {name}"))?;
                Ok(Platform::new(triple)?.mmc_entry())
            })
            .collect::<Result<Vec<_>, String>>()?
    } else {
        Vec::new()
    };
    let entries: Vec<_> = required_entries.iter().map(String::as_str).collect();
    let selected = pack
        .mods
        .keys()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let public_abi = catalog
        .as_ref()
        .map(|_| read_abi_version(&repo))
        .transpose()?;
    let mut staged_git = if options.git_source_dir.is_some()
        && pack
            .mods
            .values()
            .any(|spec| matches!(spec, ModSpec::Git { .. }))
    {
        Some(StagedSources::new()?)
    } else {
        None
    };
    let mut budget = catalog::MAX_HELD_BYTES;
    let mut mods = pack
        .mods
        .iter()
        .map(|(id, spec)| {
            if let (Some(catalog), Some(input), Some(abi), ModSpec::Published { source, version }) =
                (&catalog, public, public_abi, spec)
                && is_public_source(spec)
            {
                let inspected = catalog.select(source, id, version).and_then(|release| {
                    let (bytes, hash) =
                        release.capture(&input.directory, &entries, &selected, abi, &mut budget)?;
                    Ok(Resolved {
                        id: id.clone(),
                        version: version.clone(),
                        kind: Kind::HeldPackage {
                            bytes,
                            dependencies: release.dependencies().to_vec(),
                        },
                        path: input.directory.join(release.file_name()),
                        hash,
                    })
                });
                return inspected.map_err(|p| format!("{id} {version}: {}", p.message()));
            }
            if let (Some(stage), Some(source), ModSpec::Git { git, rev }) =
                (&mut staged_git, &options.git_source_dir, spec)
            {
                return stage.resolve(source, id, git, rev, &declarations);
            }
            manifest::resolve(&base, id, spec, &declarations)
        })
        .collect::<Result<Vec<_>, _>>()?;

    if let Some(abi) = public_abi {
        hold_public_providers(&mut mods, &entries, &selected, abi, &mut budget)?;
    }
    let host = host_triple(&repo)?;
    let lock = lock_text(&pack, &mods, &repo, &options.profile);
    // `.gitmodules` ignores changes inside the Pumpkin submodule, so ask it directly. Every mod
    // also builds against the shared SDK and the workspace's lock and toolchain.
    let inputs_dirty = git_dirty(&repo.join("engine").join("pumpkin"), ".")
        || [
            "engine",
            "api",
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
        ]
        .iter()
        .any(|path| git_dirty(&repo, path));

    for name in &names {
        let triple = pack
            .targets
            .get(name)
            .ok_or_else(|| format!("the pack has no target {name}"))?;
        let platform = Platform::new(triple)?;
        let out = repo
            .join("target")
            .join("packs")
            .join(&pack.pack.id)
            .join(name);
        let binary = out.join(format!("pack-{}{}", pack.pack.id, platform.exe_ext));
        let key = hex(&Sha256::digest(format!("{lock}\n{triple}").as_bytes()));
        let key_file = out.join(".build-key");
        // Dirty shared inputs can change the output without changing the lock.
        if !options.force
            && !inputs_dirty
            && binary.exists()
            && mods.iter().all(|m| {
                let path = out.join("mods").join(format!("{}.mmc", m.id));
                match &m.kind {
                    Kind::HeldPackage { bytes, .. } => catalog::cache_matches(&path, bytes),
                    _ => path.is_file(),
                }
            })
            && fs::read_to_string(&key_file).is_ok_and(|k| k == key)
        {
            println!("{name}: up to date ({})", out.display());
            continue;
        }

        // Drop the key before touching any artifact, so a build that fails halfway is never
        // taken for an up-to-date one.
        if let Err(e) = fs::remove_file(&key_file)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(format!("can't clear {}: {e}", key_file.display()));
        }
        let started = Instant::now();
        let mods_dir = out.join("mods");
        if mods_dir.exists() {
            fs::remove_dir_all(&mods_dir)
                .map_err(|e| format!("can't clear {}: {e}", mods_dir.display()))?;
        }
        fs::create_dir_all(&mods_dir)
            .map_err(|e| format!("can't create {}: {e}", mods_dir.display()))?;

        let abi = match public_abi {
            Some(abi) => abi,
            None => read_abi_version(&repo)?,
        };
        for m in &mods {
            match &m.kind {
                Kind::DropIn {
                    package,
                    lib,
                    dependencies,
                } => {
                    let library = build_drop_in(
                        &m.path,
                        &host,
                        &platform,
                        &options.profile,
                        package,
                        lib,
                        matches!(pack.mods.get(&m.id), Some(ModSpec::Git { .. })),
                    )?;
                    write_mmc(
                        abi,
                        &mods_dir.join(format!("{}.mmc", m.id)),
                        m,
                        &platform,
                        &library,
                        dependencies,
                    )?;
                }
                Kind::HeldPackage { bytes, .. } => {
                    let path = mods_dir.join(format!("{}.mmc", m.id));
                    fs::write(&path, bytes)
                        .map_err(|e| format!("{}: can't write {}: {e}", m.id, path.display()))?;
                }
                Kind::Prebuilt => {
                    // The server can't load a mod without a library for its platform.
                    let entry = platform.mmc_entry();
                    let has_library = fs::File::open(&m.path)
                        .ok()
                        .and_then(|file| zip::ZipArchive::new(file).ok())
                        .is_some_and(|mut zip| zip.by_name(&entry).is_ok());
                    if !has_library {
                        return Err(format!(
                            "{}: {} has no {entry} for target {}",
                            m.id,
                            m.path.display(),
                            platform.triple
                        ));
                    }
                    fs::copy(&m.path, mods_dir.join(format!("{}.mmc", m.id)))
                        .map_err(|e| format!("{}: can't copy {}: {e}", m.id, m.path.display()))?;
                }
            }
        }

        let built = build_server(&repo, &host, &platform, &options.profile)?;
        fs::copy(&built, &binary).map_err(|e| {
            format!(
                "can't copy {} to {}: {e}",
                built.display(),
                binary.display()
            )
        })?;
        fs::write(
            out.join("pack.lock"),
            with_packages(&lock, &mods_dir, &mods)?,
        )
        .map_err(|e| e.to_string())?;
        fs::write(&key_file, &key).map_err(|e| e.to_string())?;
        println!(
            "{name}: built {} in {:.1}s ({} mods)",
            out.display(),
            started.elapsed().as_secs_f32(),
            mods.len()
        );
    }
    Ok(())
}

/// A manifest alias does not satisfy an upstream dependency unless the local
/// archive actually provides that ID. Carry the verified bytes to the output.
pub(crate) fn hold_public_providers(
    mods: &mut [Resolved],
    platforms: &[&str],
    selected: &BTreeSet<&str>,
    abi: u32,
    budget: &mut u64,
) -> Result<(), String> {
    // Only roots held on entry came from the public catalog. Follow *their*
    // dependencies, including paths and files, without changing legacy-only
    // components. Enter/leave frames avoid recursive stack growth.
    let by_id: BTreeMap<_, _> = mods
        .iter()
        .enumerate()
        .map(|(i, m)| (m.id.clone(), i))
        .collect();
    let mut stack: Vec<_> = mods
        .iter()
        .enumerate()
        .filter(|(_, m)| matches!(m.kind, Kind::HeldPackage { .. }))
        .map(|(i, _)| (i, false))
        .collect();
    let (mut active, mut done) = (BTreeSet::new(), BTreeSet::new());
    while let Some((i, leaving)) = stack.pop() {
        if leaving {
            active.remove(&i);
            done.insert(i);
            continue;
        }
        if done.contains(&i) {
            continue;
        }
        let provider = &mut mods[i];
        let id = &provider.id;
        if !active.insert(i) {
            return Err(format!(
                "dependency cycle at {id} in the public provider graph"
            ));
        }
        stack.push((i, true));
        if !catalog::native_id(id) {
            return Err(format!("invalid public dependency provider id: {id}"));
        }
        if matches!(provider.kind, Kind::Prebuilt) {
            let (bytes, dependencies) = catalog::hold_local_provider(
                provider, platforms, selected, abi, budget,
            )
            .map_err(|p| {
                format!(
                    "{id}: invalid provider for public dependency: {}",
                    p.message()
                )
            })?;
            provider.kind = Kind::HeldPackage {
                bytes,
                dependencies,
            };
        }
        let dependencies = match &provider.kind {
            Kind::HeldPackage { dependencies, .. } => dependencies,
            Kind::DropIn {
                package,
                dependencies,
                ..
            } => {
                // The SDK exports Cargo's package name by default. Do not
                // rebrand a source crate with the pack manifest's alias.
                if package != id {
                    return Err(format!(
                        "public dependency {id} names a different source package: {package}"
                    ));
                }
                dependencies
            }
            Kind::Prebuilt => unreachable!("the archive was captured above"),
        };
        for dependency in dependencies.iter().rev() {
            let next = by_id
                .get(dependency)
                .ok_or_else(|| format!("{id}: missing provider {dependency}"))?;
            stack.push((*next, false));
        }
    }
    Ok(())
}

fn is_public_source(spec: &ModSpec) -> bool {
    matches!(spec, ModSpec::Published { source, .. } if source == "mods")
}

/// The moddedMC-rust checkout: the nearest folder above the pack with `engine/Cargo.toml`.
fn find_repo(start: &Path) -> Result<PathBuf, String> {
    let mut dir = Some(start);
    while let Some(d) = dir {
        if d.join("engine").join("Cargo.toml").exists() && d.join("api").exists() {
            return Ok(d.to_path_buf());
        }
        dir = d.parent();
    }
    // Packs kept elsewhere build against the checkout the builder runs from.
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    if cwd.join("engine").join("Cargo.toml").exists() {
        return Ok(cwd);
    }
    Err("run this inside a moddedMC-rust checkout".into())
}

fn host_triple(repo: &Path) -> Result<String, String> {
    let output = Command::new("rustc")
        .arg("-vV")
        .current_dir(repo.join("engine"))
        .output()
        .map_err(|e| format!("can't run rustc: {e}"))?;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|l| l.strip_prefix("host: "))
        .map(str::to_owned)
        .ok_or_else(|| "rustc didn't say its host target".into())
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn git_dirty(repo: &Path, pathspec: &str) -> bool {
    git(repo, &["status", "--porcelain", "--", pathspec]).is_none_or(|s| !s.is_empty())
}

fn lock_text(pack: &manifest::Pack, mods: &[Resolved], repo: &Path, profile: &str) -> String {
    let engine = repo.join("engine");
    let pumpkin =
        git(&engine.join("pumpkin"), &["rev-parse", "HEAD"]).unwrap_or_else(|| "unknown".into());
    let platform = git(repo, &["rev-parse", "HEAD"]).unwrap_or_else(|| "unknown".into());
    let mut text = String::new();
    let _ = writeln!(
        text,
        "# Written by moddedmc-pack {BUILDER_VERSION}. What this build contains, exactly."
    );
    let _ = writeln!(text, "[pack]");
    let _ = writeln!(text, "id = {:?}", pack.pack.id);
    let _ = writeln!(text, "name = {:?}", pack.pack.name);
    let _ = writeln!(text, "version = {:?}", pack.pack.version);
    let _ = writeln!(text, "profile = {profile:?}");
    let _ = writeln!(text, "\n[engine]");
    let _ = writeln!(text, "pumpkin = {pumpkin:?}");
    let _ = writeln!(text, "moddedmc = {platform:?}");
    for m in mods {
        let _ = writeln!(text, "\n[[mod]]");
        let _ = writeln!(text, "id = {:?}", m.id);
        let _ = writeln!(text, "version = {:?}", m.version);
        let _ = writeln!(text, "kind = {:?}", "drop-in");
        let _ = writeln!(text, "sha256 = {:?}", m.hash);
        if let Some(ModSpec::Git { git, rev }) = pack.mods.get(&m.id) {
            let _ = writeln!(text, "git = {git:?}");
            let _ = writeln!(text, "rev = {rev:?}");
        }
        if let Kind::DropIn { dependencies, .. } | Kind::HeldPackage { dependencies, .. } = &m.kind
            && !dependencies.is_empty()
        {
            let _ = writeln!(text, "dependencies = {dependencies:?}");
        }
    }
    text
}

/// The lock plus each built `.mmc` file's digest. The server refuses to open a world when a
/// required package is missing or differs. Every mod is required: packs have no optional mods.
fn with_packages(lock: &str, mods_dir: &Path, mods: &[Resolved]) -> Result<String, String> {
    let mut text = lock.to_owned();
    for m in mods {
        let file = format!("{}.mmc", m.id);
        let bytes = fs::read(mods_dir.join(&file)).map_err(|e| format!("{}: {e}", m.id))?;
        let _ = writeln!(text, "\n[[package]]");
        let _ = writeln!(text, "id = {:?}", m.id);
        let _ = writeln!(text, "file = {:?}", format!("mods/{file}"));
        let _ = writeln!(text, "sha256 = {:?}", hex(&Sha256::digest(&bytes)));
        let _ = writeln!(text, "required = true");
    }
    Ok(text)
}

/// `cargo build` for the host, `cargo zigbuild --target` for anything else (the Pi).
fn cargo(dir: &Path, host: &str, platform: &Platform) -> Command {
    let mut command = Command::new("cargo");
    command.current_dir(dir);
    if platform.triple == host {
        command.arg("build");
    } else {
        command.args(["zigbuild", "--target", &platform.triple]);
    }
    command
}

fn run(mut command: Command, what: &str) -> Result<(), String> {
    let status = command
        .status()
        .map_err(|e| format!("can't run cargo for {what}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("building {what} failed ({status})"))
    }
}

fn target_dir(root: &Path, host: &str, platform: &Platform, profile: &str) -> PathBuf {
    let target = root.join("target");
    if platform.triple == host {
        target.join(profile)
    } else {
        target.join(&platform.triple).join(profile)
    }
}

/// Builds the crate at `dir` itself, not a same-named package of the builder's workspace, and
/// takes the library from the path Cargo reports, wherever its target directory is.
fn build_drop_in(
    dir: &Path,
    host: &str,
    platform: &Platform,
    profile: &str,
    package: &str,
    lib: &str,
    locked: bool,
) -> Result<PathBuf, String> {
    let mut command = cargo(dir, host, platform);
    if locked {
        command.args(["--locked", "--package", package]);
        command.env("CARGO_TARGET_DIR", dir.join("target"));
    }
    command
        .args([
            "--profile",
            profile,
            "--message-format=json-render-diagnostics",
            "--manifest-path",
        ])
        .arg(dir.join("Cargo.toml"))
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    let output = command
        .output()
        .map_err(|e| format!("can't run cargo for {package}: {e}"))?;
    if !output.status.success() {
        return Err(format!("building {package} failed ({})", output.status));
    }
    let file = format!("{}{lib}.{}", platform.lib_prefix, platform.lib_ext);
    let manifest = if locked {
        Some(
            dir.join("Cargo.toml")
                .canonicalize()
                .map_err(|e| format!("can't locate selected mod manifest: {e}"))?,
        )
    } else {
        None
    };
    let cargo_output = String::from_utf8_lossy(&output.stdout);
    let candidates = cargo_output
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|message| message["reason"] == "compiler-artifact")
        .filter(|message| {
            manifest.as_ref().is_none_or(|expected| {
                message["manifest_path"]
                    .as_str()
                    .and_then(|p| Path::new(p).canonicalize().ok())
                    .as_ref()
                    == Some(expected)
            })
        })
        .filter_map(|message| message["filenames"].as_array().cloned())
        .flatten()
        .filter_map(|name| name.as_str().map(PathBuf::from))
        .filter(|path| path.file_name().is_some_and(|name| name == file.as_str()));
    if !locked {
        return candidates
            .into_iter()
            .next()
            .ok_or_else(|| format!("{package} built, but Cargo reported no {file}"));
    }
    selected_git_library(dir, candidates, package, &file)
}

/// The locked crate's compiler artifact must actually be a unique regular file inside
/// the build-owned target directory. Do not trust a reported basename alone.
fn selected_git_library(
    source: &Path,
    candidates: impl Iterator<Item = PathBuf>,
    package: &str,
    file: &str,
) -> Result<PathBuf, String> {
    let source = source.canonicalize().map_err(|e| e.to_string())?;
    let expected = source.join("target");
    let target = expected.canonicalize().map_err(|e| e.to_string())?;
    if target != expected || !fs::symlink_metadata(&expected).is_ok_and(|m| m.is_dir()) {
        return Err(format!(
            "{package}: the Git build target directory is not isolated"
        ));
    }
    let mut found = BTreeSet::new();
    for candidate in candidates {
        let actual = candidate.canonicalize().map_err(|e| e.to_string())?;
        if !actual.starts_with(&target)
            || !fs::symlink_metadata(&candidate).is_ok_and(|m| m.is_file())
            || !actual.is_file()
        {
            return Err(format!(
                "{package}: Cargo reported a non-regular or external Git library"
            ));
        }
        found.insert(actual);
    }
    if found.len() != 1 {
        return Err(format!(
            "{package}: Cargo did not report one unique staged {file}"
        ));
    }
    found
        .into_iter()
        .next()
        .ok_or_else(|| format!("{package} built, but Cargo reported no {file}"))
}

/// Folders under a mod crate's `resources/` that ship in its `.mmc` under the same name.
const RESOURCE_FOLDERS: [&str; 2] = ["data", "assets"];

fn read_abi_version(repo: &Path) -> Result<u32, String> {
    let abi_source = fs::read_to_string(repo.join("api").join("src").join("abi.rs"))
        .map_err(|e| e.to_string())?;
    abi_source
        .split("ABI_VERSION: u32 = ")
        .nth(1)
        .and_then(|rest| rest.split(';').next())
        .and_then(|n| n.trim().parse().ok())
        .ok_or_else(|| "can't find ABI_VERSION in api/src/abi.rs".to_string())
}

fn is_precompressed(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "ogg" | "jpg" | "jpeg" | "zip" | "gz" | "nbt"
            )
        })
}

/// A `.mmc` like `scripts/pack-mod.ps1` makes: `mod.json`, the library for this platform and the
/// crate's `resources/data/` and `resources/assets/` as `data/` and `assets/`, with optional
/// license and notice files at the archive root.
fn write_mmc(
    abi: u32,
    out: &Path,
    m: &Resolved,
    platform: &Platform,
    library: &Path,
    dependencies: &[String],
) -> Result<(), String> {
    let mut manifest = serde_json::json!({ "id": m.id, "version": m.version, "abi": abi });
    if !dependencies.is_empty() {
        manifest["dependencies"] = serde_json::json!(dependencies);
    }
    let file = fs::File::create(out).map_err(|e| format!("can't write {}: {e}", out.display()))?;
    let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(file));
    let deflated = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let entry = platform.mmc_entry();
    let mut resources = Vec::new();
    for folder in RESOURCE_FOLDERS {
        let dir = m.path.join("resources").join(folder);
        if dir.is_dir() {
            let mut files = Vec::new();
            manifest::collect(&dir, &dir, &mut files)?;
            files.sort();
            resources.extend(
                files
                    .into_iter()
                    .map(|relative| (folder, dir.join(&relative), relative)),
            );
        }
    }
    let written = (|| -> zip::result::ZipResult<()> {
        zip.start_file("mod.json", deflated)?;
        zip.write_all(manifest.to_string().as_bytes())?;
        zip.start_file(entry, deflated)?;
        let mut lib_file = fs::File::open(library)?;
        std::io::copy(&mut lib_file, &mut zip)?;
        for name in ["LICENSE.md", "NOTICE.md"] {
            match fs::read(m.path.join(name)) {
                Ok(contents) => {
                    zip.start_file(name, deflated)?;
                    zip.write_all(&contents)?;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        for (folder, source, relative) in &resources {
            let opts = if is_precompressed(source) {
                stored
            } else {
                deflated
            };
            zip.start_file(format!("{folder}/{relative}"), opts)?;
            let mut res_file = fs::File::open(source)?;
            std::io::copy(&mut res_file, &mut zip)?;
        }
        zip.finish()?;
        Ok(())
    })();
    written.map_err(|e| format!("can't write {}: {e}", out.display()))
}

/// All packs use the same server for a given target and profile.
fn build_server(
    repo: &Path,
    host: &str,
    platform: &Platform,
    profile: &str,
) -> Result<PathBuf, String> {
    let engine = repo.join("engine");
    let mut command = cargo(&engine, host, platform);
    command.args(["-p", "pack-dev", "--profile", profile]);
    run(command, "pack-dev")?;
    let binary =
        target_dir(&engine, host, platform, profile).join(format!("pack-dev{}", platform.exe_ext));
    if binary.exists() {
        Ok(binary)
    } else {
        Err(format!(
            "pack-dev built, but {} is missing",
            binary.display()
        ))
    }
}

#[cfg(all(test, target_os = "linux"))]
mod public_preflight_tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn git_library_must_be_unique_regular_and_inside_the_staged_target() {
        let (_holder, repo, _) = crate::git_source::tests::fixture();
        let root = repo.parent().unwrap();
        let target = root.join("target");
        fs::create_dir_all(target.join("release")).unwrap();
        let inside = target.join("release/libfixture.so");
        let outside = root.join("libfixture.so");
        fs::write(&inside, b"fixture").unwrap();
        fs::write(&outside, b"unrelated").unwrap();
        assert_eq!(
            selected_git_library(
                root,
                [inside.clone()].into_iter(),
                "fixture",
                "libfixture.so"
            )
            .unwrap(),
            inside.canonicalize().unwrap()
        );
        assert!(
            selected_git_library(root, [outside].into_iter(), "fixture", "libfixture.so").is_err()
        );
        let second = target.join("libfixture.so");
        fs::write(&second, b"other").unwrap();
        assert!(
            selected_git_library(
                root,
                [inside.clone(), second].into_iter(),
                "fixture",
                "libfixture.so"
            )
            .is_err()
        );
        #[cfg(unix)]
        {
            let symlink = target.join("release/link.so");
            std::os::unix::fs::symlink(&inside, &symlink).unwrap();
            assert!(
                selected_git_library(root, [symlink].into_iter(), "fixture", "libfixture.so")
                    .is_err()
            );
        }
    }

    #[test]
    fn selected_git_crate_builds_and_packages_its_exact_committed_source() {
        use crate::git_source::tests::{ID, URL, fixture};
        let (_holder, repo, rev) = fixture();
        let root = repo.parent().unwrap();
        let mut stage = StagedSources::new().unwrap();
        std::fs::write(repo.join("src/lib.rs"), b"invalid mutable worktree").unwrap();
        let resolved = stage
            .resolve(root, ID, URL, &rev, &BTreeMap::new())
            .unwrap();
        let Kind::DropIn {
            package,
            lib,
            dependencies,
        } = &resolved.kind
        else {
            panic!("expected resolved Git crate");
        };
        // Compile only the tiny, dependency-free pinned synthetic crate; no server,
        // external Git fetch, media or mod code is needed for this packaging control.
        fs::create_dir(root.join("engine")).unwrap();
        let host = host_triple(root).unwrap();
        let platform = Platform::new(&host).unwrap();
        let library = build_drop_in(
            &resolved.path,
            &host,
            &platform,
            "release",
            package,
            lib,
            true,
        )
        .unwrap();
        assert!(library.is_file());
        let out = root.join("fixture.mmc");
        write_mmc(1, &out, &resolved, &platform, &library, dependencies).unwrap();
        let mut archive = zip::ZipArchive::new(fs::File::open(out).unwrap()).unwrap();
        let manifest: serde_json::Value =
            serde_json::from_reader(archive.by_name("mod.json").unwrap()).unwrap();
        assert_eq!(manifest["id"], ID);
        assert_eq!(manifest["version"], "1.2.3");
        assert_eq!(
            archive.by_name(&platform.mmc_entry()).unwrap().size(),
            fs::metadata(library).unwrap().len()
        );
        let mut data = String::new();
        use std::io::Read as _;
        archive
            .by_name("data/fixture.txt")
            .unwrap()
            .read_to_string(&mut data)
            .unwrap();
        assert_eq!(data, "pinned synthetic data");
        let pack: manifest::Pack = toml::from_str(&format!(
            r#"
[pack]
id = "git-fixture"
name = "Git fixture"
version = "1"
[mods]
fixture-mod = {{ git = {URL:?}, rev = {rev:?} }}
[targets]
local = {host:?}
"#
        ))
        .unwrap();
        let lock = lock_text(&pack, &[resolved], root, "release");
        assert!(lock.contains(&format!("git = {URL:?}")));
        assert!(lock.contains(&format!("rev = {rev:?}")));
        assert!(lock.contains("sha256 = "));
    }

    #[test]
    fn failed_public_preflight_leaves_existing_package_outputs_unchanged() {
        let serial = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let work = std::env::temp_dir().join(format!(
            "moddedmc-catalog-build-{}-{serial}",
            std::process::id()
        ));
        fs::create_dir(&work).unwrap();
        let _scratch = Scratch(work.clone());
        for dir in ["api/src", "engine", "scripts", "staged"] {
            fs::create_dir_all(work.join(dir)).unwrap();
        }
        let output = work.join("target/packs/catalog-fixture/linux");
        fs::create_dir_all(output.join("mods")).unwrap();
        fs::write(output.join(".build-key"), b"existing cache key").unwrap();
        fs::write(output.join("mods/fixture-mod.mmc"), b"existing package").unwrap();
        fs::write(output.join("pack-catalog-fixture"), b"existing server").unwrap();
        fs::write(work.join("engine/Cargo.toml"), b"").unwrap();
        fs::write(
            work.join("api/src/abi.rs"),
            b"pub const ABI_VERSION: u32 = 1;",
        )
        .unwrap();
        fs::write(work.join("scripts/mod-dependencies.json"), b"{}").unwrap();
        let pack_file = work.join("pack.toml");
        fs::write(
            &pack_file,
            br#"
[pack]
id = "catalog-fixture"
name = "Catalog fixture"
version = "1"
[mods]
fixture-mod = { version = "1.2.3", source = "mods" }
[targets]
linux = "x86_64-unknown-linux-gnu"
"#,
        )
        .unwrap();
        let staged = work.join("staged");
        let bytes = b"non-executable staged fixture";
        let index = format!(
            r#"[[mods]]
id = "fixture-mod"
version = "1.2.3"
kind = "drop-in"
download = "https://github.com/devmogged/mods/releases/download/fixture-mod-v1.2.3/fixture-mod-1.2.3.mmc"
size = {}
sha256 = "{}"
"#,
            bytes.len(),
            "0".repeat(64),
        );
        fs::write(staged.join("index.toml"), index.as_bytes()).unwrap();
        fs::write(staged.join("fixture-mod-1.2.3.mmc"), bytes).unwrap();
        for (pin, expected) in [
            (
                "0".repeat(64),
                "public index: public index does not match the caller-held SHA-256",
            ),
            (
                hex(&Sha256::digest(index.as_bytes())),
                "fixture-mod 1.2.3: package SHA-256 does not match the catalog",
            ),
        ] {
            let error = build(&Options {
                pack_file: pack_file.clone(),
                targets: Vec::new(),
                profile: "pack".into(),
                force: false,
                git_source_dir: None,
                public_index: Some(PublicIndex {
                    directory: staged.clone(),
                    trusted_sha256: pin,
                }),
            })
            .unwrap_err();
            assert_eq!(error, expected);
            assert_eq!(
                fs::read(output.join(".build-key")).unwrap(),
                b"existing cache key"
            );
            assert_eq!(
                fs::read(output.join("mods/fixture-mod.mmc")).unwrap(),
                b"existing package"
            );
            assert_eq!(
                fs::read(output.join("pack-catalog-fixture")).unwrap(),
                b"existing server"
            );
        }
    }
}
