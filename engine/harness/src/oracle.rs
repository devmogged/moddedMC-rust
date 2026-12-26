use std::{
    collections::BTreeMap,
    fs::{self, File},
    path::{Path, PathBuf},
};

use serde::Deserialize;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Oracle {
    pub minecraft: String,
    pub java: Option<PathBuf>,
    pub args: Vec<String>,
    #[serde(default)]
    directories: BTreeMap<String, PathBuf>,
    #[serde(skip)]
    pub legacy_commands: bool,
}

impl Oracle {
    pub fn read(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
        let mut oracle: Self = serde_json::from_reader(file)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        oracle.legacy_commands = old_commands(&oracle.minecraft)?;
        if oracle.args.is_empty() {
            return Err("oracle needs Java launch arguments".into());
        }
        let base = path
            .parent()
            .ok_or("oracle descriptor has no parent directory")?;
        if let Some(java) = &mut oracle.java {
            *java = base.join(&*java);
            if !java.is_file() {
                return Err(format!("{} is not a Java executable file", java.display()));
            }
        }
        for (mount, directory) in &mut oracle.directories {
            if !matches!(mount.as_str(), "libraries" | "mods") {
                return Err(format!("unsupported oracle directory {mount}"));
            }
            *directory = base.join(&*directory);
            if !directory.is_dir() {
                return Err(format!("{} is not a directory", directory.display()));
            }
        }
        Ok(oracle)
    }

    pub fn mount(&self, dir: &Path) -> Result<(), String> {
        // Reject a scratch directory under *any* mount before writing the first
        // one. A run under mods/ would otherwise stage libraries/ there first.
        if !self.directories.is_empty() {
            let run = dir
                .canonicalize()
                .map_err(|e| format!("{}: {e}", dir.display()))?;
            for source in self.directories.values() {
                let path = source
                    .canonicalize()
                    .map_err(|e| format!("{}: {e}", source.display()))?;
                if run.starts_with(&path) {
                    return Err(format!(
                        "oracle run directory inside source {}",
                        source.display()
                    ));
                }
            }
        }
        for (name, source) in &self.directories {
            let target = dir.join(name);
            let staged = link_dir(source, &target);
            #[cfg(windows)]
            let staged =
                staged.or_else(|error| copy_oracle_if_unprivileged(source, &target, error));
            staged.map_err(|error| {
                format!(
                    "staging {} at {}: {error}",
                    source.display(),
                    target.display()
                )
            })?;
        }
        Ok(())
    }
}

fn old_commands(version: &str) -> Result<bool, String> {
    let parts = version
        .split('.')
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| format!("invalid Minecraft release {version}"))?;
    match parts.as_slice() {
        [1, 20, 3..=6] | [1, 21] | [1, 21, 0..=10] => Ok(true),
        [1, 21, patch] if *patch >= 11 => Ok(false),
        [major, _] | [major, _, _] if *major >= 26 => Ok(false),
        _ => Err(format!(
            "Minecraft {version} is unsupported for tick-exact oracles; the reference needs /tick"
        )),
    }
}

#[cfg(windows)]
use std::io;
#[cfg(windows)]
use std::os::windows::fs::{symlink_dir as link_dir, symlink_file as link_file};

#[cfg(unix)]
use std::os::unix::fs::{symlink as link_dir, symlink as link_file};

#[cfg(windows)]
const ERROR_PRIVILEGE_NOT_HELD: i32 = 1314;

// The Java launcher needs relative paths such as libraries/.../win_args.txt.
// On Windows without symlink privileges give it a private copy. Do not
// traverse junctions or copy back into the source through a nested run root.
#[cfg(windows)]
fn copy_oracle_if_unprivileged(source: &Path, target: &Path, error: io::Error) -> io::Result<()> {
    if error.raw_os_error() != Some(ERROR_PRIVILEGE_NOT_HELD) {
        return Err(error);
    }
    copy_oracle_tree(source, target)
}

#[cfg(windows)]
fn copy_oracle_tree(source: &Path, target: &Path) -> io::Result<()> {
    use std::os::windows::fs::MetadataExt;

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    let metadata = fs::symlink_metadata(source)?;
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "oracle contains a reparse point",
        ));
    }
    if metadata.is_file() {
        io::copy(&mut File::open(source)?, &mut File::create_new(target)?)?;
    } else if metadata.is_dir() {
        fs::create_dir(target)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_oracle_tree(&entry.path(), &target.join(entry.file_name()))?;
        }
    } else {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(())
}

#[cfg(windows)]
fn copy_subject_mod_if_unprivileged(
    source: &Path,
    output: &Path,
    error: io::Error,
) -> io::Result<()> {
    if error.raw_os_error() != Some(ERROR_PRIVILEGE_NOT_HELD)
        || !fs::symlink_metadata(source)?.is_file()
    {
        return Err(error);
    }

    let mut source = File::open(source)?;
    let parent = output.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut copy = tempfile::NamedTempFile::new_in(parent)?;
    io::copy(&mut source, copy.as_file_mut())?;
    copy.persist_noclobber(output)?;
    Ok(())
}

pub fn verify_empty_subject_mods(source: &Path) -> Result<(), String> {
    for path in source.ancestors() {
        if fs::symlink_metadata(path)
            .map_err(|error| error.to_string())?
            .file_type()
            .is_symlink()
        {
            return Err(format!("linked empty stock kit directory: {}", path.display()));
        }
    }
    let metadata = fs::symlink_metadata(source).map_err(|error| error.to_string())?;
    if !metadata.is_dir()
        || fs::read_dir(source)
            .map_err(|error| error.to_string())?
            .next()
            .is_some()
    {
        return Err(format!(
            "empty stock kit must be a real empty directory: {}",
            source.display()
        ));
    }
    Ok(())
}

