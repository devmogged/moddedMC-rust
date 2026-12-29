//! `moddedmc:tags` v1: vanilla and datapack tags by id string.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use arc_swap::ArcSwapOption;
use rustc_hash::FxHashMap;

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

type TagMap = FxHashMap<String, FxHashMap<String, Option<Arc<BTreeSet<String>>>>>;
type BlockIdMap = FxHashMap<String, Option<Arc<BlockIdBitset>>>;

#[derive(Clone, Debug)]
pub struct BlockIdBitset {
    words: Box<[u64]>,
    any: bool,
}

impl BlockIdBitset {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        !self.any
    }

    #[inline]
    #[must_use]
    pub fn contains(&self, id: u16) -> bool {
        let idx = usize::from(id);
        self.words
            .get(idx >> 6)
            .is_some_and(|word| (word >> (idx & 63)) & 1 != 0)
    }

    fn from_ids(ids: impl IntoIterator<Item = u16>) -> Self {
        let mut words = Vec::new();
        let mut any = false;
        for id in ids {
            let idx = usize::from(id);
            let word = idx >> 6;
            if word >= words.len() {
                words.resize(word + 1, 0u64);
            }
            words[word] |= 1u64 << (idx & 63);
            any = true;
        }
        Self {
            words: words.into_boxed_slice(),
            any,
        }
    }
}

#[derive(Clone)]
struct TagCache {
    manager_ptr: usize,
    generation: u64,
    resolved: TagMap,
    memberships: TagMap,
    block_ids: BlockIdMap,
}

struct LockFreeTagCache {
    snapshot: ArcSwapOption<TagCache>,
    write_lock: Mutex<()>,
}

impl LockFreeTagCache {
    fn new() -> Self {
        Self {
            snapshot: ArcSwapOption::empty(),
            write_lock: Mutex::new(()),
        }
    }
}

static TAG_CACHE: LazyLock<LockFreeTagCache> = LazyLock::new(LockFreeTagCache::new);

#[derive(Clone, Copy)]
enum TagCacheKind {
    Resolved,
    Membership,
}

impl TagCacheKind {
    const fn map(self, cache: &TagCache) -> &TagMap {
        match self {
            Self::Resolved => &cache.resolved,
            Self::Membership => &cache.memberships,
        }
    }

    const fn map_mut(self, cache: &mut TagCache) -> &mut TagMap {
        match self {
            Self::Resolved => &mut cache.resolved,
            Self::Membership => &mut cache.memberships,
        }
    }
}

