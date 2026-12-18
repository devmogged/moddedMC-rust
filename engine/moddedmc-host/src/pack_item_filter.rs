//! Startup exclusions for one mod's extracted datapack. The original package
//! remains immutable so removing a config exclusion restores its resources.
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    ffi::OsStr,
    fmt::Write as _,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use pumpkin_core::data::datapack::DatapackArchive;
use rayon::prelude::*;
use serde_json::Value;
use sha2::{Digest, Sha256};

const COMPLETE: &str = ".filtered-v1";
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

fn list_files(root: &Path, dir: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            list_files(root, &entry.path(), files)?;
        } else if kind.is_file() {
            files.push(
                entry
                    .path()
                    .strip_prefix(root)
                    .map_err(io::Error::other)?
                    .to_owned(),
            );
        }
    }
    Ok(())
}

fn resource_path(relative: &Path) -> String {
    relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn item_tag(path: &str) -> Option<String> {
    let (namespace, rest) = path.strip_prefix("data/")?.split_once('/')?;
    let tag = rest.strip_prefix("tags/item/")?.strip_suffix(".json")?;
    Some(format!("{namespace}:{tag}"))
}

fn is_kind(path: &str, kind: &str) -> bool {
    path.strip_prefix("data/")
        .and_then(|path| path.split_once('/'))
        .and_then(|(_, path)| path.split_once('/'))
        .is_some_and(|(category, name)| {
            // Minecraft resource paths have lowercase extensions.
            category == kind && Path::new(name).extension() == Some(OsStr::new("json"))
        })
}

fn filter_tag(value: &mut Value, disabled: &BTreeSet<String>) -> bool {
    let Some(values) = value.get_mut("values").and_then(Value::as_array_mut) else {
        return false;
    };
    let before = values.len();
    values.retain(|entry| {
        entry
            .as_str()
            .or_else(|| entry.get("id").and_then(Value::as_str))
            .is_none_or(|id| !disabled.contains(id))
    });
    before != 0 && values.is_empty()
}

fn references_disabled(
    value: &Value,
    disabled: &BTreeSet<String>,
    empty_tags: &BTreeSet<String>,
) -> bool {
    match value {
        Value::String(text) => text
            .strip_prefix('#')
            .map_or_else(|| disabled.contains(text), |tag| empty_tags.contains(tag)),
        Value::Array(values) => values
            .iter()
            .any(|value| references_disabled(value, disabled, empty_tags)),
        Value::Object(fields) => fields.iter().any(|(key, value)| match key.as_str() {
            "group" => false,
            "tag" => value.as_str().is_some_and(|tag| empty_tags.contains(tag)),
            _ => references_disabled(value, disabled, empty_tags),
        }),
        _ => false,
    }
}

fn filter_loot_entries(entries: &mut [Value], disabled: &BTreeSet<String>) {
    for entry in entries {
        let Some(object) = entry.as_object_mut() else {
            continue;
        };
        if matches!(
            object.get("type").and_then(Value::as_str),
            Some("minecraft:item" | "item")
        ) && object
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| disabled.contains(name))
        {
            // Preserve the original RNG choice and probability of sibling items.
            object.retain(|key, _| matches!(key.as_str(), "weight" | "quality" | "conditions"));
            object.insert(
                "type".to_owned(),
                Value::String("minecraft:empty".to_owned()),
            );
        } else if let Some(children) = object.get_mut("children").and_then(Value::as_array_mut) {
            filter_loot_entries(children, disabled);
        }
    }
}

fn filter_loot(value: &mut Value, disabled: &BTreeSet<String>) {
    if let Some(pools) = value.get_mut("pools").and_then(Value::as_array_mut) {
        for pool in pools {
            if let Some(entries) = pool.get_mut("entries").and_then(Value::as_array_mut) {
                filter_loot_entries(entries, disabled);
            }
        }
    }
}

fn write_file(root: &Path, relative: &Path, bytes: &[u8]) -> io::Result<()> {
    let target = root.join(relative);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(target, bytes)
}