pub fn stage_subject_mods(source: &Path, dir: &Path, empty_kit: bool) -> Result<(), String> {
    let target = dir.join("mods");
    if empty_kit {
        verify_empty_subject_mods(source)?;
        fs::create_dir(&target).map_err(|error| error.to_string())?;
        return verify_empty_subject_mods(source);
    }
    fs::create_dir(&target).map_err(|error| error.to_string())?;
    let mut count = 0;
    for entry in fs::read_dir(source).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry.file_name();
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "mmc") && path.is_file() {
            let output = target.join(name);
            let staged = link_file(&path, &output);
            #[cfg(windows)]
            let staged =
                staged.or_else(|error| copy_subject_mod_if_unprivileged(&path, &output, error));
            staged.map_err(|error| format!("linking {}: {error}", path.display()))?;
            count += 1;
        }
    }
    if count == 0 {
        return Err(format!("no .mmc packs in {}", source.display()));
    }
    Ok(())
}

pub fn resource_id(id: &str) -> bool {
    let key_byte =
        |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.' | b'-');
    id.split_once(':').is_some_and(|(namespace, path)| {
        !namespace.is_empty()
            && !path.is_empty()
            && namespace.bytes().all(key_byte)
            && path.bytes().all(|b| key_byte(b) || b == b'/')
    })
}

pub fn rewrite(text: &str, ids: &BTreeMap<String, String>, to_reference: bool) -> String {
    let token = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-' | '/' | ':');
    let mut out = String::with_capacity(text.len());
    for part in text.split_inclusive(|ch| !token(ch)) {
        let delimiter_len = part
            .chars()
            .next_back()
            .filter(|&ch| !token(ch))
            .map_or(0, char::len_utf8);
        let (word, delimiter) = part.split_at(part.len() - delimiter_len);
        let replacement = if to_reference {
            ids.get(word)
        } else {
            ids.iter()
                .find(|(_, reference)| *reference == word)
                .map(|(subject, _)| subject)
        };
        out.push_str(replacement.map_or(word, String::as_str));
        out.push_str(delimiter);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_empty_stock_kit_stages_only_an_empty_directory()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let root_path = root.path().canonicalize()?;
        let source = root_path.join("kit");
        fs::create_dir(&source)?;
        let legacy = root_path.join("legacy");
        fs::create_dir(&legacy)?;
        assert!(stage_subject_mods(&source, &legacy, false).is_err());
        let explicit = root_path.join("explicit");
        fs::create_dir(&explicit)?;
        stage_subject_mods(&source, &explicit, true)?;
        assert!(fs::read_dir(explicit.join("mods"))?.next().is_none());
        let blocked = root_path.join("blocked");
        fs::create_dir(&blocked)?;
        for leaf in ["extra.txt", "extra.mmc", "extra.MMC"] {
            fs::write(source.join(leaf), b"unexpected")?;
            assert!(stage_subject_mods(&source, &blocked, true).is_err());
            assert!(!blocked.join("mods").exists());
            fs::remove_file(source.join(leaf))?;
        }
        #[cfg(unix)]
        {
            let linked_source = root_path.join("linked-source");
            let linked_parent = root_path.join("linked-parent");
            std::os::unix::fs::symlink(&source, &linked_source)?;
            std::os::unix::fs::symlink(&root_path, &linked_parent)?;
            for path in [linked_source, linked_parent.join("kit")] {
                assert!(stage_subject_mods(&path, &blocked, true).is_err());
                assert!(!blocked.join("mods").exists());
            }
        }
        Ok(())
    }

    #[test]
    fn reject_nested_runs_before_staging_either_source() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let descriptor = root.path().join("oracle.json");
        let libraries = root.path().join("libraries");
        let mods = root.path().join("mods");
        fs::create_dir(&libraries)?;
        fs::create_dir(&mods)?;
        fs::write(libraries.join("fixture"), b"original")?;
        fs::write(
            &descriptor,
            r#"{"minecraft":"1.21.1","args":["-version"],"directories":{"libraries":"libraries","mods":"mods"}}"#,
        )?;
        let oracle = Oracle::read(&descriptor)?;
        for parent in [&mods, &libraries] {
            let run = parent.join("run");
            fs::create_dir(&run)?;
            let result = oracle.mount(&run);
            assert!(
                result.is_err_and(|error| error.contains("oracle run directory inside source"))
            );
            assert!(fs::read_dir(run)?.next().is_none());
        }
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn private_oracle_copy_preserves_layout_and_source() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let source = root.path().join("libraries");
        let target = root.path().join("staged");
        fs::create_dir_all(source.join("net/example"))?;
        fs::create_dir(source.join("empty"))?;
        let file = "net/example/win_args.txt";
        fs::write(source.join(file), b"original")?;
        let denied = || io::Error::from_raw_os_error(ERROR_PRIVILEGE_NOT_HELD);
        copy_oracle_if_unprivileged(&source, &target, denied())?;
        assert!(target.join("empty").is_dir());
        assert_eq!(fs::read(target.join(file))?, b"original");
        fs::write(target.join(file), b"private")?;
        assert_eq!(fs::read(source.join(file))?, b"original");
        assert!(copy_oracle_if_unprivileged(&source, &target, denied()).is_err());
        assert_eq!(fs::read(target.join(file))?, b"private");
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn unrelated_errors_do_not_create_targets() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let source = root.path().join("mods");
        fs::create_dir(&source)?;
        let target = root.path().join("target");
        let error = io::Error::from_raw_os_error(5);
        let result = copy_oracle_if_unprivileged(&source, &target, error);
        assert_eq!(result.err().and_then(|e| e.raw_os_error()), Some(5));
        assert!(!target.exists());
        Ok(())
    }
}
