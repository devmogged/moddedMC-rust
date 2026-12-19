//! The mods a world was last opened with, so a server never opens it without one of them.
//! Opening a world without a mod would load its chunks with that mod's content unknown.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;

const WORLD_MODS: &str = "moddedmc/mods.txt";

fn read(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error),
    }
}

/// Refuses a world last opened with a mod that is not loaded now. Writes nothing.
pub fn check(world: &Path, loaded: &HashSet<String>) -> io::Result<()> {
    let path = world.join(WORLD_MODS);
    let saved = read(&path)?;
    let mut missing: Vec<&str> = saved
        .lines()
        .map(str::trim)
        .filter(|id| !id.is_empty() && !loaded.contains(*id))
        .collect();
    if !missing.is_empty() {
        missing.sort_unstable();
        missing.dedup();
        return Err(io::Error::other(format!(
            "the world was saved with mods that did not load: {}. Put them back in mods/ (docs/PACKS.md explains removing a mod)",
            missing.join(", ")
        )));
    }
    Ok(())
}

/// Records the loaded mods once every startup check has passed.
pub fn record(world: &Path, loaded: &HashSet<String>) -> io::Result<()> {
    let path = world.join(WORLD_MODS);
    let saved = read(&path)?;
    let mut ids: Vec<&str> = loaded.iter().map(String::as_str).collect();
    ids.sort_unstable();
    let text = ids.iter().fold(String::new(), |mut text, id| {
        text.push_str(id);
        text.push('\n');
        text
    });
    if text == saved {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("txt.tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mods(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    #[test]
    fn refuses_a_world_missing_a_recorded_mod_and_keeps_the_record() -> io::Result<()> {
        let world = tempfile::tempdir()?;
        let saved = world.path().join(WORLD_MODS);
        record(world.path(), &mods(&["create", "jei"]))?;
        let refused = check(world.path(), &mods(&["jei"]));
        assert!(refused.is_err_and(|error| error.to_string().contains("did not load: create.")));
        assert_eq!(fs::read_to_string(&saved)?, "create\njei\n");
        // Adding a mod is fine and joins the record.
        check(world.path(), &mods(&["create", "jei", "quark"]))?;
        record(world.path(), &mods(&["create", "jei", "quark"]))?;
        assert_eq!(fs::read_to_string(&saved)?, "create\njei\nquark\n");
        Ok(())
    }
}
