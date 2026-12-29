//! Cached archive reads and saved Backpacks state.
use moddedmc_api::content::World;
use std::sync::{Arc, LazyLock};

use super::{HOST, KEY, NS, Store, TrackedMap, single_item_id};

#[derive(Clone, Copy, Default)]
pub(super) struct StoreFlags {
    pub(super) has_bags: bool,
    pub(super) has_placed: bool,
    pub(super) has_sleeping: bool,
    pub(super) has_everlasting: bool,
    pub(super) has_magnet: bool,
    pub(super) has_pickup: bool,
    pub(super) has_feeding: bool,
    pub(super) has_alchemy: bool,
    pub(super) has_pump: bool,
    pub(super) has_xp_pump: bool,
    pub(super) has_refill: bool,
    pub(super) has_processing: bool,
    pub(super) has_cooking: bool,
}

pub(super) struct CachedStore {
    pub(super) bytes: Vec<u8>,
    pub(super) store: Arc<Store>,
    flags: StoreFlags,
}

fn compute_store_flags(store: &Store) -> StoreFlags {
    let mut flags = StoreFlags {
        has_bags: !store.bags.is_empty(),
        has_placed: !store.placed.is_empty(),
        has_sleeping: !store.sleeping.is_empty(),
        ..StoreFlags::default()
    };
    for bag in store.bags.values() {
        let valid = bag.valid();
        for stack in bag.upgrades.iter().flatten() {
            let Some(id) = single_item_id(stack) else {
                continue;
            };
            let Some(name) = id.strip_prefix(NS) else {
                continue;
            };
            match name {
                "everlasting_upgrade" if valid => flags.has_everlasting = true,
                "magnet_upgrade" | "advanced_magnet_upgrade" => flags.has_magnet = true,
                "pickup_upgrade" | "advanced_pickup_upgrade" => flags.has_pickup = true,
                "feeding_upgrade" | "advanced_feeding_upgrade" => flags.has_feeding = true,
                "alchemy_upgrade" | "advanced_alchemy_upgrade" => flags.has_alchemy = true,
                "pump_upgrade" | "advanced_pump_upgrade" => flags.has_pump = true,
                "xp_pump_upgrade" => flags.has_xp_pump = true,
                "refill_upgrade" | "advanced_refill_upgrade" => flags.has_refill = true,
                "battery_upgrade"
                | "tank_upgrade"
                | "compacting_upgrade"
                | "advanced_compacting_upgrade"
                | "void_upgrade"
                | "advanced_void_upgrade" => flags.has_processing = true,
                "smelting_upgrade"
                | "auto_smelting_upgrade"
                | "smoking_upgrade"
                | "auto_smoking_upgrade"
                | "blasting_upgrade"
                | "auto_blasting_upgrade" => {
                    flags.has_processing = true;
                    flags.has_cooking = true;
                }
                _ => {}
            }
        }
    }
    flags
}

static EMPTY_STORE: LazyLock<Arc<Store>> = LazyLock::new(|| Arc::new(Store::default()));

pub(super) static STORE_CACHE: TrackedMap<usize, CachedStore> = TrackedMap::new();

fn with_cached_entry<R>(
    world: World<'_>,
    f: impl FnOnce(&Arc<Store>, StoreFlags) -> R,
) -> Option<R> {
    let host = HOST.get()?;
    let key = *KEY.get()?;
    let Some(bytes) = host.saved.read(&world, key) else {
        if STORE_CACHE.has_entries()
            && let Ok(mut cache) = STORE_CACHE.lock()
        {
            cache.remove(&world.id());
        }
        return Some(f(&EMPTY_STORE, StoreFlags::default()));
    };
    if let Ok(cache) = STORE_CACHE.lock()
        && let Some(entry) = cache.get(&world.id())
        && entry.bytes == bytes
    {
        return Some(f(&entry.store, entry.flags));
    }
    let store = Arc::new(Store::decode(&bytes)?);
    let flags = compute_store_flags(&store);
    let result = f(&store, flags);
    if let Ok(mut cache) = STORE_CACHE.lock() {
        cache.insert(
            world.id(),
            CachedStore {
                bytes,
                store,
                flags,
            },
        );
    }
    Some(result)
}

pub(super) fn with_cached_store<R>(world: World<'_>, f: impl FnOnce(&Store) -> R) -> Option<R> {
    with_cached_entry(world, |store, _| f(store))
}

pub(super) fn store_flags(world: World<'_>) -> StoreFlags {
    with_cached_entry(world, |_, flags| flags).unwrap_or_default()
}

pub(super) fn read_shared(world: World<'_>) -> Option<Arc<Store>> {
    with_cached_entry(world, |store, _| Arc::clone(store))
}

pub(super) fn decode_cached(world: World<'_>, bytes: &[u8]) -> Option<Arc<Store>> {
    if let Ok(cache) = STORE_CACHE.lock()
        && let Some(entry) = cache.get(&world.id())
        && entry.bytes == bytes
    {
        return Some(Arc::clone(&entry.store));
    }
    let store = Arc::new(Store::decode(bytes)?);
    let flags = compute_store_flags(&store);
    if let Ok(mut cache) = STORE_CACHE.lock() {
        cache.insert(
            world.id(),
            CachedStore {
                bytes: bytes.to_vec(),
                store: Arc::clone(&store),
                flags,
            },
        );
    }
    Some(store)
}

pub(super) fn read(world: World<'_>) -> Option<Store> {
    with_cached_store(world, Clone::clone)
}
pub(super) fn write(world: World<'_>, store: &Store) -> bool {
    let Some(host) = HOST.get() else {
        return false;
    };
    let Some(&key) = KEY.get() else {
        return false;
    };
    store.encode().is_some_and(|bytes| {
        let ok = host
            .saved
            .commit(&world, key, &bytes)
            .unwrap_or_else(|| host.saved.write(&world, key, &bytes));
        if ok && let Ok(mut cache) = STORE_CACHE.lock() {
            cache.insert(
                world.id(),
                CachedStore {
                    bytes,
                    flags: compute_store_flags(store),
                    store: Arc::new(store.clone()),
                },
            );
        }
        ok
    })
}
