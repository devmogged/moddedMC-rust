use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

use moddedmc_api::abi::{MAX_RESOURCE_SNBT_BYTES, PlayerRef, Str, WorldRef};
use pumpkin_core::{entity::EntityBase, server::Server};
use pumpkin_nbt::compound::NbtCompound;

use crate::native::SERVER;

pub(super) const DIRECTORY: &str = "sophisticated_settingstemplates";
const PACK_SUFFIX: &str = "_soph_templates";
const PACK_DESCRIPTION: &str = "Sophisticated Settings Templates data pack";
const PACK_META: &[u8] = br#"{"pack":{"description":"Sophisticated Settings Templates data pack","min_format":[97,1],"max_format":[97,1]}}"#;
const MAX_EXPORTS: usize = 512;
const MAX_PACK_ENTRIES: usize = 4096;
const MAX_NAME: usize = 50;

struct Catalogue {
    world: PathBuf,
    datapacks: u64,
    generation: u64,
    exports: BTreeMap<String, Vec<u8>>,
}

static CATALOGUE: Mutex<Option<Catalogue>> = Mutex::new(None);

/// Name normalization used by the original menu. This is never a path.
fn canonical_name(name: &str) -> Option<String> {
    if name.is_empty()
        || name.len() > MAX_NAME
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'_' | b'-'))
    {
        return None;
    }
    let slug = name.to_ascii_lowercase().replace(' ', "_");
    if matches!(slug.as_str(), "con" | "prn" | "aux" | "nul")
        || ["com", "lpt"].into_iter().any(|prefix| {
            slug.strip_prefix(prefix)
                .is_some_and(|tail| matches!(tail.as_bytes(), [b'1'..=b'9']))
        })
    {
        return None;
    }
    Some(slug)
}

fn player_namespace(name: &str) -> Option<String> {
    (name.len() <= 16
        && !name.is_empty()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
    .then(|| format!("{}{PACK_SUFFIX}", name.to_ascii_lowercase()))
}

fn supported_settings(tag: &NbtCompound) -> bool {
    tag.child_tags.keys().all(|key| {
        matches!(
            &**key,
            "categories" | "mainSettingsContext" | "searchPhrase"
        )
    }) && tag.get_compound("categories").is_some_and(|categories| {
        !categories.child_tags.is_empty()
            && categories.child_tags.keys().all(|key| {
                matches!(&**key, "memory" | "no_sort" | "item_display")
                    && categories.get_compound(key).is_some()
            })
    }) && matches!(
        tag.get_string("mainSettingsContext"),
        Some("player" | "container")
    ) && tag
        .get_string("searchPhrase")
        .is_some_and(|text| text.len() <= 256 && !text.chars().any(char::is_control))
}

fn info(path: &Path) -> io::Result<Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() {
        return Err(io::Error::other(
            "settings exports cannot use linked save paths",
        ));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::other(
                "settings exports cannot use redirected save paths",
            ));
        }
    }
    Ok(metadata)
}

fn directory(path: &Path, create: bool) -> io::Result<()> {
    match info(path) {
        Ok(meta) if meta.is_dir() => Ok(()),
        Err(error) if create && error.kind() == io::ErrorKind::NotFound => fs::create_dir(path),
        Ok(_) => Err(io::Error::other("not a settings directory")),
        Err(error) => Err(error),
    }
}

