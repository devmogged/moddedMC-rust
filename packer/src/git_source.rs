//! Explicit, offline selection of a trusted, staged Git checkout by commit object.
//!
//! We do not fetch, check out, apply attributes/filters, or build the caller's mutable
//! worktree. The selected ordinary Git blobs are copied into build-owned scratch space.

use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

use sha2::{Digest, Sha256};

use crate::manifest::{self, ModDependencies, Resolved};

const MAX_FILES: usize = 4_096;
const MAX_TREE_BYTES: usize = 4 * 1024 * 1024;
const MAX_BLOB_BYTES: u64 = 32 * 1024 * 1024;
const MAX_SOURCE_BYTES: u64 = 128 * 1024 * 1024;

pub struct StagedSources {
    directory: PathBuf,
    remaining: u64,
}

impl StagedSources {
    pub fn new() -> Result<Self, String> {
        let serial = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| format!("can't choose Git scratch directory: {e}"))?
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "moddedmc-git-source-{}-{serial}",
            std::process::id()
        ));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(&directory)
            .map_err(|e| format!("can't create Git source scratch: {e}"))?;
        Ok(Self {
            directory,
            remaining: MAX_SOURCE_BYTES,
        })
    }

    pub fn resolve(
        &mut self,
        source: &Path,
        id: &str,
        url: &str,
        rev: &str,
        declarations: &ModDependencies,
    ) -> Result<Resolved, String> {
        if !manifest::safe_output_key(id) || !valid_url(url) || !object_id(rev) {
            return Err(format!(
                "{id}: Git sources require a safe mod ID, a credential-free HTTPS origin, and a full lowercase commit SHA"
            ));
        }
        let source = source
            .canonicalize()
            .map_err(|e| format!("{id}: can't read staged Git source directory: {e}"))?;
        let repo = source
            .join(id)
            .canonicalize()
            .map_err(|e| format!("{id}: can't find staged Git checkout: {e}"))?;
        let git_dir = repo.join(".git");
        if repo != source.join(id)
            || git_dir.canonicalize().ok().as_ref() != Some(&git_dir)
            || !git_dir.is_dir()
            || git_dir.join("objects").canonicalize().ok() != Some(git_dir.join("objects"))
            || git_dir.join("objects/info/alternates").exists()
            || git_dir.join("commondir").exists()
        {
            return Err(format!(
                "{id}: expected an ordinary staged checkout directly under the Git source directory"
            ));
        }
        let origin = output(
            command(
                &git_dir,
                &[
                    "config",
                    "--local",
                    "--no-includes",
                    "--get-all",
                    "remote.origin.url",
                ],
            ),
            2_048,
        )?;
        if text_line(&origin) != Some(url.as_bytes()) {
            return Err(format!("{id}: staged Git checkout origin does not match"));
        }
        let commit = output(
            command(
                &git_dir,
                &[
                    "rev-parse",
                    "--verify",
                    "--end-of-options",
                    &format!("{rev}^{{commit}}"),
                ],
            ),
            128,
        )?;
        if text_line(&commit) != Some(rev.as_bytes()) {
            return Err(format!(
                "{id}: Git revision is not the selected commit object"
            ));
        }
        let tree = output(
            command(&git_dir, &["ls-tree", "-r", "-z", "--full-tree", rev]),
            MAX_TREE_BYTES,
        )?;
        let files = tree_files(&tree, rev.len())?;
        if !files.iter().any(|file| file.path == "Cargo.toml")
            || !files.iter().any(|file| file.path == "Cargo.lock")
        {
            return Err(format!(
                "{id}: a Git mod requires root Cargo.toml and committed Cargo.lock"
            ));
        }
        let directory = self.directory.join(id);
        fs::create_dir(&directory).map_err(|e| format!("{id}: can't stage Git source: {e}"))?;
        let hash = materialize(&git_dir, &directory, &files, &mut self.remaining)?;
        let mut resolved = manifest::resolve_crate(id, &directory, declarations)?;
        if !matches!(&resolved.kind, manifest::Kind::DropIn { package, .. } if package == id) {
            return Err(format!(
                "{id}: Git source package name does not match the mod ID"
            ));
        }
        // Unlike the legacy local path hash, bind all selected tracked bytes and file modes,
        // including hidden Cargo configuration and lockfile.
        resolved.hash = hash;
        Ok(resolved)
    }
}

