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
use rustc_hash::FxHashSet;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TagFilterOutcome {
    modified: bool,
    emptied: bool,
}

fn filter_tag(value: &mut Value, disabled: &BTreeSet<String>) -> TagFilterOutcome {
    let Some(values) = value.get_mut("values").and_then(Value::as_array_mut) else {
        return TagFilterOutcome {
            modified: false,
            emptied: false,
        };
    };
    let before = values.len();
    values.retain(|entry| {
        entry
            .as_str()
            .or_else(|| entry.get("id").and_then(Value::as_str))
            .is_none_or(|id| !disabled.contains(id))
    });
    TagFilterOutcome {
        modified: values.len() != before,
        emptied: before != 0 && values.is_empty(),
    }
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

fn filter_loot_entries(entries: &mut [Value], disabled: &BTreeSet<String>) -> bool {
    let mut modified = false;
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
            modified = true;
        } else if let Some(children) = object.get_mut("children").and_then(Value::as_array_mut) {
            modified |= filter_loot_entries(children, disabled);
        }
    }
    modified
}

fn filter_loot(value: &mut Value, disabled: &BTreeSet<String>) -> bool {
    let mut modified = false;
    if let Some(pools) = value.get_mut("pools").and_then(Value::as_array_mut) {
        for pool in pools {
            if let Some(entries) = pool.get_mut("entries").and_then(Value::as_array_mut) {
                modified |= filter_loot_entries(entries, disabled);
            }
        }
    }
    modified
}

fn write_file(root: &Path, relative: &Path, bytes: &[u8]) -> io::Result<()> {
    let target = root.join(relative);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(target, bytes)
}

fn validate_resource_size(source: &Path, relative: &Path, max_bytes: u64) -> io::Result<()> {
    if fs::metadata(source.join(relative))?.len() > max_bytes {
        return Err(io::Error::other(format!(
            "oversized filtered resource {}",
            relative.display()
        )));
    }
    Ok(())
}

fn read_bounded(source: &Path, relative: &Path, max_bytes: u64) -> io::Result<Vec<u8>> {
    validate_resource_size(source, relative, max_bytes)?;
    fs::read(source.join(relative))
}

fn copy_file(source: &Path, destination: &Path, relative: &Path) -> io::Result<()> {
    let target = destination.join(relative);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(source.join(relative), target).map(drop)
}