fn read_json(source: &Path, relative: &Path) -> io::Result<(Vec<u8>, Option<Value>)> {
    let file = source.join(relative);
    if fs::metadata(&file)?.len() > moddedmc_api::abi::MAX_RESOURCE_BYTES as u64 {
        return Err(io::Error::other(format!(
            "oversized filtered resource {}",
            relative.display()
        )));
    }
    let bytes = fs::read(file)?;
    // Let Pumpkin report malformed resources as it normally would.
    let json = serde_json::from_slice(&bytes).ok();
    Ok((bytes, json))
}

fn write_pack(
    source: &Path,
    destination: &Path,
    disabled: &BTreeSet<String>,
    excluded_files: &BTreeSet<String>,
) -> io::Result<()> {
    let mut paths = Vec::new();
    let data = source.join("data");
    if data.is_dir() {
        list_files(source, &data, &mut paths)?;
    }
    if !excluded_files.is_empty() {
        paths.retain(|path| !excluded_files.contains(&resource_path(path)));
    }
    if source.join("pack.mcmeta").is_file() {
        paths.push("pack.mcmeta".into());
    }
    paths.sort();

    // First filter item tags so recipes referencing one emptied by the config
    // can be omitted too. Only infer emptiness in the excluded item's namespace;
    // conventional and vanilla tags may have additional members in other packs.
    let namespaces: BTreeSet<_> = disabled
        .iter()
        .filter_map(|id| id.split_once(':').map(|(ns, _)| ns))
        .collect();
    let mut empty_tags = BTreeSet::new();
    for relative in &paths {
        let path = resource_path(relative);
        let Some(tag) = item_tag(&path) else {
            continue;
        };
        let (bytes, json) = read_json(source, relative)?;
        if let Some(mut value) = json {
            if filter_tag(&mut value, disabled)
                && tag
                    .split_once(':')
                    .is_some_and(|(ns, _)| namespaces.contains(ns))
            {
                empty_tags.insert(tag);
            }
            write_file(
                destination,
                relative,
                &serde_json::to_vec(&value).map_err(io::Error::other)?,
            )?;
        } else {
            write_file(destination, relative, &bytes)?;
        }
    }
    // Every other file depends only on the finished tag filter, and a large pack has thousands,
    // so they are written in parallel.
    paths.par_iter().try_for_each(|relative| {
        let path = resource_path(relative);
        if item_tag(&path).is_some() {
            return Ok(());
        }
        if is_kind(&path, "recipe") || is_kind(&path, "loot_table") {
            let (bytes, json) = read_json(source, relative)?;
            if let Some(mut value) = json {
                if is_kind(&path, "recipe") && references_disabled(&value, disabled, &empty_tags) {
                    return Ok(());
                }
                if is_kind(&path, "loot_table") {
                    filter_loot(&mut value, disabled);
                    return write_file(
                        destination,
                        relative,
                        &serde_json::to_vec(&value).map_err(io::Error::other)?,
                    );
                }
            }
            write_file(destination, relative, &bytes)
        } else {
            let target = destination.join(relative);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(source.join(relative), target).map(drop)
        }
    })?;
    fs::write(destination.join(COMPLETE), "")
}

/// Content-address the generated pack by original package identity and sorted
/// exclusions. Never edit the extraction cache or the mod's assets.
pub fn materialize(
    source: &Path,
    disabled: &BTreeSet<String>,
    excluded_files: &BTreeSet<String>,
) -> io::Result<PathBuf> {
    if disabled.is_empty() && excluded_files.is_empty() {
        return Ok(source.to_owned());
    }
    let mut hash = Sha256::new();
    for id in disabled {
        hash.update(id.as_bytes());
        hash.update([0]);
    }
    if !excluded_files.is_empty() {
        // Item identifiers cannot contain the separator byte.
        hash.update([u8::MAX]);
        for file in excluded_files {
            hash.update(file.as_bytes());
            hash.update([0]);
        }
    }
    let digest = hash.finalize();
    let fingerprint = digest[..8]
        .iter()
        .fold(String::with_capacity(16), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        });
    let name = source
        .file_name()
        .ok_or_else(|| io::Error::other("pack has no filename"))?
        .to_string_lossy();
    let destination = source.with_file_name(format!("{name}-filtered-v1-{fingerprint}"));
    if destination.join(COMPLETE).is_file() {
        return Ok(destination);
    }
    let temp = loop {
        let serial = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let temp = source.with_file_name(format!("{name}-filter-{}-{serial}", std::process::id()));
        match fs::create_dir(&temp) {
            Ok(()) => break temp,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    };
    let result = write_pack(source, &temp, disabled, excluded_files).and_then(|()| {
        match fs::rename(&temp, &destination) {
            Ok(()) => Ok(()),
            // Another process may already have published the same filtered pack.
            Err(_) if destination.join(COMPLETE).is_file() => Ok(()),
            Err(error) => Err(error),
        }
    });
    if temp.exists() {
        let _ = fs::remove_dir_all(&temp);
    }
    result.map(|()| destination)
}