fn cached_tag_lookup(
    cache: &LockFreeTagCache,
    manager_ptr: usize,
    generation: impl Fn() -> u64,
    kind: TagCacheKind,
    registry: &str,
    id: &str,
    resolve: impl Fn() -> Option<BTreeSet<String>>,
) -> Option<Arc<BTreeSet<String>>> {
    // Resolve without holding the cache lock: a membership may resolve its
    // individual tags through this same cache. Retry one completed reload.
    for _ in 0..2 {
        let started = generation();
        if started != 0 {
            let guard = cache.snapshot.load();
            let cached = guard
                .as_deref()
                .filter(|cache| cache.manager_ptr == manager_ptr && cache.generation == started)
                .and_then(|cache| kind.map(cache).get(registry)?.get(id))
                .cloned();
            if let Some(cached) = cached {
                if generation() == started {
                    return cached;
                }
                continue;
            }
        }
        let computed = resolve().map(Arc::new);
        // Keep pre-load generated-tag reads available, but never retain a
        // zero-generation result as a completed tag or membership lookup.
        if started == 0 {
            if generation() == 0 {
                return computed;
            }
            continue;
        }
        let _write_guard = cache
            .write_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if generation() != started {
            continue;
        }
        let existing = cache.snapshot.load_full();
        let mut next = match existing.as_deref() {
            Some(current)
                if current.manager_ptr == manager_ptr && current.generation == started =>
            {
                if let Some(cached) = kind.map(current).get(registry).and_then(|m| m.get(id)) {
                    return cached.clone();
                }
                current.clone()
            }
            _ => TagCache {
                manager_ptr,
                generation: started,
                resolved: FxHashMap::default(),
                memberships: FxHashMap::default(),
                block_ids: FxHashMap::default(),
            },
        };
        let value = kind
            .map_mut(&mut next)
            .entry(registry.to_owned())
            .or_default()
            .entry(id.to_owned())
            .or_insert(computed)
            .clone();
        cache.snapshot.store(Some(Arc::new(next)));
        return value;
    }
    None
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
pub fn resolve(registry: Str, tag: Str) -> Option<Arc<BTreeSet<String>>> {
    // SAFETY: the caller borrows both strings for this call.
    let (registry, tag) = unsafe { (registry.str(), tag.str()) };
    resolve_cached_with_manager(&SERVER.get()?.datapack_manager, registry, tag)
}

fn resolve_block_ids_uncached(manager: &DatapackManager, tag: &str) -> Option<BlockIdBitset> {
    if let Some(ids) = pumpkin_data::tag_overlay::block_tag_ids(tag) {
        return Some(BlockIdBitset::from_ids(ids));
    }
    let mut names = BTreeSet::new();
    if !collect(
        manager,
        (Some(RegistryKey::Block), "block"),
        tag,
        0,
        &mut names,
    ) {
        return None;
    }
    Some(BlockIdBitset::from_ids(names.iter().filter_map(|name| {
        pumpkin_data::Block::from_registry_key(name).map(|block| block.id.as_u16())
    })))
}

fn resolve_block_ids_cached(
    cache: &LockFreeTagCache,
    manager_ptr: usize,
    generation: impl Fn() -> u64,
    tag: &str,
    resolve: impl Fn() -> Option<BlockIdBitset>,
) -> Option<Arc<BlockIdBitset>> {
    for _ in 0..2 {
        let started = generation();
        if started != 0 {
            let guard = cache.snapshot.load();
            let cached = guard
                .as_deref()
                .filter(|cache| cache.manager_ptr == manager_ptr && cache.generation == started)
                .and_then(|cache| cache.block_ids.get(tag))
                .cloned();
            if let Some(cached) = cached {
                if generation() == started {
                    return cached;
                }
                continue;
            }
        }
        let computed = resolve().map(Arc::new);
        if started == 0 {
            if generation() == 0 {
                return computed;
            }
            continue;
        }
        let _write_guard = cache
            .write_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if generation() != started {
            continue;
        }
        let existing = cache.snapshot.load_full();
        let mut next = match existing.as_deref() {
            Some(current)
                if current.manager_ptr == manager_ptr && current.generation == started =>
            {
                if let Some(cached) = current.block_ids.get(tag) {
                    return cached.clone();
                }
                current.clone()
            }
            _ => TagCache {
                manager_ptr,
                generation: started,
                resolved: FxHashMap::default(),
                memberships: FxHashMap::default(),
                block_ids: FxHashMap::default(),
            },
        };
        let value = next
            .block_ids
            .entry(tag.to_owned())
            .or_insert(computed)
            .clone();
        cache.snapshot.store(Some(Arc::new(next)));
        return value;
    }
    None
}

/// Flattened runtime block IDs for a block tag, invalidated automatically on datapack reload.
pub fn resolve_block_ids(tag: &str) -> Option<Arc<BlockIdBitset>> {
    let manager = &SERVER.get()?.datapack_manager;
    let tag = full_id_cow(tag.strip_prefix('#').unwrap_or(tag));
    resolve_block_ids_cached(
        &TAG_CACHE,
        std::ptr::from_ref(manager) as usize,
        || manager.generation(),
        tag.as_ref(),
        || resolve_block_ids_uncached(manager, tag.as_ref()),
    )
}

fn tag_registry(registry: &str) -> Option<(Option<RegistryKey>, &str)> {
    let registry = registry.strip_prefix("minecraft:").unwrap_or(registry);
    let key = RegistryKey::from_string(registry);
    if key.is_none()
        && !matches!(
            registry,
            "recipe_serializer" | "block_entity_type" | "mob_effect"
        )
    {
        return None;
    }
    Some((key, registry))
}

fn resolve_uncached_with_manager(
    manager: &DatapackManager,
    key: Option<RegistryKey>,
    registry: &str,
    tag: &str,
) -> Option<BTreeSet<String>> {
    if key == Some(RegistryKey::Block)
        && let Some(members) = resolved_block_tag(tag)
    {
        return Some(members);
    }
    let mut out = BTreeSet::new();
    collect(manager, (key, registry), tag, 0, &mut out).then_some(out)
}

fn known_effect(id: &str) -> bool {
    pumpkin_core::entity::effect::resolve_status_effect(id).is_some()
}

pub fn resolve_with_manager(
    manager: &DatapackManager,
    registry: &str,
    tag: &str,
) -> Option<BTreeSet<String>> {
    let (key, registry) = tag_registry(registry)?;
    let tag = full_id_cow(tag.strip_prefix('#').unwrap_or(tag));
    let mut entries = resolve_uncached_with_manager(manager, key, registry, tag.as_ref())?;
    if registry == "mob_effect" {
        entries.retain(|id| known_effect(id));
    }
    Some(entries)
}

fn resolve_cached_with_manager(
    manager: &DatapackManager,
    registry: &str,
    tag: &str,
) -> Option<Arc<BTreeSet<String>>> {
    let (key, registry) = tag_registry(registry)?;
    let tag = full_id_cow(tag.strip_prefix('#').unwrap_or(tag));
    let mut result = cached_tag_lookup(
        &TAG_CACHE,
        std::ptr::from_ref(manager) as usize,
        || manager.generation(),
        TagCacheKind::Resolved,
        registry,
        tag.as_ref(),
        || resolve_uncached_with_manager(manager, key, registry, tag.as_ref()),
    )?;
    // Cache the declared membership, not negative registry lookups. Optional
    // missing entries never become gameplay holders; later registered mod
    // effects can still appear without a second datapack reload.
    if registry == "mob_effect" && result.iter().any(|id| !known_effect(id)) {
        Arc::make_mut(&mut result).retain(|id| known_effect(id));
    }
    Some(result)
}

unsafe extern "C" fn values(registry: Str, tag: Str, out: Sink) -> bool {
    let Some(values) = resolve(registry, tag) else {
        return false;
    };
    for value in values.iter() {
        // SAFETY: the id is live until the synchronous sink returns.
        unsafe { (out.put)(out.ctx, 0, Str::new(value.as_bytes())) };
    }
    true
}

unsafe extern "C" fn contains(registry: Str, tag: Str, id: Str) -> bool {
    // SAFETY: the caller borrows the id for this call.
    let id = full_id_cow(unsafe { id.str() });
    resolve(registry, tag).is_some_and(|values| values.contains(id.as_ref()))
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
                resolve_cached_with_manager(manager, registry, tag)
                    .is_some_and(|members| members.contains(&entry))
            })
            .collect(),
    )
}

