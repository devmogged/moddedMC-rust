//! Explicit, offline selection of a trusted, staged Git checkout by commit object.
//!
//! We do not fetch, check out, apply attributes/filters, or build the caller's mutable
//! worktree. The selected ordinary Git blobs are copied into build-owned scratch space.

use std::{
    collections::BTreeSet,
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

use sha2::{Digest, Sha256};

use crate::manifest::{self, ModDependencies, Resolved};

const MAX_FILES: usize = 4_096;
const MAX_TREE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_TREE_ENTRIES: usize = 8_192;
const MAX_TREE_DEPTH: usize = 64;
const MAX_COMMIT_BYTES: u64 = 1024 * 1024;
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
        let builder = fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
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
        )
        .map_err(|e| format!("{id}: staged Git origin lookup: {e}"))?;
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
        )
        .map_err(|e| format!("{id}: staged Git commit lookup: {e}"))?;
        if text_line(&commit) != Some(rev.as_bytes()) {
            return Err(format!(
                "{id}: Git revision is not the selected commit object"
            ));
        }
        let mut batch = GitBatch::new(&git_dir)?;
        let files = collect_files(&mut batch, rev)?;
        if !files.iter().any(|file| file.path == "Cargo.toml")
            || !files.iter().any(|file| file.path == "Cargo.lock")
        {
            return Err(format!(
                "{id}: a Git mod requires root Cargo.toml and committed Cargo.lock"
            ));
        }
        let directory = self.directory.join(id);
        fs::create_dir(&directory).map_err(|e| format!("{id}: can't stage Git source: {e}"))?;
        let hash = materialize(&mut batch, &directory, &files, &mut self.remaining)?;
        batch.finish()?;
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

fn strip_git_environment(
    command: &mut Command,
    names: impl IntoIterator<Item = std::ffi::OsString>,
) {
    for name in names {
        // Windows environment names are case-insensitive but preserve their
        // spelling when enumerated. Match the ASCII prefix independently of
        // spelling and remove the original OS string, including on Unix.
        if name
            .as_encoded_bytes()
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"GIT_"))
        {
            command.env_remove(name);
        }
    }
}

fn command(git_dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    // Never allow an ambient worktree, config override, replacement object or partial-clone
    // lazy fetch to redirect the immutable local object selection.
    strip_git_environment(&mut command, std::env::vars_os().map(|(name, _)| name));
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
        ]);
    // Avoid passing Rust's canonicalized extended-length Windows path through
    // Git's --git-dir parser. The child starts in the already validated directory,
    // using an explicit relative Git directory rather than ambient discovery.
    #[cfg(windows)]
    command.current_dir(git_dir).arg("--git-dir=.");
    // Preserve the original launch context on other platforms.
    #[cfg(not(windows))]
    command.arg("--git-dir").arg(git_dir);
    command.args(args).stderr(Stdio::null());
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
        && !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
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

// Rehash unfiltered raw commit, tree and blob objects, rather than trusting the
// filename in a locally corrupted object database or a derived checkout listing.
fn verify_object(id: &str, kind: &str, bytes: &[u8]) -> Result<(), String> {
    let header = format!("{kind} {}\0", bytes.len());
    let actual = if id.len() == 40 {
        let mut hash = <sha1::Sha1 as sha1::Digest>::new();
        sha1::Digest::update(&mut hash, header.as_bytes());
        sha1::Digest::update(&mut hash, bytes);
        manifest::hex(&sha1::Digest::finalize(hash))
    } else {
        let mut hash = Sha256::new();
        hash.update(header.as_bytes());
        hash.update(bytes);
        manifest::hex(&hash.finalize())
    };
    if actual != id {
        return Err(format!(
            "selected Git {kind} object digest does not match its ID"
        ));
    }
    Ok(())
}

