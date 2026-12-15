//! `moddedmc:tags` v1: vanilla and datapack tags by id string.

use std::{
    borrow::Cow,
    collections::{BTreeSet, HashMap},
    sync::{Arc, LazyLock, PoisonError, RwLock},
};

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

fn full_id_cow(id: &str) -> Cow<'_, str> {
    if id.contains(':') {
        Cow::Borrowed(id)
    } else {
        Cow::Owned(format!("minecraft:{id}"))
    }
}

type CachedTagMembers = Option<Arc<BTreeSet<String>>>;
type CachedTagByName = HashMap<Box<str>, CachedTagMembers>;

#[derive(Default)]
struct ResolvedTagCache {
    manager_ptr: usize,
    generation: u64,
    entries: HashMap<Box<str>, CachedTagByName>,
}

static RESOLVED_TAG_CACHE: LazyLock<RwLock<ResolvedTagCache>> =
    LazyLock::new(|| RwLock::new(ResolvedTagCache::default()));

fn with_cached_tag<R>(
    manager: &DatapackManager,
    registry: &str,
    tag: &str,
    f: impl FnOnce(Option<&Arc<BTreeSet<String>>>) -> R,
) -> R {
    let Some((_, norm_registry)) = tag_registry(registry) else {
        return f(None);
    };
    let norm_tag = full_id_cow(tag.strip_prefix('#').unwrap_or(tag));
    let manager_ptr = std::ptr::from_ref(manager) as usize;
    let generation = pumpkin_data::tag_overlay::generation();
    {
        let cache = RESOLVED_TAG_CACHE
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        if cache.manager_ptr == manager_ptr
            && cache.generation == generation
            && let Some(entry) = cache
                .entries
                .get(norm_registry)
                .and_then(|by_tag| by_tag.get(norm_tag.as_ref()))
        {
            return f(entry.as_ref());
        }
    }
    let computed = resolve_with_manager(manager, norm_registry, norm_tag.as_ref()).map(Arc::new);
    let mut cache = RESOLVED_TAG_CACHE
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    if cache.manager_ptr != manager_ptr || cache.generation != generation {
        cache.entries.clear();
        cache.manager_ptr = manager_ptr;
        cache.generation = generation;
    }
    cache
        .entries
        .entry(norm_registry.into())
        .or_default()
        .insert(norm_tag.into_owned().into_boxed_str(), computed.clone());
    drop(cache);
    f(computed.as_ref())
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
            members.extend(values.iter().map(full_id));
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
    let Some(server) = SERVER.get() else {
        return false;
    };
    // SAFETY: the caller borrows both strings for this call.
    let (registry, tag) = unsafe { (registry.str(), tag.str()) };
    // Clone the `Arc` before releasing the cache lock so the sink runs unlocked.
    let cached = with_cached_tag(&server.datapack_manager, registry, tag, |set| {
        set.map(Arc::clone)
    });
    let Some(values) = cached else {
        return false;
    };
    for value in values.iter() {
        // SAFETY: the id is live until the synchronous sink returns.
        unsafe { (out.put)(out.ctx, 0, Str::new(value.as_bytes())) };
    }
    true
}

unsafe extern "C" fn contains(registry: Str, tag: Str, id: Str) -> bool {
    let Some(server) = SERVER.get() else {
        return false;
    };
    // SAFETY: the caller borrows all three strings for this call.
    let (registry, tag, id) = unsafe { (registry.str(), tag.str(), id.str()) };
    let id = full_id_cow(id);
    with_cached_tag(&server.datapack_manager, registry, tag, |values| {
        values.is_some_and(|values| values.contains(id.as_ref()))
    })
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
    use super::*;
    use pumpkin_data::Block;

    #[test]
    fn resolved_tag_cache_invalidates_when_overlay_generation_changes() {
        let manager = DatapackManager::new();
        let stone = Block::STONE.id.as_u16();
        let dirt = Block::DIRT.id.as_u16();

        let mut block_tags = HashMap::new();
        block_tags.insert("example:cache_test".to_owned(), vec![stone]);
        pumpkin_data::tag_overlay::set_with_removals(HashMap::new(), block_tags, HashMap::new());

        assert!(with_cached_tag(
            &manager,
            "block",
            "example:cache_test",
            |set| {
                set.is_some_and(|s| s.contains("minecraft:stone") && !s.contains("minecraft:dirt"))
            }
        ));

        // Reload with a different tag membership and confirm stale entries are invalidated.
        let mut updated_tags = HashMap::new();
        updated_tags.insert("example:cache_test".to_owned(), vec![dirt]);
        pumpkin_data::tag_overlay::set_with_removals(HashMap::new(), updated_tags, HashMap::new());

        assert!(with_cached_tag(
            &manager,
            "block",
            "example:cache_test",
            |set| {
                set.is_some_and(|s| !s.contains("minecraft:stone") && s.contains("minecraft:dirt"))
            }
        ));

        pumpkin_data::tag_overlay::set_with_removals(
            HashMap::new(),
            HashMap::new(),
            HashMap::new(),
        );
    }
}
