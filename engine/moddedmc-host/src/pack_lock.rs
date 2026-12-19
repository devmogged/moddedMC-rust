//! A locked pack (a `pack.lock` beside `mods/`, written by `moddedmc-pack`) refuses to open its
//! world when a required package did not load or differs from the build, or when the world saved
//! a block, item or fluid that no loaded mod provides. Loose `mods/` folders are not checked.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;

use rayon::prelude::*;
use sha2::{Digest, Sha256};

pub const LOCK_FILE: &str = "pack.lock";
/// Saved names the operator chose to drop, one per line, in the world folder.
pub const REMOVED_IDS: &str = "moddedmc/removed-ids.txt";

#[derive(Debug, Default, PartialEq, Eq)]
struct Package {
    id: String,
    file: String,
    sha256: String,
    required: bool,
}

/// The `[[package]]` entries of a lock. Older locks have none, so nothing is checked.
fn packages(lock: &str) -> Vec<Package> {
    let mut out = Vec::new();
    let mut current: Option<Package> = None;
    for line in lock.lines().map(str::trim) {
        if line.starts_with('[') {
            out.extend(current.take());
            if line == "[[package]]" {
                current = Some(Package {
                    required: true,
                    ..Package::default()
                });
            }
            continue;
        }
        let Some(package) = current.as_mut() else {
            continue;
        };
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"').to_owned();
        match key.trim() {
            "id" => package.id = value,
            "file" => package.file = value,
            "sha256" => package.sha256 = value,
            "required" => package.required = value != "false",
            _ => {}
        }
    }
    out.extend(current);
    out
}

/// Checks that every required package in `root`'s lock loaded and matches its built digest.
/// Returns whether the server runs a locked pack.
pub fn check_packages(root: &Path, loaded: &HashSet<String>) -> io::Result<bool> {
    let lock = match fs::read_to_string(root.join(LOCK_FILE)) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let mut problems: Vec<String> = packages(&lock)
        .par_iter()
        .filter(|package| package.required)
        .filter_map(|package| {
            if !loaded.contains(&package.id) {
                return Some(format!("{} did not load", package.id));
            }
            let digest = fs::read(root.join(&package.file))
                .map_or_else(|_| String::new(), |bytes| hex(&Sha256::digest(bytes)));
            (!digest.eq_ignore_ascii_case(&package.sha256))
                .then(|| format!("{} differs from the pack build", package.file))
        })
        .collect();
    if problems.is_empty() {
        return Ok(true);
    }
    problems.sort_unstable();
    Err(io::Error::other(format!(
        "{LOCK_FILE}: required packages are missing or changed: {}. Reinstall the pack build",
        problems.join(", ")
    )))
}

/// Refuses a world that saved a modded name no loaded mod provides, unless the operator listed
/// it in the world's `moddedmc/removed-ids.txt`.
pub fn check_saved_names<'a>(
    world: &Path,
    saved: impl Iterator<Item = &'a str>,
    live: &HashSet<&str>,
) -> io::Result<()> {
    let removed = match fs::read_to_string(world.join(REMOVED_IDS)) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    let removed: HashSet<&str> = removed.lines().map(str::trim).collect();
    let mut missing: Vec<&str> = saved
        .filter(|name| {
            !name.starts_with("minecraft:") && !live.contains(name) && !removed.contains(name)
        })
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    missing.sort_unstable();
    missing.dedup();
    let shown = missing.len().min(10);
    Err(io::Error::other(format!(
        "the world saved {} names no loaded mod provides: {}{}. See docs/PACKS.md",
        missing.len(),
        missing[..shown].join(", "),
        if missing.len() > shown { ", ..." } else { "" }
    )))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write;

    fn ids(names: &[&str]) -> HashSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn locked_pack(mods: &[(&str, &[u8], bool)]) -> io::Result<tempfile::TempDir> {
        let root = tempfile::tempdir()?;
        fs::create_dir(root.path().join("mods"))?;
        let mut lock = "[pack]\nid = \"test\"\n\n[[mod]]\nid = \"a\"\n".to_owned();
        for (id, bytes, required) in mods {
            fs::write(root.path().join(format!("mods/{id}.mmc")), bytes)?;
            let _ = write!(
                lock,
                "\n[[package]]\nid = {id:?}\nfile = \"mods/{id}.mmc\"\nsha256 = {:?}\nrequired = {required}\n",
                hex(&Sha256::digest(bytes))
            );
        }
        fs::write(root.path().join(LOCK_FILE), lock)?;
        Ok(root)
    }

    #[test]
    fn loose_mods_folders_are_not_checked() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        assert!(!check_packages(root.path(), &ids(&[]))?);
        Ok(())
    }

    #[test]
    fn locked_pack_needs_every_required_package_loaded_and_unchanged() -> io::Result<()> {
        let root = locked_pack(&[("a", b"one", true), ("b", b"two", true), ("c", b"x", false)])?;
        assert!(check_packages(root.path(), &ids(&["a", "b"]))?);

        let missing = check_packages(root.path(), &ids(&["a"]));
        assert!(missing.is_err_and(|e| e.to_string().contains("b did not load")));

        fs::write(root.path().join("mods/a.mmc"), b"changed")?;
        let changed = check_packages(root.path(), &ids(&["a", "b"]));
        assert!(changed.is_err_and(|e| e.to_string().contains("mods/a.mmc differs")));
        Ok(())
    }

    #[test]
    fn saved_names_need_a_provider_or_an_explicit_removal() -> io::Result<()> {
        let world = tempfile::tempdir()?;
        let saved = ["minecraft:stone", "a:ore", "b:gem"];
        let live: HashSet<&str> = std::iter::once("a:ore").collect();
        let refused = check_saved_names(world.path(), saved.into_iter(), &live);
        assert!(refused.is_err_and(|e| {
            e.to_string()
                .contains("1 names no loaded mod provides: b:gem")
        }));

        fs::create_dir_all(world.path().join("moddedmc"))?;
        fs::write(world.path().join(REMOVED_IDS), "b:gem\n")?;
        check_saved_names(world.path(), saved.into_iter(), &live)
    }
}