struct GitBatch {
    child: GitChild,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl GitBatch {
    fn new(git_dir: &Path) -> Result<Self, String> {
        let mut child = GitChild(
            command(git_dir, &["cat-file", "--batch"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .map_err(|e| format!("can't read Git objects: {e}"))?,
        );
        let input = child.0.stdin.take().ok_or("missing Git input")?;
        let output = BufReader::new(child.0.stdout.take().ok_or("missing Git output")?);
        Ok(Self {
            child,
            input,
            output,
        })
    }

    fn object(&mut self, id: &str, kind: &str, maximum: u64) -> Result<Vec<u8>, String> {
        writeln!(self.input, "{id}").map_err(|e| e.to_string())?;
        let mut header = String::new();
        self.output
            .by_ref()
            .take(192)
            .read_line(&mut header)
            .map_err(|e| e.to_string())?;
        let mut fields = header
            .strip_suffix('\n')
            .ok_or("truncated Git object header")?
            .split(' ');
        if fields.next() != Some(id) || fields.next() != Some(kind) {
            return Err(format!(
                "selected Git {kind} object is missing or has the wrong type"
            ));
        }
        let size: u64 = fields
            .next()
            .ok_or("missing Git object size")?
            .parse()
            .map_err(|_| "invalid Git object size")?;
        if fields.next().is_some() || size > maximum {
            return Err("selected Git sources exceed the supported byte budget".into());
        }
        let mut bytes = vec![0; usize::try_from(size).map_err(|_| "Git object is too large")?];
        self.output
            .read_exact(&mut bytes)
            .map_err(|e| e.to_string())?;
        let mut delimiter = [0_u8];
        self.output
            .read_exact(&mut delimiter)
            .map_err(|e| e.to_string())?;
        if delimiter != *b"\n" {
            return Err("invalid Git object boundary".into());
        }
        verify_object(id, kind, &bytes)?;
        Ok(bytes)
    }

    fn finish(mut self) -> Result<(), String> {
        drop(self.input);
        if !self.child.0.wait().map_err(|e| e.to_string())?.success() {
            return Err("reading the selected Git sources failed".into());
        }
        Ok(())
    }
}

struct TreeEntry {
    name: String,
    object: String,
    directory: bool,
    executable: bool,
}

// A raw Git tree stores mode, SP, one filename, NUL and the binary object ID.
fn tree_entries(mut bytes: &[u8], object_bytes: usize) -> Result<Vec<TreeEntry>, String> {
    let mut entries = Vec::new();
    let mut names = BTreeSet::new();
    while !bytes.is_empty() {
        if entries.len() == MAX_TREE_ENTRIES {
            return Err("Git source exceeds the supported tree entry count".into());
        }
        let mode_end = bytes
            .iter()
            .position(|&b| b == b' ')
            .ok_or("invalid Git tree mode")?;
        let mode = &bytes[..mode_end];
        if !matches!(mode, b"40000" | b"100644" | b"100755") {
            return Err("Git sources cannot contain symlinks, submodules or special files".into());
        }
        bytes = &bytes[mode_end + 1..];
        let name_end = bytes
            .iter()
            .position(|&b| b == 0)
            .ok_or("truncated Git tree name")?;
        let name =
            std::str::from_utf8(&bytes[..name_end]).map_err(|_| "non-UTF-8 Git tree path")?;
        if !safe_component(name) || name.contains('/') || !names.insert(name.to_ascii_lowercase()) {
            return Err(format!("unsafe or colliding Git source path: {name:?}"));
        }
        bytes = &bytes[name_end + 1..];
        let object = bytes
            .get(..object_bytes)
            .ok_or("truncated Git tree object ID")?;
        entries.push(TreeEntry {
            name: name.to_owned(),
            object: manifest::hex(object),
            directory: mode == b"40000",
            executable: mode == b"100755",
        });
        bytes = &bytes[object_bytes..];
    }
    Ok(entries)
}

fn collect_files(batch: &mut GitBatch, rev: &str) -> Result<Vec<SourceFile>, String> {
    let commit = batch.object(rev, "commit", MAX_COMMIT_BYTES)?;
    let tree = commit
        .split(|&b| b == b'\n')
        .next()
        .and_then(|line| line.strip_prefix(b"tree "))
        .and_then(|id| std::str::from_utf8(id).ok())
        .filter(|id| id.len() == rev.len() && object_id(id))
        .ok_or("Git commit lacks a valid root tree ID")?;
    let mut trees = vec![(String::new(), tree.to_owned(), 0)];
    let (mut remaining, mut count) = (MAX_TREE_BYTES, 0);
    let mut files = Vec::new();
    while let Some((prefix, object, depth)) = trees.pop() {
        if depth > MAX_TREE_DEPTH {
            return Err("Git source exceeds supported tree depth".into());
        }
        let raw = batch.object(&object, "tree", remaining)?;
        remaining -= raw.len() as u64;
        for entry in tree_entries(&raw, rev.len() / 2)? {
            count += 1;
            if count > MAX_TREE_ENTRIES {
                return Err("Git source exceeds the supported tree entry count".into());
            }
            let path = if prefix.is_empty() {
                entry.name
            } else {
                format!("{prefix}/{}", entry.name)
            };
            if path.len() > 480 {
                return Err(format!("Git source path too long: {path:?}"));
            }
            if entry.directory {
                trees.push((path, entry.object, depth + 1));
            } else {
                if files.len() == MAX_FILES {
                    return Err("Git source exceeds the supported file count".into());
                }
                files.push(SourceFile {
                    path,
                    object: entry.object,
                    executable: entry.executable,
                });
            }
        }
    }
    files.sort_unstable_by(|left, right| left.path.cmp(&right.path));
    Ok(files)
}

fn materialize(
    batch: &mut GitBatch,
    directory: &Path,
    files: &[SourceFile],
    remaining: &mut u64,
) -> Result<String, String> {
    let mut hash = Sha256::new();
    for file in files {
        let bytes = batch.object(&file.object, "blob", MAX_BLOB_BYTES.min(*remaining))?;
        let size = bytes.len() as u64;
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
        hash.update(&bytes);
        target.write_all(&bytes).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        if file.executable {
            use std::os::unix::fs::PermissionsExt;
            target
                .set_permissions(fs::Permissions::from_mode(0o755))
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(manifest::hex(&hash.finalize()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::manifest::{Kind, ModSpec};
    use std::collections::BTreeMap;

    pub(crate) const ID: &str = "fixture-mod";
    pub(crate) const URL: &str = "https://example.org/native/fixture-mod.git";
    const MANIFEST: &[u8] = b"[package]\nname = \"fixture-mod\"\nversion = \"1.2.3\"\nedition = \"2024\"\n[lib]\ncrate-type = [\"cdylib\"]\n";
    const LOCK: &[u8] =
        b"version = 4\n\n[[package]]\nname = \"fixture-mod\"\nversion = \"1.2.3\"\n";

    #[test]
    fn git_environment_removes_prefix_case_insensitively_without_mutating_parent() {
        let mut child = Command::new("git");
        strip_git_environment(
            &mut child,
            [
                "GIT_DIR",
                "gIt_Work_Tree",
                "git_object_directory",
                "Git_Alternate_Object_Directories",
                "gIt_Config_Count",
                "GITHUB_TOKEN",
                "PATH",
            ]
            .map(std::ffi::OsString::from),
        );
        // Inspect only the child command builder's explicit removals. Do not
        // set parent environment variables or run any Git operation.
        let removed: BTreeSet<_> = child
            .get_envs()
            .map(|(key, value)| {
                assert!(value.is_none());
                key.to_string_lossy().to_ascii_uppercase()
            })
            .collect();
        assert_eq!(
            removed,
            BTreeSet::from([
                "GIT_DIR".to_owned(),
                "GIT_WORK_TREE".to_owned(),
                "GIT_OBJECT_DIRECTORY".to_owned(),
                "GIT_ALTERNATE_OBJECT_DIRECTORIES".to_owned(),
                "GIT_CONFIG_COUNT".to_owned(),
            ])
        );
    }

    fn checked_git(repo: &Path, args: &[&str]) -> String {
        let mut command = Command::new("git");
        strip_git_environment(&mut command, std::env::vars_os().map(|(name, _)| name));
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
        fn row(mode: &str, name: &str) -> Vec<u8> {
            let mut raw = format!("{mode} {name}\0").into_bytes();
            raw.extend([1; 20]);
            raw
        }
        let normal = [row("40000", "src"), row("100644", ".gitignore")].concat();
        assert_eq!(tree_entries(&normal, 20).unwrap().len(), 2);
        for name in [
            "../outside",
            "/absolute",
            "AUX.txt",
            "CON .txt",
            "CONIN$",
            "CONOUT$.txt",
            ".git",
            "bad\\path",
            "x:stream",
            "path.",
            "dir/file",
            "target",
        ] {
            assert!(tree_entries(&row("100644", name), 20).is_err(), "{name}");
        }
        for bad in [
            row("120000", "link"),
            row("160000", "submodule"),
            [row("40000", "src"), row("100644", "SRC")].concat(),
            [row("100644", "x"), row("100644", "x")].concat(),
        ] {
            assert!(tree_entries(&bad, 20).is_err());
        }
        let too_many = (0..=MAX_TREE_ENTRIES)
            .flat_map(|i| row("100644", &format!("file-{i}")))
            .collect::<Vec<_>>();
        assert!(tree_entries(&too_many, 20).is_err());
        assert!(tree_entries(b"100644 truncated\0", 20).is_err());
    }

    #[test]
    fn independently_rejects_corrupt_selected_git_objects() {
        // Git's empty blob digest is independent of the filename or checkout.
        assert!(verify_object("e69de29bb2d1d6434b8b29ae775ad8c2e48c5391", "blob", b"").is_ok());
        assert!(
            verify_object(
                "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391",
                "blob",
                b"different bytes"
            )
            .is_err()
        );
        let (holder, repo, rev) = fixture();
        let object = checked_git(&repo, &["rev-parse", "HEAD:src/lib.rs"]);
        fs::write(repo.join("replacement.bin"), b"not the committed source").unwrap();
        let wrong = checked_git(&repo, &["hash-object", "-w", "replacement.bin"]);
        let loose = |id: &str| repo.join(".git/objects").join(&id[..2]).join(&id[2..]);
        fs::remove_file(loose(&object)).unwrap();
        fs::copy(loose(&wrong), loose(&object)).unwrap();
        assert!(
            StagedSources::new()
                .unwrap()
                .resolve(&holder.directory, ID, URL, &rev, &BTreeMap::new())
                .is_err()
        );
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
        fs::create_dir_all(root.join("api")).unwrap();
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
        for (source, expected) in [
            (
                None,
                "fixture-mod: stage the exact Git checkout and supply --git-source-dir",
            ),
            (
                Some(root.clone()),
                "fixture-mod: Git sources require a safe mod ID, a credential-free HTTPS origin, and a full lowercase commit SHA",
            ),
        ] {
            let err = crate::build::build(&crate::build::Options {
                pack_file: pack_file.clone(),
                targets: Vec::new(),
                profile: "release".into(),
                force: false,
                public_index: None,
                git_source_dir: source,
            })
            .unwrap_err();
            assert_eq!(err, expected);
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
