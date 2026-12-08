//! `moddedmc:tags` v1: vanilla and datapack tags by id string.

use std::collections::BTreeSet;

use moddedmc_api::abi::{self, Sink, Str};
use pumpkin_core::data::datapack::DatapackManager;
use pumpkin_data::BlockId;
use pumpkin_data::tag::{
    RegistryKey, get_block_tag_definition, get_item_tag_definition, get_latest_map,
    get_tag_references, get_tag_values,
};

use crate::native::SERVER;

/// Vanilla rejects deeper or cyclic references; this only has to stop.
const MAX_TAG_DEPTH: u8 = 32;

/// Vanilla `ResourceLocation.parse`: a bare path is in `minecraft`.
fn full_id(id: &str) -> String {
    if id.contains(':') {
        id.to_owned()
    } else {
        format!("minecraft:{id}")
    }
}

fn resolved_block_tag(tag: &str) -> Option<BTreeSet<String>> {
    Some(
        pumpkin_data::tag_overlay::block_tag_ids(tag)?
            .into_iter()
            .filter_map(BlockId::from_runtime_id)
            .map(|id| full_id(id.to_block().name))
            .collect(),
    )
}

/// Vanilla `TagLoader.build` flattening: generated vanilla entries, then every pack's, nested
/// tags expanded. A pack's `replace` drops the generated entries.
fn collect(
    manager: &DatapackManager,
    (key, registry): (Option<RegistryKey>, &str),
    tag: &str,
    depth: u8,
    out: &mut BTreeSet<String>,
) -> bool {
    if depth > MAX_TAG_DEPTH {
        return false;
    }
    let loaded = manager.get_tag(registry, tag);
    let generated = key.and_then(|key| get_tag_values(key, tag));
    let mut members = BTreeSet::new();
    let add = |value: &str, members: &mut BTreeSet<String>| {
        if let Some(nested) = value.strip_prefix('#') {
            collect(
                manager,
                (key, registry),
                &full_id(nested),
                depth + 1,
                members,
            );
        } else {
            members.insert(full_id(value));
        }
    };
    if !loaded.as_ref().is_some_and(|entry| entry.replace) {
        if matches!(key, Some(RegistryKey::Item | RegistryKey::Block)) {
            let definitions = if key == Some(RegistryKey::Item) {
                get_item_tag_definition(tag)
            } else {
                get_block_tag_definition(tag)
            };
            for value in definitions {
                add(value, &mut members);
            }
        } else if let Some(values) = generated {
            members.extend(values.iter().map(|value| full_id(value)));
            if let Some(key) = key {
                for nested in get_tag_references(key, tag) {
                    collect(
                        manager,
                        (Some(key), registry),
                        nested,
                        depth + 1,
                        &mut members,
                    );
                }
            }
        }
    }
    for (value, remove) in loaded
        .iter()
        .flat_map(pumpkin_core::data::datapack::tag_loader::DynamicTagEntry::operations)
    {
        if remove {
            let mut removed = BTreeSet::new();
            add(value, &mut removed);
            members.retain(|id| !removed.contains(id));
        } else {
            add(value, &mut members);
        }
    }
    out.extend(members);
    generated.is_some() || loaded.is_some()
}

/// The flattened tag, `None` for an unknown registry or tag.
pub fn resolve(registry: Str, tag: Str) -> Option<BTreeSet<String>> {
    // SAFETY: the caller borrows both strings for this call.
    let (registry, tag) = unsafe { (registry.str(), tag.str()) };
    resolve_with_manager(&SERVER.get()?.datapack_manager, registry, tag)
}

fn tag_registry(registry: &str) -> Option<(Option<RegistryKey>, &str)> {
    let registry = registry.strip_prefix("minecraft:").unwrap_or(registry);
    let key = RegistryKey::from_string(registry);
    if key.is_none() && !matches!(registry, "recipe_serializer" | "block_entity_type") {
        return None;
    }
    Some((key, registry))
}

pub fn resolve_with_manager(
    manager: &DatapackManager,
    registry: &str,
    tag: &str,
) -> Option<BTreeSet<String>> {
    let (key, registry) = tag_registry(registry)?;
    let tag = full_id(tag.strip_prefix('#').unwrap_or(tag));
    if key == Some(RegistryKey::Block)
        && let Some(members) = resolved_block_tag(&tag)
    {
        return Some(members);
    }
    let mut out = BTreeSet::new();
    collect(manager, (key, registry), &tag, 0, &mut out).then_some(out)
}

unsafe extern "C" fn values(registry: Str, tag: Str, out: Sink) -> bool {
    let Some(values) = resolve(registry, tag) else {
        return false;
    };
    for value in &values {
        // SAFETY: the id is live until the synchronous sink returns.
        unsafe { (out.put)(out.ctx, 0, Str::new(value.as_bytes())) };
    }
    true
}

unsafe extern "C" fn contains(registry: Str, tag: Str, id: Str) -> bool {
    // SAFETY: the caller borrows the id for this call.
    let id = full_id(unsafe { id.str() });
    resolve(registry, tag).is_some_and(|values| values.contains(&id))
}

fn tags_containing(
    manager: &DatapackManager,
    registry: &str,
    entry: &str,
) -> Option<BTreeSet<String>> {
    let (key, registry) = tag_registry(registry)?;
    if key.is_none() && registry == "recipe_serializer" {
        return None;
    }
    let entry = full_id(entry);
    let names: BTreeSet<_> = manager
        .get_tags_for_category(registry)
        .into_keys()
        .chain(
            key.into_iter()
                .flat_map(|key| get_latest_map(key).keys().map(|name| full_id(name))),
        )
        .collect();
    Some(
        names
            .into_iter()
            .filter(|tag| {
                if key == Some(RegistryKey::Block)
                    && let Some(members) = resolved_block_tag(tag)
                {
                    return members.contains(&entry);
                }
                let mut members = BTreeSet::new();
                collect(manager, (key, registry), tag, 0, &mut members);
                members.contains(&entry)
            })
            .collect(),
    )
}

