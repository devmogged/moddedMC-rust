//! Effective registry metadata, refreshed when the server reloads datapacks.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable,
    enchantments::{self, Enchantments, Entry},
    resources::{self, Resources},
    stacks::{self, ItemStacks, StacksExtension},
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

type Entries = Arc<[Entry]>;
static API: OnceLock<(Enchantments, Resources)> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();
static CACHE: Mutex<Option<(u64, Entries)>> = Mutex::new(None);
type ItemCache = (u64, HashMap<String, Entries>);
static ITEMS: Mutex<Option<ItemCache>> = Mutex::new(None);

pub fn require() -> Result<(), InterfaceUnavailable> {
    let stacks = stacks::require()?;
    stacks.require_extension(StacksExtension::Component)?;
    let _ = STACKS.set(stacks);
    let _ = API.set((enchantments::require()?, resources::require()?));
    Ok(())
}

pub fn entries() -> Option<Entries> {
    #[cfg(test)]
    if API.get().is_none() {
        return Some(test_entries());
    }
    let (enchantments, resources) = *API.get()?;
    let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    let generation = resources.generation();
    if generation == 0 {
        return None;
    }
    if let Some((cached_generation, entries)) = &*cache
        && *cached_generation == generation
    {
        return Some(Arc::clone(entries));
    }
    let entries: Entries = enchantments.snapshot(None)?.entries().into();
    // Do not publish a snapshot across concurrent datapack reloads.
    if resources.generation() != generation {
        return None;
    }
    *cache = Some((generation, Arc::clone(&entries)));
    Some(entries)
}

pub fn get<'a>(entries: &'a [Entry], id: &str) -> Option<&'a Entry> {
    entries.iter().find(|entry| entry.id == id)
}

/// Use the actual stack's effective enchantable component, including removals
/// and overrides. Registry defaults alone cannot describe a stack's patch.
pub fn stack_enchantability(stack: &HashMap<String, Value>) -> Option<i32> {
    #[cfg(test)]
    if STACKS.get().is_none() {
        if let Some(Value::Compound(components)) = stack.get("components") {
            if components.contains_key("!minecraft:enchantable") {
                return None;
            }
            if let Some(value) = components.get("minecraft:enchantable") {
                return enchantability_value(value);
            }
        }
        let Value::String(item) = stack.get("id")? else {
            return None;
        };
        return crate::legacy_enchantments::test_enchantability(item);
    }
    let bytes = fastnbt::to_bytes(stack).ok()?;
    let component = STACKS.get()?.component(&bytes, "minecraft:enchantable")?;
    let data = fastnbt::from_bytes::<HashMap<String, Value>>(&component).ok()?;
    enchantability_value(data.get("value")?)
}

fn enchantability_value(value: &Value) -> Option<i32> {
    let Value::Compound(fields) = value else {
        return None;
    };
    match fields.get("value")? {
        Value::Int(n) if *n > 0 => Some(*n),
        _ => None,
    }
}

/// Resolve the registry and item support predicates from one generation.
/// Bound the cache so arbitrary modded item IDs cannot grow it indefinitely.
pub fn for_item(item: &str) -> Option<Entries> {
    #[cfg(test)]
    if API.get().is_none() {
        return Some(crate::legacy_enchantments::test_registry(item));
    }
    let (enchantments, resources) = *API.get()?;
    let generation = resources.generation();
    if generation == 0 {
        return None;
    }
    let mut cache = ITEMS.lock().unwrap_or_else(PoisonError::into_inner);
    let (cached_generation, entries) = cache.get_or_insert_with(|| (generation, HashMap::new()));
    if *cached_generation != generation {
        *cached_generation = generation;
        entries.clear();
    }
    if let Some(found) = entries.get(item) {
        return Some(Arc::clone(found));
    }
    let found: Entries = enchantments.snapshot(Some(item))?.entries().into();
    if resources.generation() != generation {
        return None;
    }
    if entries.len() >= 64 {
        entries.clear();
    }
    entries.insert(item.to_owned(), Arc::clone(&found));
    Some(found)
}

pub fn minimum_cost(entry: &Entry, level: i32) -> i32 {
    let metadata = &entry.metadata;
    metadata.min_cost_base.wrapping_add(
        metadata
            .min_cost_per_level
            .wrapping_mul(level.wrapping_sub(1)),
    )
}

// A small deterministic registry fixture for the existing pure machine tests.
// Production always requires the host capability.
#[cfg(test)]
fn test_entries() -> Entries {
    use moddedmc_api::abi::{ENCHANTMENT_CURSE, EnchantmentMetadata};
    static FIXTURE: OnceLock<Entries> = OnceLock::new();
    Arc::clone(FIXTURE.get_or_init(|| {
        [
            ("minecraft:sharpness", 1, 11, false),
            ("minecraft:efficiency", 1, 10, false),
            ("minecraft:mending", 25, 25, false),
            ("minecraft:vanishing_curse", 25, 0, true),
            ("minecraft:binding_curse", 25, 0, true),
            ("cei_test:ordinary", 7, 3, false),
            ("cei_test:curse", 4, 2, true),
        ]
        .into_iter()
        .map(|(id, base, step, curse)| Entry {
            id: id.into(),
            metadata: EnchantmentMetadata {
                min_level: 1,
                max_level: 5,
                weight: 1,
                min_cost_base: base,
                min_cost_per_level: step,
                max_cost_base: 50,
                max_cost_per_level: 0,
                anvil_cost: 1,
                flags: if curse { ENCHANTMENT_CURSE } else { 0 },
            },
            exclusive: Vec::new(),
        })
        .collect::<Vec<_>>()
        .into()
    }))
}