fn regular_bytes(path: &Path, max: usize) -> Option<Vec<u8>> {
    let meta = info(path).ok()?;
    if !meta.is_file() || meta.len() > max as u64 {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    File::open(path)
        .ok()?
        .take((max + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= max).then_some(bytes)
}

fn recognized_pack(path: &Path) -> bool {
    regular_bytes(path, 4096)
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .is_some_and(|pack| pack["pack"]["description"] == PACK_DESCRIPTION)
}

fn template_folder(datapacks: &Path, namespace: &str, create: bool) -> io::Result<PathBuf> {
    directory(datapacks, create)?;
    let pack = datapacks.join(namespace);
    directory(&pack, create)?;
    let metadata = pack.join("pack.mcmeta");
    if !recognized_pack(&metadata) {
        if !create {
            return Err(io::Error::other("not a generated settings datapack"));
        }
        // Never replace an administrator's unrelated pack metadata.
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(metadata)?
            .write_all(PACK_META)?;
    }
    let data = pack.join("data");
    directory(&data, create)?;
    let owned = data.join(namespace);
    directory(&owned, create)?;
    let templates = owned.join(DIRECTORY);
    directory(&templates, create)?;
    Ok(templates)
}

fn resource_id(namespace: &str, name: &str) -> String {
    format!("{namespace}:{DIRECTORY}/{name}.snbt")
}

fn read_exports(world: &Path) -> BTreeMap<String, Vec<u8>> {
    let datapacks = world.join("datapacks");
    let mut exports = BTreeMap::new();
    if directory(&datapacks, false).is_err() {
        return exports;
    }
    let Ok(packs) = fs::read_dir(&datapacks) else {
        return exports;
    };
    for pack in packs.take(MAX_PACK_ENTRIES).flatten() {
        let Ok(namespace) = pack.file_name().into_string() else {
            continue;
        };
        if namespace
            .strip_suffix(PACK_SUFFIX)
            .and_then(player_namespace)
            .as_ref()
            != Some(&namespace)
        {
            continue;
        }
        let Ok(folder) = template_folder(&datapacks, &namespace, false) else {
            continue;
        };
        let Ok(files) = fs::read_dir(folder) else {
            continue;
        };
        for file in files.take(MAX_PACK_ENTRIES).flatten() {
            let path = file.path();
            let Some(name) = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_suffix(".snbt"))
            else {
                continue;
            };
            if canonical_name(name).as_deref() != Some(name) {
                continue;
            }
            let Some(source) = regular_bytes(&path, MAX_RESOURCE_SNBT_BYTES) else {
                continue;
            };
            if super::parse_compound_snbt(&source)
                .as_ref()
                .is_some_and(supported_settings)
            {
                exports.insert(resource_id(&namespace, name), source);
                if exports.len() == MAX_EXPORTS {
                    return exports;
                }
            }
        }
    }
    exports
}

fn catalogue<T>(server: &Server, operation: impl FnOnce(&mut Catalogue) -> T) -> Option<T> {
    let mut guard = crate::lock(&CATALOGUE);
    let datapacks = server.datapack_manager.generation();
    if datapacks == 0 {
        return None;
    }
    // The process hosts one active save. Scan only on first use or a real
    // datapack reload rather than on a tick or every open menu.
    if guard
        .as_ref()
        .is_none_or(|state| state.datapacks != datapacks)
    {
        let world = server.basic_config.get_world_path().canonicalize().ok()?;
        let generation = guard
            .as_ref()
            .map_or(1, |state| state.generation.wrapping_add(1).max(1));
        *guard = Some(Catalogue {
            exports: read_exports(&world),
            world,
            datapacks,
            generation,
        });
    }
    guard.as_mut().map(operation)
}

fn publish_file(world: &Path, namespace: &str, name: &str, source: &[u8]) -> io::Result<()> {
    let dir = template_folder(&world.join("datapacks"), namespace, true)?;
    let target = dir.join(format!("{name}.snbt"));
    match info(&target) {
        Ok(meta) if meta.is_file() => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
        Ok(_) => return Err(io::Error::other("not a settings template file")),
    }
    let temp = dir.join(format!(".mmc-{}.tmp", uuid::Uuid::new_v4()));
    let outcome = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(source)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, &target)
    })();
    if outcome.is_err() {
        let _ = fs::remove_file(&temp);
    }
    outcome
}

pub(super) fn extend_ids(ids: &mut BTreeSet<String>) {
    if let Some(server) = SERVER.get() {
        let remaining = super::MAX_LISTED.saturating_sub(ids.len());
        let _ = catalogue(server, |state| {
            ids.extend(state.exports.keys().take(remaining).cloned());
        });
    }
}

pub(super) fn read(id: &str) -> Option<Vec<u8>> {
    if !id.split_once(':').is_some_and(|(namespace, path)| {
        namespace.ends_with(PACK_SUFFIX)
            && path
                .strip_prefix(DIRECTORY)
                .is_some_and(|tail| tail.starts_with('/'))
    }) {
        return None;
    }
    catalogue(SERVER.get()?, |state| state.exports.get(id).cloned()).flatten()
}

pub(super) unsafe extern "C" fn generation() -> u64 {
    SERVER
        .get()
        .and_then(|server| catalogue(server, |state| state.generation))
        .unwrap_or(0)
}