fn bytes_mention_any(bytes: &[u8], needles: &[&str]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return true;
    };
    // JSON unicode escapes (\uXXXX) can spell an ASCII identifier without matching literally.
    if text.contains("\\u") {
        return true;
    }
    needles.iter().any(|needle| text.contains(needle))
}

fn filter_archive_tags(
    candidate_paths: &[String],
    loaded: &HashMap<String, Vec<u8>>,
    disabled: &BTreeSet<String>,
    disabled_needles: &[&str],
    namespaces: &BTreeSet<&str>,
    overrides: &mut HashMap<String, Vec<u8>>,
) -> io::Result<BTreeSet<String>> {
    let mut empty_tags = BTreeSet::new();
    for path in candidate_paths {
        let Some(tag) = item_tag(path) else {
            continue;
        };
        let Some(bytes) = loaded.get(path) else {
            continue;
        };
        if bytes.len() > moddedmc_api::abi::MAX_RESOURCE_BYTES {
            return Err(io::Error::other(format!(
                "oversized filtered resource {path}"
            )));
        }
        if !bytes_mention_any(bytes, disabled_needles) {
            continue;
        }
        if let Ok(mut value) = serde_json::from_slice::<Value>(bytes) {
            if filter_tag(&mut value, disabled)
                && tag
                    .split_once(':')
                    .is_some_and(|(ns, _)| namespaces.contains(ns))
            {
                empty_tags.insert(tag);
            }
            overrides.insert(
                path.clone(),
                serde_json::to_vec(&value).map_err(io::Error::other)?,
            );
        }
    }
    Ok(empty_tags)
}

type FilterEntryResult = io::Result<(String, Option<Vec<u8>>, bool)>;