fn write_pack(
    source: &Path,
    destination: &Path,
    disabled: &BTreeSet<String>,
    excluded_files: &BTreeSet<String>,
    max_resource_bytes: u64,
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

    if disabled.is_empty() {
        paths.par_iter().try_for_each(|relative| {
            let path = resource_path(relative);
            if item_tag(&path).is_some() || is_kind(&path, "recipe") || is_kind(&path, "loot_table")
            {
                // Retained resources still obey the ordinary filtered JSON size limit.
                validate_resource_size(source, relative, max_resource_bytes)?;
            }
            copy_file(source, destination, relative)
        })?;
        return fs::write(destination.join(COMPLETE), "");
    }

    // First filter item tags so recipes referencing one emptied by the config
    // can be omitted too. Only infer emptiness in the excluded item's namespace;
    // conventional and vanilla tags may have additional members in other packs.
    let namespaces: BTreeSet<_> = disabled
        .iter()
        .filter_map(|id| id.split_once(':').map(|(ns, _)| ns))
        .collect();
    let disabled_set: FxHashSet<&str> = disabled.iter().map(String::as_str).collect();
    let mut empty_tags = BTreeSet::new();
    for relative in &paths {
        let path = resource_path(relative);
        let Some(tag) = item_tag(&path) else {
            continue;
        };
        let bytes = read_bounded(source, relative, max_resource_bytes)?;
        if json_strings_mention_any(&bytes, &disabled_set, false)
            && let Ok(mut value) = serde_json::from_slice::<Value>(&bytes)
        {
            let outcome = filter_tag(&mut value, disabled);
            if outcome.emptied
                && tag
                    .split_once(':')
                    .is_some_and(|(ns, _)| namespaces.contains(ns))
            {
                empty_tags.insert(tag);
            }
            if outcome.modified {
                write_file(
                    destination,
                    relative,
                    &serde_json::to_vec(&value).map_err(io::Error::other)?,
                )?;
                continue;
            }
        }
        write_file(destination, relative, &bytes)?;
    }
    let mut recipe_set = disabled_set.clone();
    recipe_set.extend(empty_tags.iter().map(String::as_str));

    // Every other file depends only on the finished tag filter, and a large pack has thousands,
    // so they are written in parallel.
    paths.par_iter().try_for_each(|relative| {
        let path = resource_path(relative);
        if item_tag(&path).is_some() {
            return Ok(());
        }
        if is_kind(&path, "recipe") {
            let bytes = read_bounded(source, relative, max_resource_bytes)?;
            if json_strings_mention_any(&bytes, &recipe_set, true)
                && let Ok(value) = serde_json::from_slice::<Value>(&bytes)
                && references_disabled(&value, disabled, &empty_tags)
            {
                return Ok(());
            }
            return write_file(destination, relative, &bytes);
        }
        if is_kind(&path, "loot_table") {
            let bytes = read_bounded(source, relative, max_resource_bytes)?;
            if json_strings_mention_any(&bytes, &disabled_set, false)
                && let Ok(mut value) = serde_json::from_slice::<Value>(&bytes)
                && filter_loot(&mut value, disabled)
            {
                return write_file(
                    destination,
                    relative,
                    &serde_json::to_vec(&value).map_err(io::Error::other)?,
                );
            }
            return write_file(destination, relative, &bytes);
        }
        copy_file(source, destination, relative)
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
    let result = write_pack(
        source,
        &temp,
        disabled,
        excluded_files,
        moddedmc_api::abi::MAX_RESOURCE_BYTES as u64,
    )
    .and_then(|()| {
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

/// Single-pass conservative prefilter checking whether any JSON string literal in `bytes`
/// matches `needles` (with an optional leading `#` stripped when `strip_hash` is set).
///
/// Any invalid UTF-8, unclosed string, or backslash escape inside a quoted string falls back to
/// `true` so `serde_json` remains the authority on escaped identifiers (e.g. `\uXXXX`).
fn json_strings_mention_any(bytes: &[u8], needles: &FxHashSet<&str>, strip_hash: bool) -> bool {
    if needles.is_empty() {
        return false;
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return true;
    };
    let raw = text.as_bytes();
    let mut index = 0;
    while index < raw.len() {
        let Some(open_rel) = raw[index..].iter().position(|&byte| byte == b'"') else {
            return false;
        };
        let start = index + open_rel + 1;
        let mut end = start;
        loop {
            let Some(&byte) = raw.get(end) else {
                return true;
            };
            match byte {
                b'"' => break,
                b'\\' => return true,
                _ => end += 1,
            }
        }
        let token = &text[start..end];
        if needles.contains(token)
            || (strip_hash
                && token
                    .strip_prefix('#')
                    .is_some_and(|tag| needles.contains(tag)))
        {
            return true;
        }
        index = end + 1;
    }
    false
}

fn filter_archive_tags(
    tag_files: Vec<(String, Vec<u8>)>,
    disabled: &BTreeSet<String>,
    disabled_set: &FxHashSet<&str>,
    namespaces: &BTreeSet<&str>,
    overrides: &mut HashMap<String, Vec<u8>>,
) -> io::Result<BTreeSet<String>> {
    let mut empty_tags = BTreeSet::new();
    for (path, bytes) in tag_files {
        let Some(tag) = item_tag(&path) else {
            continue;
        };
        if bytes.len() > moddedmc_api::abi::MAX_RESOURCE_BYTES {
            return Err(io::Error::other(format!(
                "oversized filtered resource {path}"
            )));
        }
        if !json_strings_mention_any(&bytes, disabled_set, false) {
            continue;
        }
        if let Ok(mut value) = serde_json::from_slice::<Value>(&bytes) {
            let outcome = filter_tag(&mut value, disabled);
            if outcome.emptied
                && tag
                    .split_once(':')
                    .is_some_and(|(ns, _)| namespaces.contains(ns))
            {
                empty_tags.insert(tag);
            }
            if outcome.modified {
                overrides.insert(path, serde_json::to_vec(&value).map_err(io::Error::other)?);
            }
        }
    }
    Ok(empty_tags)
}

enum ArchiveFilterUpdate {
    Exclude(String),
    Override(String, Vec<u8>),
}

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
    let disabled_set: FxHashSet<&str> = disabled.iter().map(String::as_str).collect();

    // Inflate item tags first so recipes referencing an emptied tag can be dropped.
    let tag_paths: Vec<&str> = candidate_paths
        .iter()
        .map(String::as_str)
        .filter(|path| item_tag(path).is_some())
        .collect();
    let tag_files = archive.read_paths_parallel(&tag_paths, false);

    let mut overrides = HashMap::new();
    let empty_tags = filter_archive_tags(
        tag_files,
        disabled,
        &disabled_set,
        &namespaces,
        &mut overrides,
    )?;
    let mut recipe_set = disabled_set.clone();
    recipe_set.extend(empty_tags.iter().map(String::as_str));

    // Stream recipes and loot tables directly from the ZIP so untouched files are never retained
    // in a large temporary map.
    let inspect_paths: Vec<&str> = candidate_paths
        .iter()
        .map(String::as_str)
        .filter(|path| is_kind(path, "recipe") || is_kind(path, "loot_table"))
        .collect();
    let updates: Vec<io::Result<Option<ArchiveFilterUpdate>>> =
        archive.map_paths_parallel(&inspect_paths, |path, bytes| {
            if bytes.len() > moddedmc_api::abi::MAX_RESOURCE_BYTES {
                return Err(io::Error::other(format!(
                    "oversized filtered resource {path}"
                )));
            }
            if is_kind(path, "recipe") {
                if !json_strings_mention_any(&bytes, &recipe_set, true) {
                    return Ok(None);
                }
                if let Ok(value) = serde_json::from_slice::<Value>(&bytes)
                    && references_disabled(&value, disabled, &empty_tags)
                {
                    return Ok(Some(ArchiveFilterUpdate::Exclude(path.to_owned())));
                }
                return Ok(None);
            }
            if !json_strings_mention_any(&bytes, &disabled_set, false) {
                return Ok(None);
            }
            if let Ok(mut value) = serde_json::from_slice::<Value>(&bytes)
                && filter_loot(&mut value, disabled)
            {
                let encoded = serde_json::to_vec(&value).map_err(io::Error::other)?;
                return Ok(Some(ArchiveFilterUpdate::Override(
                    path.to_owned(),
                    encoded,
                )));
            }
            Ok(None)
        });

    for update in updates {
        match update? {
            Some(ArchiveFilterUpdate::Exclude(path)) => {
                excluded.insert(path);
            }
            Some(ArchiveFilterUpdate::Override(path, bytes)) => {
                overrides.insert(path, bytes);
            }
            None => {}
        }
    }
    candidate_paths.retain(|path| !excluded.contains(path));

    Ok(Arc::new(crate::mmc_archive::FilteredMmcArchive::new(
        archive,
        candidate_paths,
        excluded,
        overrides,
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

    #[test]
    fn exclusion_only_materialization_keeps_the_filtered_json_size_limit() -> io::Result<()> {
        // A tiny test limit exercises the real loose-copy path without large files.
        const LIMIT: u64 = 8;
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("source");
        fs::create_dir(&source)?;
        let excluded = BTreeSet::from(["data/demo/recipe/excluded.json".to_owned()]);
        write_file(
            &source,
            Path::new("data/demo/recipe/excluded.json"),
            b"{\"skip\":true}",
        )?;
        let extra = "data/demo/other/untouched.json";
        let bytes = b"{\"keep\":true}";
        write_file(&source, Path::new(extra), bytes)?;
        let filtered = [
            "data/demo/tags/item/test.json",
            "data/demo/recipe/test.json",
            "data/demo/loot_table/test.json",
        ];
        let exact = b"{\"n\": 1}";
        assert_eq!(exact.len() as u64, LIMIT);
        for relative in filtered {
            write_file(&source, Path::new(relative), exact)?;
        }
        let destination = dir.path().join("accepted");
        fs::create_dir(&destination)?;
        write_pack(&source, &destination, &BTreeSet::new(), &excluded, LIMIT)?;
        assert!(destination.join(COMPLETE).is_file());
        assert!(!destination.join("data/demo/recipe/excluded.json").exists());
        assert_eq!(fs::read(destination.join(extra))?, bytes);
        for relative in filtered {
            assert_eq!(fs::read(destination.join(relative))?, exact);
        }

        for (index, relative) in filtered.into_iter().enumerate() {
            write_file(&source, Path::new(relative), bytes)?;
            let destination = dir.path().join(format!("rejected-{index}"));
            fs::create_dir(&destination)?;
            let Err(error) = write_pack(&source, &destination, &BTreeSet::new(), &excluded, LIMIT)
            else {
                return Err(io::Error::other("filtered JSON length must be checked"));
            };
            assert!(
                error
                    .to_string()
                    .starts_with("oversized filtered resource ")
            );
            assert!(!destination.join(COMPLETE).exists());
            write_file(&source, Path::new(relative), exact)?;
        }
        Ok(())
    }

    #[test]
    fn json_string_prefilter_handles_exact_tokens_tags_and_escapes() {
        let needles: FxHashSet<&str> = ["demo:banned", "demo:empty_tag"].into_iter().collect();

        assert!(json_strings_mention_any(
            br#"{"result":{"id":"demo:banned"}}"#,
            &needles,
            false
        ));
        assert!(json_strings_mention_any(
            br##"{"ingredients":["#demo:empty_tag"]}"##,
            &needles,
            true
        ));
        assert!(json_strings_mention_any(
            br#"{"ingredients":[{"tag":"demo:empty_tag"}]}"#,
            &needles,
            true
        ));
        // Prefix-overlapping identifiers must not trigger a false-positive match.
        assert!(!json_strings_mention_any(
            br#"{"result":{"id":"demo:banned_variant"}}"#,
            &needles,
            true
        ));
        // Hash-prefixed tags only match when strip_hash is enabled.
        assert!(!json_strings_mention_any(
            br##"{"values":["#demo:empty_tag"]}"##,
            &needles,
            false
        ));
        // Escapes, unclosed strings, and invalid UTF-8 conservatively fall back to full parsing.
        assert!(json_strings_mention_any(
            br#"{"result":{"id":"demo:\u0062anned"}}"#,
            &needles,
            false
        ));
        assert!(json_strings_mention_any(
            br#"{"note":"a\"b","id":"demo:banned"}"#,
            &needles,
            false
        ));
        assert!(json_strings_mention_any(
            br#"{"broken":"unclosed"#,
            &needles,
            false
        ));
        assert!(json_strings_mention_any(&[0xff, 0xfe], &needles, false));
    }

    #[test]
    fn filter_archive_and_materialize_handle_escapes_and_preserve_untouched_bytes() -> io::Result<()>
    {
        let dir = tempfile::tempdir()?;
        let mmc = dir.path().join("escaped.mmc");
        let untouched_loot = b"{  \"pools\": [{\"entries\": [{\"type\": \"minecraft:item\", \"name\": \"demo:banned_extra\"}]}]  }";
        crate::mmc_archive::write_test_zip(
            &mmc,
            &[
                (
                    "data/demo/tags/item/escaped_tag.json",
                    br#"{"values":["demo:\u0062anned"]}"#,
                ),
                (
                    "data/demo/recipe/via_escaped_tag.json",
                    br#"{"type":"minecraft:crafting_shapeless","ingredients":[{"tag":"demo:escaped_tag"}],"result":{"id":"minecraft:stick"}}"#,
                ),
                ("data/demo/loot_table/untouched.json", untouched_loot),
            ],
        )?;
        let raw = fs::read(&mmc)?;
        let archive = crate::mmc_archive::MmcArchive::from_bytes(
            "escaped-0123456789abcdef".into(),
            mmc,
            &raw,
        )
        .map_err(io::Error::other)?;
        let disabled = BTreeSet::from(["demo:banned".to_owned()]);
        let excluded_files = BTreeSet::new();
        let filtered = filter_archive(archive, &disabled, &excluded_files)?;

        assert!(
            filtered
                .read("data/demo/recipe/via_escaped_tag.json")
                .is_none()
        );
        // Untouched loot table with prefix-overlapping name keeps its exact raw bytes.
        assert_eq!(
            filtered.read("data/demo/loot_table/untouched.json"),
            Some(untouched_loot.to_vec())
        );

        let src_dir = dir.path().join("src_pack");
        write_file(
            &src_dir,
            Path::new("data/demo/tags/item/escaped_tag.json"),
            br#"{"values":["demo:\u0062anned"]}"#,
        )?;
        write_file(
            &src_dir,
            Path::new("data/demo/recipe/via_escaped_tag.json"),
            br#"{"type":"minecraft:crafting_shapeless","ingredients":[{"tag":"demo:escaped_tag"}],"result":{"id":"minecraft:stick"}}"#,
        )?;
        write_file(
            &src_dir,
            Path::new("data/demo/loot_table/untouched.json"),
            untouched_loot,
        )?;
        let out_dir = materialize(&src_dir, &disabled, &excluded_files)?;
        assert!(
            !out_dir
                .join("data/demo/recipe/via_escaped_tag.json")
                .exists()
        );
        assert_eq!(
            fs::read(out_dir.join("data/demo/loot_table/untouched.json"))?,
            untouched_loot
        );
        Ok(())
    }
}