unsafe extern "C" fn memberships(registry: Str, entry: Str, out: Sink) -> bool {
    // SAFETY: the caller borrows both strings for this call.
    let (registry, entry) = unsafe { (registry.str(), entry.str()) };
    let Some(server) = SERVER.get() else {
        return false;
    };
    let Some(tags) = tags_containing(&server.datapack_manager, registry, entry) else {
        return false;
    };
    for tag in tags {
        // SAFETY: the tag is live until the synchronous sink returns.
        unsafe { (out.put)(out.ctx, 0, Str::new(tag.as_bytes())) };
    }
    true
}

pub static TAGS: abi::TagsV1Memberships = abi::TagsV1Memberships {
    base: abi::TagsV1 {
        size: size_of::<abi::TagsV1Memberships>(),
        values,
        contains,
    },
    memberships,
};

#[cfg(test)]
mod tests {
    use std::fs;

    use pumpkin_core::server::recipe::RecipeManager;

    use super::*;

    #[test]
    #[expect(clippy::expect_used, reason = "fixture assertions")]
    fn replace_drops_generated_entries() -> std::io::Result<()> {
        let world = std::env::temp_dir().join(format!("moddedmc-tags-{}", std::process::id()));
        let pack = world.join("datapacks/replace");
        let tags = pack.join("data/minecraft/tags/block");
        fs::create_dir_all(&tags)?;
        fs::write(
            pack.join("pack.mcmeta"),
            r#"{"pack": {"pack_format": 80, "description": ""}}"#,
        )?;
        fs::write(
            tags.join("wool.json"),
            r#"{"replace": true, "values": ["dirt"]}"#,
        )?;
        fs::write(tags.join("planks.json"), r#"{"values": ["dirt"]}"#)?;
        let item_tags = pack.join("data/minecraft/tags/item");
        fs::create_dir_all(&item_tags)?;
        fs::write(item_tags.join("oak_logs.json"), r#"{"values": ["dirt"]}"#)?;

        let manager = DatapackManager::new();
        manager.load_all(&world, &["file/replace".to_owned()], &RecipeManager::new());
        fs::remove_dir_all(&world)?;

        let flatten = |tag| {
            let mut out = BTreeSet::new();
            collect(
                &manager,
                (Some(RegistryKey::Block), "block"),
                tag,
                0,
                &mut out,
            );
            out
        };
        assert_eq!(
            flatten("minecraft:wool"),
            BTreeSet::from(["minecraft:dirt".to_owned()])
        );
        let planks = flatten("minecraft:planks");
        assert!(planks.contains("minecraft:dirt") && planks.contains("minecraft:oak_planks"));
        let item_tags =
            tags_containing(&manager, "item", "minecraft:dirt").expect("known registry");
        assert!(item_tags.contains("minecraft:oak_logs"));
        assert!(item_tags.contains("minecraft:logs"));
        assert!(!item_tags.contains("minecraft:wool"));
        Ok(())
    }

    #[test]
    fn block_entity_type_datapack_tags() -> std::io::Result<()> {
        let world = std::env::temp_dir().join(format!("moddedmc-be-tags-{}", std::process::id()));
        for pack in ["base", "replace", "extend"] {
            let path = world.join("datapacks").join(pack);
            let tags = path.join("data/lootr/tags/block_entity_type/convert");
            fs::create_dir_all(&tags)?;
            fs::write(
                path.join("pack.mcmeta"),
                r#"{"pack": {"pack_format": 80, "description": ""}}"#,
            )?;
            let contents = match pack {
                "base" => r#"{"values": ["furnace"]}"#,
                "replace" => r##"{"replace": true, "values": ["#lootr:convert/nested"]}"##,
                _ => r#"{"values": ["lootr:barrel"]}"#,
            };
            fs::write(tags.join("blacklist.json"), contents)?;
            if pack == "replace" {
                fs::write(tags.join("nested.json"), r#"{"values": ["chest"]}"#)?;
            }
        }
        let manager = DatapackManager::new();
        manager.load_all(
            &world,
            &["file/base", "file/replace", "file/extend"].map(str::to_owned),
            &RecipeManager::new(),
        );
        fs::remove_dir_all(&world)?;

        let expected = BTreeSet::from(["minecraft:chest".to_owned(), "lootr:barrel".to_owned()]);
        for registry in ["block_entity_type", "minecraft:block_entity_type"] {
            assert_eq!(
                resolve_with_manager(&manager, registry, "#lootr:convert/blacklist"),
                Some(expected.clone())
            );
            assert_eq!(
                tags_containing(&manager, registry, "chest"),
                Some(BTreeSet::from([
                    "lootr:convert/blacklist".to_owned(),
                    "lootr:convert/nested".to_owned(),
                ]))
            );
            assert_eq!(
                resolve_with_manager(&manager, registry, "lootr:missing"),
                None
            );
        }
        assert!(
            resolve_with_manager(&manager, "item", "oak_logs")
                .is_some_and(|ids| ids.contains("minecraft:oak_log"))
        );
        assert_eq!(
            resolve_with_manager(&manager, "unknown", "lootr:convert/blacklist"),
            None
        );
        Ok(())
    }
}