/// Applies startup item and resource exclusions directly in memory over a `.mmc` archive without
/// writing a filtered copy to disk.
pub fn filter_archive(
    archive: Arc<crate::mmc_archive::MmcArchive>,
    disabled: &BTreeSet<String>,
    excluded_files: &BTreeSet<String>,
) -> io::Result<Arc<dyn DatapackArchive>> {
    if disabled.is_empty() && excluded_files.is_empty() {
        return Ok(archive);
    }

    let mut excluded = HashSet::new();
    let mut candidate_paths = Vec::new();
    for path in archive.data_paths() {
        if excluded_files.contains(path.as_ref()) {
            excluded.insert(path.to_string());
        } else {
            candidate_paths.push(path.to_string());
        }
    }

    if disabled.is_empty() {
        return Ok(Arc::new(crate::mmc_archive::FilteredMmcArchive::new(
            archive,
            candidate_paths,
            excluded,
            HashMap::new(),
        )));
    }

    let namespaces: BTreeSet<_> = disabled
        .iter()
        .filter_map(|id| id.split_once(':').map(|(ns, _)| ns))
        .collect();
    let disabled_needles: Vec<&str> = disabled.iter().map(String::as_str).collect();

    // Only inflate item tags, recipes, and loot tables; all other files pass through untouched.
    let inspect_paths: Vec<String> = candidate_paths
        .iter()
        .filter(|path| {
            item_tag(path).is_some() || is_kind(path, "recipe") || is_kind(path, "loot_table")
        })
        .cloned()
        .collect();
    let loaded: HashMap<String, Vec<u8>> = archive
        .read_paths_parallel(&inspect_paths, false)
        .into_iter()
        .collect();

    let mut overrides = HashMap::new();
    let empty_tags = filter_archive_tags(
        &candidate_paths,
        &loaded,
        disabled,
        &disabled_needles,
        &namespaces,
        &mut overrides,
    )?;
    let mut recipe_needles = disabled_needles.clone();
    recipe_needles.extend(empty_tags.iter().map(String::as_str));

    let mut kept_paths = Vec::with_capacity(candidate_paths.len());
    let processed: Vec<FilterEntryResult> = candidate_paths
        .into_par_iter()
        .map(|path| {
            if item_tag(&path).is_some()
                || (!is_kind(&path, "recipe") && !is_kind(&path, "loot_table"))
            {
                return Ok((path, None, true));
            }
            let Some(bytes) = loaded.get(&path) else {
                return Ok((path, None, true));
            };
            if bytes.len() > moddedmc_api::abi::MAX_RESOURCE_BYTES {
                return Err(io::Error::other(format!(
                    "oversized filtered resource {path}"
                )));
            }
            if is_kind(&path, "recipe") {
                if !bytes_mention_any(bytes, &recipe_needles) {
                    return Ok((path, None, true));
                }
                if let Ok(value) = serde_json::from_slice::<Value>(bytes)
                    && references_disabled(&value, disabled, &empty_tags)
                {
                    return Ok((path, None, false));
                }
                return Ok((path, None, true));
            }
            if !bytes_mention_any(bytes, &disabled_needles) {
                return Ok((path, None, true));
            }
            if let Ok(mut value) = serde_json::from_slice::<Value>(bytes) {
                filter_loot(&mut value, disabled);
                let encoded = serde_json::to_vec(&value).map_err(io::Error::other)?;
                return Ok((path, Some(encoded), true));
            }
            Ok((path, None, true))
        })
        .collect();

    for item in processed {
        let (path, override_bytes, keep) = item?;
        if !keep {
            excluded.insert(path);
            continue;
        }
        if let Some(bytes) = override_bytes {
            overrides.insert(path.clone(), bytes);
        }
        kept_paths.push(path);
    }

    Ok(Arc::new(crate::mmc_archive::FilteredMmcArchive::new(
        archive, kept_paths, excluded, overrides,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_archive_excludes_disabled_recipes_and_replaces_loot_in_memory() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let mmc = dir.path().join("demo.mmc");
        crate::mmc_archive::write_test_zip(
            &mmc,
            &[
                (
                    "data/demo/tags/item/only_banned.json",
                    br#"{"values":["demo:banned"]}"#,
                ),
                (
                    "data/demo/recipe/banned_recipe.json",
                    br##"{"type":"minecraft:crafting_shapeless","ingredients":["#demo:only_banned"],"result":{"id":"minecraft:stick"}}"##,
                ),
                (
                    "data/demo/recipe/kept_recipe.json",
                    br#"{"type":"minecraft:crafting_shapeless","ingredients":["minecraft:oak_planks"],"result":{"id":"minecraft:stick"}}"#,
                ),
                (
                    "data/demo/loot_table/drop.json",
                    br#"{"pools":[{"entries":[{"type":"minecraft:item","name":"demo:banned","weight":3}]}]}"#,
                ),
                ("data/demo/other/excluded.json", br#"{"x":1}"#),
            ],
        )?;
        let raw = fs::read(&mmc)?;
        let archive =
            crate::mmc_archive::MmcArchive::from_bytes("demo-0123456789abcdef".into(), mmc, &raw)
                .map_err(io::Error::other)?;
        let disabled = BTreeSet::from(["demo:banned".to_owned()]);
        let excluded_files = BTreeSet::from(["data/demo/other/excluded.json".to_owned()]);
        let filtered = filter_archive(archive, &disabled, &excluded_files)?;

        assert!(
            filtered
                .read("data/demo/recipe/banned_recipe.json")
                .is_none()
        );
        assert!(filtered.read("data/demo/other/excluded.json").is_none());
        assert!(filtered.read("data/demo/recipe/kept_recipe.json").is_some());
        let loot_bytes = filtered
            .read("data/demo/loot_table/drop.json")
            .ok_or_else(|| io::Error::other("missing filtered loot table"))?;
        let loot: Value = serde_json::from_slice(&loot_bytes).map_err(io::Error::other)?;
        assert_eq!(loot["pools"][0]["entries"][0]["type"], "minecraft:empty");
        assert_eq!(loot["pools"][0]["entries"][0]["weight"], 3);
        Ok(())
    }
}