impl Drop for StagedSources {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn text_line(bytes: &[u8]) -> Option<&[u8]> {
    bytes
        .strip_suffix(b"\r\n")
        .or_else(|| bytes.strip_suffix(b"\n"))
}

fn valid_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let Some((host, path)) = rest.split_once('/') else {
        return false;
    };
    !host.is_empty()
        && !path.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        && path.split('/').all(|part| {
            !part.is_empty()
                && !matches!(part, "." | "..")
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        })
        && url.len() <= 1_024
}

fn object_id(id: &str) -> bool {
    matches!(id.len(), 40 | 64)
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

fn command(git_dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    // Never allow an ambient worktree, config override, replacement object or partial-clone
    // lazy fetch to redirect the immutable local object selection.
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_PROTOCOL_FROM_USER", "0")
        .arg("--no-replace-objects")
        .args([
            "-c",
            "protocol.allow=never",
            "-c",
            "protocol.file.allow=never",
            "--git-dir",
        ])
        .arg(git_dir)
        .args(args)
        .stderr(Stdio::null());
    command
}

// Kill/reap a failed or oversized Git reader before returning.
struct GitChild(Child);
impl Drop for GitChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn output(mut command: Command, maximum: usize) -> Result<Vec<u8>, String> {
    let mut child = GitChild(
        command
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("can't run local Git: {e}"))?,
    );
    let reader = child.0.stdout.take().ok_or("missing Git output")?;
    let mut bytes = Vec::new();
    reader
        .take((maximum + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("can't read Git output: {e}"))?;
    if bytes.len() > maximum {
        return Err("Git source metadata exceeds the supported size".into());
    }
    if !child.0.wait().map_err(|e| e.to_string())?.success() {
        return Err(
            "local Git source lookup failed (ensure the exact commit and origin are staged)".into(),
        );
    }
    Ok(bytes)
}

struct SourceFile {
    path: String,
    object: String,
    executable: bool,
}

fn safe_component(s: &str) -> bool {
    let stem = s
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    !s.is_empty()
        && s.len() <= 180
        && !matches!(
            s.to_ascii_lowercase().as_str(),
            "." | ".." | ".git" | "target"
        )
        && !s.starts_with(' ')
        && !s.ends_with(['.', ' '])
        && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !["COM", "LPT"].iter().any(|&prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|n| n.len() == 1 && matches!(n.as_bytes()[0], b'1'..=b'9'))
        })
        && s.bytes().all(|b| {
            (b' '..=b'~').contains(&b)
                && !matches!(
                    b,
                    b'<' | b'>' | b':' | b'"' | b'\\' | b'|' | b'?' | b'*' | b'~'
                )
        })
}

fn tree_files(tree: &[u8], object_length: usize) -> Result<Vec<SourceFile>, String> {
    let tree = std::str::from_utf8(tree).map_err(|_| "non-UTF-8 Git tree path")?;
    if !tree.ends_with('\0') {
        return Err("missing or truncated Git source tree".into());
    }
    let mut files = Vec::new();
    let mut paths = BTreeMap::<String, (String, bool)>::new();
    for record in tree[..tree.len() - 1].split('\0') {
        if files.len() == MAX_FILES {
            return Err("Git source exceeds the supported file count".into());
        }
        let (metadata, path) = record.split_once('\t').ok_or("invalid Git tree record")?;
        let mut fields = metadata.split(' ');
        let mode = fields.next().ok_or("missing Git tree mode")?;
        if !matches!(mode, "100644" | "100755") || fields.next() != Some("blob") {
            return Err("Git sources cannot contain symlinks, submodules or special files".into());
        }
        let object = fields.next().ok_or("missing Git tree object")?;
        if fields.next().is_some() || object.len() != object_length || !object_id(object) {
            return Err("invalid Git tree object ID".into());
        }
        if path.len() > 480 || !path.split('/').all(safe_component) {
            return Err(format!("unsafe or unsupported Git source path: {path:?}"));
        }
        // Catch duplicate paths, file/directory conflicts and case-fold collisions on Windows.
        for end in path
            .match_indices('/')
            .map(|(i, _)| i)
            .chain(std::iter::once(path.len()))
        {
            let prefix = &path[..end];
            let leaf = end == path.len();
            if let Some((known, was_file)) = paths.get(&prefix.to_ascii_lowercase()) {
                if known != prefix || leaf || *was_file {
                    return Err(format!("colliding Git source path: {path:?}"));
                }
            } else {
                paths.insert(prefix.to_ascii_lowercase(), (prefix.to_owned(), leaf));
            }
        }
        files.push(SourceFile {
            path: path.to_owned(),
            object: object.to_owned(),
            executable: mode == "100755",
        });
    }
    files.sort_unstable_by(|left, right| left.path.cmp(&right.path));
    Ok(files)
}