pub(super) unsafe extern "C" fn publish(
    world: WorldRef,
    actor: PlayerRef,
    name: Str,
    source: Str,
) -> bool {
    if name.len > MAX_NAME
        || name.ptr.is_null()
        || source.len == 0
        || source.len > MAX_RESOURCE_SNBT_BYTES
        || source.ptr.is_null()
    {
        return false;
    }
    // SAFETY: this interface borrows live world/player handles and text only for this call.
    let (Some(world), Some(actor), name, source) = (unsafe {
        (
            crate::content::world(world),
            crate::native::player(actor),
            name.str(),
            source.bytes(),
        )
    }) else {
        return false;
    };
    let Some(server) = SERVER.get() else {
        return false;
    };
    if actor.is_spectator()
        || actor.get_entity().is_removed()
        || !actor.living_entity.is_alive()
        || !std::ptr::eq(world, actor.world().as_ref())
        || !world
            .get_player_by_uuid(actor.gameprofile.id)
            .is_some_and(|online| std::ptr::eq(online.as_ref(), actor))
        || !world
            .server
            .upgrade()
            .is_some_and(|online_server| std::sync::Arc::ptr_eq(&online_server, server))
    {
        return false;
    }
    let (Some(namespace), Some(name), Some(data)) = (
        player_namespace(&actor.gameprofile.name),
        canonical_name(name),
        super::parse_compound_snbt(source),
    ) else {
        return false;
    };
    if !supported_settings(&data) {
        return false;
    }
    catalogue(server, |state| {
        if world
            .level
            .level_folder
            .root_folder
            .canonicalize()
            .ok()
            .as_ref()
            != Some(&state.world)
        {
            return false;
        }
        let id = resource_id(&namespace, &name);
        if state.exports.len() >= MAX_EXPORTS && !state.exports.contains_key(&id) {
            return false;
        }
        if publish_file(&state.world, &namespace, &name, source).is_err() {
            return false;
        }
        state.exports.insert(id, source.to_vec());
        state.generation = state.generation.wrapping_add(1).max(1);
        true
    })
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INITIAL: &[u8] = br#"{categories:{no_sort:{selectedSlots:[0]}},mainSettingsContext:"container",searchPhrase:""}"#;
    const CHANGED: &[u8] = br#"{categories:{no_sort:{selectedSlots:[4]}},mainSettingsContext:"container",searchPhrase:"iron"}"#;

    #[test]
    fn named_exports_remain_separate_and_reload_the_replacement() -> io::Result<()> {
        let world = tempfile::tempdir()?;
        let alice = player_namespace("Alice").ok_or_else(|| io::Error::other("Alice namespace"))?;
        let bob = player_namespace("Bob").ok_or_else(|| io::Error::other("Bob namespace"))?;
        let name =
            canonical_name("Mining Route").ok_or_else(|| io::Error::other("name normalization"))?;
        assert_eq!(alice, "alice_soph_templates");
        assert_eq!(name, "mining_route");
        publish_file(world.path(), &alice, &name, INITIAL)?;
        publish_file(world.path(), &bob, &name, INITIAL)?;
        publish_file(world.path(), &alice, &name, CHANGED)?;
        let exports = read_exports(world.path());
        assert_eq!(exports.len(), 2);
        assert_eq!(exports[&resource_id(&alice, &name)], CHANGED);
        assert_eq!(exports[&resource_id(&bob, &name)], INITIAL);
        Ok(())
    }

    #[test]
    fn export_never_replaces_an_unrelated_pack_or_accepts_container_payloads() -> io::Result<()> {
        let world = tempfile::tempdir()?;
        let folder = world.path().join("datapacks/alice_soph_templates");
        fs::create_dir_all(&folder)?;
        let original = br#"{"pack":{"description":"Server recipes"}}"#;
        fs::write(folder.join("pack.mcmeta"), original)?;
        assert!(publish_file(world.path(), "alice_soph_templates", "mining", INITIAL).is_err());
        assert_eq!(fs::read(folder.join("pack.mcmeta"))?, original);
        let items = super::super::parse_compound_snbt(
            br#"{categories:{inventory:{}},mainSettingsContext:"container",searchPhrase:""}"#,
        )
        .ok_or_else(|| io::Error::other("settings validation fixture"))?;
        assert!(!supported_settings(&items));
        Ok(())
    }
}