fn tags_containing_cached(
    manager: &DatapackManager,
    registry: &str,
    entry: &str,
) -> Option<Arc<BTreeSet<String>>> {
    let (_, registry) = tag_registry(registry)?;
    let entry = full_id_cow(entry);
    if registry == "mob_effect" && !known_effect(entry.as_ref()) {
        return Some(Arc::default());
    }
    cached_tag_lookup(
        &TAG_CACHE,
        std::ptr::from_ref(manager) as usize,
        || manager.generation(),
        TagCacheKind::Membership,
        registry,
        entry.as_ref(),
        || tags_containing(manager, registry, entry.as_ref()),
    )
}

unsafe extern "C" fn memberships(registry: Str, entry: Str, out: Sink) -> bool {
    // SAFETY: the caller borrows both strings for this call.
    let (registry, entry) = unsafe { (registry.str(), entry.str()) };
    let Some(server) = SERVER.get() else {
        return false;
    };
    let Some(tags) = tags_containing_cached(&server.datapack_manager, registry, entry) else {
        return false;
    };
    for tag in tags.iter() {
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
mod cache_tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn tag_cache_never_returns_or_publishes_a_value_read_across_completed_reload() {
        let cache = LockFreeTagCache::new();
        let generation = Cell::new(4);
        let loads = Cell::new(0);
        let lookup = |kind| {
            cached_tag_lookup(
                &cache,
                1,
                || generation.get(),
                kind,
                "item",
                "c:test",
                || {
                    let attempt = loads.get();
                    loads.set(attempt + 1);
                    if attempt == 0 {
                        generation.set(5);
                        Some(BTreeSet::from(["old".to_owned()]))
                    } else {
                        Some(BTreeSet::from(["new".to_owned()]))
                    }
                },
            )
        };
        assert!(lookup(TagCacheKind::Resolved).is_some_and(|tags| tags.contains("new")));
        assert_eq!(loads.get(), 2);
        assert!(lookup(TagCacheKind::Resolved).is_some_and(|tags| tags.contains("new")));
        assert_eq!(loads.get(), 2);
        assert!(lookup(TagCacheKind::Membership).is_some_and(|tags| tags.contains("new")));
        assert_eq!(loads.get(), 3);
    }

    #[test]
    fn tag_cache_leaves_provisional_and_continuously_stale_reads_uncached() {
        let cache = LockFreeTagCache::new();
        let generation = Cell::new(0);
        let query = |resolve: fn(&Cell<u64>) -> Option<BTreeSet<String>>| {
            cached_tag_lookup(
                &cache,
                1,
                || generation.get(),
                TagCacheKind::Resolved,
                "item",
                "c:test",
                || resolve(&generation),
            )
        };
        assert!(query(|_| Some(BTreeSet::new())).is_some());
        assert!(cache.snapshot.load().is_none());
        generation.set(1);
        assert!(
            query(|epoch| {
                epoch.set(epoch.get() + 1);
                Some(BTreeSet::new())
            })
            .is_none()
        );
        assert!(cache.snapshot.load().is_none());
    }

    #[test]
    fn block_id_bitset_and_reload_invalidation() {
        let cache = LockFreeTagCache::new();
        let generation = Cell::new(2);
        let loads = Cell::new(0);
        let lookup = || {
            resolve_block_ids_cached(
                &cache,
                7,
                || generation.get(),
                "minecraft:leaves",
                || {
                    let n = loads.get();
                    loads.set(n + 1);
                    if n == 0 {
                        Some(BlockIdBitset::from_ids([0, 63, 64, 513]))
                    } else {
                        Some(BlockIdBitset::from_ids([1024]))
                    }
                },
            )
        };
        assert!(lookup().is_some_and(|first| {
            !first.is_empty()
                && first.contains(0)
                && first.contains(63)
                && first.contains(64)
                && first.contains(513)
                && !first.contains(65)
                && !first.contains(1024)
        }));
        assert_eq!(loads.get(), 1);

        // Cached hit at same generation.
        assert!(lookup().is_some_and(|cached| cached.contains(513)));
        assert_eq!(loads.get(), 1);

        // Reload bumps generation and invalidates bitset cache.
        generation.set(3);
        assert!(
            lookup().is_some_and(|reloaded| !reloaded.contains(513) && reloaded.contains(1024))
        );
        assert_eq!(loads.get(), 2);
    }
}