fn materialize(
    git_dir: &Path,
    directory: &Path,
    files: &[SourceFile],
    remaining: &mut u64,
) -> Result<String, String> {
    let mut child = GitChild(
        command(git_dir, &["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("can't read Git blobs: {e}"))?,
    );
    let mut input = child.0.stdin.take().ok_or("missing Git input")?;
    let mut output = BufReader::new(child.0.stdout.take().ok_or("missing Git output")?);
    let mut hash = Sha256::new();
    for file in files {
        writeln!(input, "{}", file.object).map_err(|e| e.to_string())?;
        let mut header = String::new();
        output
            .by_ref()
            .take(192)
            .read_line(&mut header)
            .map_err(|e| e.to_string())?;
        let mut fields = header
            .strip_suffix('\n')
            .ok_or("truncated Git blob header")?
            .split(' ');
        if fields.next() != Some(file.object.as_str()) || fields.next() != Some("blob") {
            return Err("selected Git blob is missing or changed".into());
        }
        let size: u64 = fields
            .next()
            .ok_or("missing Git blob size")?
            .parse()
            .map_err(|_| "invalid Git blob size")?;
        if fields.next().is_some() || size > MAX_BLOB_BYTES || size > *remaining {
            return Err("selected Git sources exceed the supported byte budget".into());
        }
        *remaining -= size;
        let path = directory.join(&file.path);
        fs::create_dir_all(path.parent().ok_or("missing Git source parent")?)
            .map_err(|e| e.to_string())?;
        let mut target = fs::File::options()
            .create_new(true)
            .write(true)
            .open(&path)
            .map_err(|e| e.to_string())?;
        hash.update(file.path.as_bytes());
        hash.update([0, u8::from(file.executable)]);
        hash.update(size.to_le_bytes());
        let mut left = size;
        let mut buffer = [0_u8; 16 * 1024];
        while left != 0 {
            let n = left.min(buffer.len() as u64) as usize;
            output
                .read_exact(&mut buffer[..n])
                .map_err(|e| e.to_string())?;
            target.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
            hash.update(&buffer[..n]);
            left -= n as u64;
        }
        #[cfg(unix)]
        if file.executable {
            use std::os::unix::fs::PermissionsExt;
            target
                .set_permissions(fs::Permissions::from_mode(0o755))
                .map_err(|e| e.to_string())?;
        }
        let mut delimiter = [0_u8];
        output
            .read_exact(&mut delimiter)
            .map_err(|e| e.to_string())?;
        if delimiter != *b"\n" {
            return Err("invalid Git blob boundary".into());
        }
    }
    drop(input);
    if !child.0.wait().map_err(|e| e.to_string())?.success() {
        return Err("reading the selected Git sources failed".into());
    }
    Ok(manifest::hex(&hash.finalize()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::manifest::{Kind, ModSpec};

    pub(crate) const ID: &str = "fixture-mod";
    pub(crate) const URL: &str = "https://example.org/native/fixture-mod.git";
    const MANIFEST: &[u8] = b"[package]\nname = \"fixture-mod\"\nversion = \"1.2.3\"\nedition = \"2024\"\n[lib]\ncrate-type = [\"cdylib\"]\n";
    const LOCK: &[u8] =
        b"version = 4\n\n[[package]]\nname = \"fixture-mod\"\nversion = \"1.2.3\"\n";

    fn checked_git(repo: &Path, args: &[&str]) -> String {
        let mut command = Command::new("git");
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("GIT_") {
                command.env_remove(name);
            }
        }
        let child = command
            .current_dir(repo)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.autocrlf=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            child.status.success(),
            "Git fixture failed: {}",
            String::from_utf8_lossy(&child.stderr)
        );
        String::from_utf8(child.stdout).unwrap().trim().to_owned()
    }

    pub(crate) fn fixture() -> (StagedSources, PathBuf, String) {
        let holder = StagedSources::new().unwrap();
        let repo = holder.directory.join(ID);
        fs::create_dir_all(repo.join("src")).unwrap();
        fs::create_dir_all(repo.join(".cargo")).unwrap();
        fs::create_dir_all(repo.join("resources/data")).unwrap();
        fs::write(repo.join("Cargo.toml"), MANIFEST).unwrap();
        fs::write(repo.join("Cargo.lock"), LOCK).unwrap();
        fs::write(
            repo.join("resources/data/fixture.txt"),
            b"pinned synthetic data",
        )
        .unwrap();
        fs::write(
            repo.join("src/lib.rs"),
            b"#[unsafe(no_mangle)]\npub extern \"C\" fn fixture() -> u8 { 7 }\n",
        )
        .unwrap();
        fs::write(
            repo.join(".cargo/config.toml"),
            b"# original tracked config\n",
        )
        .unwrap();
        fs::write(repo.join(".gitattributes"), b"src/lib.rs export-ignore\n").unwrap();
        checked_git(&repo, &["init", "--quiet"]);
        checked_git(&repo, &["remote", "add", "origin", URL]);
        checked_git(&repo, &["add", "."]);
        checked_git(
            &repo,
            &["commit", "--quiet", "-m", "pinned synthetic crate"],
        );
        let rev = checked_git(&repo, &["rev-parse", "HEAD"]);
        (holder, repo, rev)
    }

    #[test]
    fn pinned_git_uses_raw_objects_not_mutable_checkout_or_export_rules() {
        let (holder, repo, rev) = fixture();
        let original = fs::read(repo.join("src/lib.rs")).unwrap();
        let mut first = StagedSources::new().unwrap();
        let original_hash = first
            .resolve(&holder.directory, ID, URL, &rev, &BTreeMap::new())
            .unwrap()
            .hash;
        fs::write(
            repo.join(".cargo/config.toml"),
            b"# second tracked config\n",
        )
        .unwrap();
        checked_git(&repo, &["add", ".cargo/config.toml"]);
        checked_git(
            &repo,
            &["commit", "--quiet", "-m", "change hidden input only"],
        );
        let newer = checked_git(&repo, &["rev-parse", "HEAD"]);
        fs::write(repo.join("src/lib.rs"), b"uncommitted and never built").unwrap();
        fs::write(repo.join("untracked"), b"not a committed input").unwrap();
        let mut old = StagedSources::new().unwrap();
        let resolved = old
            .resolve(&holder.directory, ID, URL, &rev, &BTreeMap::new())
            .unwrap();
        assert_eq!(resolved.hash, original_hash);
        assert_eq!(resolved.version, "1.2.3");
        assert!(matches!(resolved.kind, Kind::DropIn { ref package, .. } if package == ID));
        assert_eq!(
            fs::read(resolved.path.join("src/lib.rs")).unwrap(),
            original
        );
        assert_eq!(fs::read(resolved.path.join("Cargo.lock")).unwrap(), LOCK);
        assert_eq!(
            fs::read(resolved.path.join(".cargo/config.toml")).unwrap(),
            b"# original tracked config\n"
        );
        assert!(!resolved.path.join("untracked").exists());
        assert!(!resolved.path.join(".git").exists());
        let mut new = StagedSources::new().unwrap();
        let updated = new
            .resolve(&holder.directory, ID, URL, &newer, &BTreeMap::new())
            .unwrap();
        assert_ne!(updated.hash, original_hash);
        assert_eq!(
            fs::read(updated.path.join(".cargo/config.toml")).unwrap(),
            b"# second tracked config\n"
        );
        let path = old.directory.clone();
        drop(old);
        assert!(!path.exists());
        assert!(repo.join("untracked").exists());
    }

    #[test]
    fn selection_rejects_branches_aliases_missing_objects_ambiguous_entries_and_wrong_origin() {
        let (holder, repo, rev) = fixture();
        for (url, revision) in [
            (URL, "HEAD"),
            (URL, &rev[..12]),
            ("https://elsewhere.invalid/native/fixture-mod.git", &rev),
            (
                "https://user:secret@example.org/native/fixture-mod.git",
                &rev,
            ),
            ("file:///tmp/fixture", &rev),
            (URL, "0000000000000000000000000000000000000000"),
        ] {
            let mut stage = StagedSources::new().unwrap();
            assert!(
                stage
                    .resolve(&holder.directory, ID, url, revision, &BTreeMap::new())
                    .is_err()
            );
        }
        let blob = checked_git(&repo, &["rev-parse", "HEAD:Cargo.toml"]);
        assert!(
            StagedSources::new()
                .unwrap()
                .resolve(&holder.directory, ID, URL, &blob, &BTreeMap::new())
                .is_err()
        );
        let spec = format!("path = \"somewhere\"\ngit = {URL:?}\nrev = {rev:?}\n");
        assert!(toml::from_str::<ModSpec>(&spec).is_err());
        assert!(
            manifest::resolve(
                &holder.directory,
                ID,
                &ModSpec::Git {
                    git: URL.into(),
                    rev
                },
                &BTreeMap::new()
            )
            .is_err()
        );
    }

    #[test]
    fn bounded_tree_reader_keeps_exact_normal_files_and_refuses_unsafe_trees() {
        let sha = "1".repeat(40);
        let row = |path: &str| format!("100644 blob {sha}\t{path}\0");
        let normal = format!("{}{}", row("src/lib.rs"), row(".cargo/config.toml"));
        assert_eq!(tree_files(normal.as_bytes(), 40).unwrap().len(), 2);
        for path in [
            "../outside",
            "/absolute",
            "AUX.txt",
            "CON .txt",
            ".git/config",
            "bad\\path",
            "x:stream",
            "path.",
            "dir//file",
            "target/artifact",
        ] {
            assert!(tree_files(row(path).as_bytes(), 40).is_err(), "{path}");
        }
        for bad in [
            format!("120000 blob {sha}\tlink\0"),
            format!("160000 commit {sha}\tsubmodule\0"),
            format!("{}{}", row("src/file"), row("SRC/File")),
            format!("{}{}", row("a"), row("a/b")),
            format!("{}{}", row("x"), row("x")),
        ] {
            assert!(tree_files(bad.as_bytes(), 40).is_err());
        }
        let too_many = (0..=MAX_FILES)
            .map(|i| row(&format!("file-{i}")))
            .collect::<String>();
        assert!(tree_files(too_many.as_bytes(), 40).is_err());
        assert!(tree_files(b"invalid truncated record", 40).is_err());
    }

    #[test]
    fn exact_git_byte_budget_is_checked_before_any_over_limit_file() {
        let (holder, _, rev) = fixture();
        let mut stage = StagedSources::new().unwrap();
        stage.remaining = 1;
        let error = stage
            .resolve(&holder.directory, ID, URL, &rev, &BTreeMap::new())
            .err()
            .unwrap();
        assert!(error.contains("byte budget"));
        assert!(!stage.directory.join(ID).join(".cargo/config.toml").exists());
    }
    #[test]
    fn rejected_git_selection_does_not_touch_existing_pack_outputs() {
        let (holder, _, _) = fixture();
        let root = &holder.directory;
        fs::create_dir_all(root.join("engine")).unwrap();
        fs::create_dir_all(root.join("scripts")).unwrap();
        fs::write(root.join("engine/Cargo.toml"), b"").unwrap();
        fs::write(root.join("scripts/mod-dependencies.json"), b"{}").unwrap();
        let output = root.join("target/packs/git-fixture/linux");
        fs::create_dir_all(output.join("mods")).unwrap();
        fs::write(output.join(".build-key"), b"old key").unwrap();
        fs::write(output.join("mods/fixture-mod.mmc"), b"old package").unwrap();
        fs::write(output.join("pack-git-fixture"), b"old server").unwrap();
        let pack_file = root.join("pack.toml");
        fs::write(
            &pack_file,
            format!(
                r#"
[pack]
id = "git-fixture"
name = "Git fixture"
version = "1"
[mods]
fixture-mod = {{ git = {URL:?}, rev = "HEAD" }}
[targets]
linux = "x86_64-unknown-linux-gnu"
"#
            ),
        )
        .unwrap();
        for source in [None, Some(root.clone())] {
            let err = crate::build::build(&crate::build::Options {
                pack_file: pack_file.clone(),
                targets: Vec::new(),
                profile: "release".into(),
                force: false,
                public_index: None,
                git_source_dir: source,
            })
            .unwrap_err();
            assert!(err.contains("Git") || err.contains("git-source-dir"));
            assert_eq!(fs::read(output.join(".build-key")).unwrap(), b"old key");
            assert_eq!(
                fs::read(output.join("mods/fixture-mod.mmc")).unwrap(),
                b"old package"
            );
            assert_eq!(
                fs::read(output.join("pack-git-fixture")).unwrap(),
                b"old server"
            );
        }
    }
}
