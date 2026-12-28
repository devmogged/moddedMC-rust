mod policy;
pub(crate) use policy::{FilterKind, ListMode, Policy, Primary, VoidMode};

use std::sync::{LazyLock, OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    crafting::{Finish, Finished},
    items::{self, Item},
    tags,
};

use crate::{
    compacting, feeding,
    inventory::{Compound, Inventory, decode_stack},
    magnets, release_settings as release, stack_upgrades, voiding,
};

pub(crate) const FILTER: &str = "sophisticatedstorage:filter_upgrade";
pub(crate) const ADVANCED_FILTER: &str = "sophisticatedstorage:advanced_filter_upgrade";

const SETTINGS: &str = "sophisticatedstorage:filter_settings";
const DATA: &str = "minecraft:custom_data";
const DAMAGE: &str = "minecraft:damage";
static DEFAULT_SETTINGS: LazyLock<Compound> = LazyLock::new(Compound::new);
pub(crate) const MAX_FILTER_SLOTS: usize = 20;
const CONFIG_FILES: [(&str, SlotConfig); 6] = [
    (
        "filter.json",
        SlotConfig::new(
            release::FILTER_UPGRADE.0,
            release::ADVANCED_FILTER_UPGRADE.0,
        ),
    ),
    (
        "compacting.json",
        SlotConfig::new(
            release::COMPACTING_UPGRADE.0,
            release::ADVANCED_COMPACTING_UPGRADE.0,
        ),
    ),
    (
        "magnet.json",
        SlotConfig::new(
            release::MAGNET_UPGRADE.0,
            release::ADVANCED_MAGNET_UPGRADE.0,
        ),
    ),
    (
        "pickup.json",
        SlotConfig::new(
            release::PICKUP_UPGRADE.0,
            release::ADVANCED_PICKUP_UPGRADE.0,
        ),
    ),
    (
        "void.json",
        SlotConfig::new(release::VOID_UPGRADE.0, release::ADVANCED_VOID_UPGRADE.0),
    ),
    (
        "feeding.json",
        SlotConfig::new(
            release::FEEDING_UPGRADE.0,
            release::ADVANCED_FEEDING_UPGRADE.0,
        ),
    ),
];
static SLOT_CONFIG: OnceLock<[SlotConfig; CONFIG_FILES.len()]> = OnceLock::new();

#[derive(Clone, Copy)]
struct SlotConfig {
    basic: usize,
    advanced: usize,
}

impl SlotConfig {
    const fn new(basic: usize, advanced: usize) -> Self {
        Self { basic, advanced }
    }

    fn parse(self, bytes: &[u8]) -> Option<Self> {
        let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let object = json.as_object()?;
        let count = |key, default| match object.get(key) {
            None => Some(default),
            Some(value) => usize::try_from(value.as_u64()?)
                .ok()
                .filter(|n| (1..=MAX_FILTER_SLOTS).contains(n)),
        };
        Some(Self {
            basic: count("filterSlots", self.basic)?,
            advanced: count("advancedFilterSlots", self.advanced)?,
        })
    }
}

pub(crate) fn configure() {
    SLOT_CONFIG.get_or_init(|| {
        CONFIG_FILES.map(|(file, defaults)| {
            match std::fs::read(moddedmc_api::data_dir().join(file)) {
                Ok(bytes) => defaults.parse(&bytes).unwrap_or_else(|| {
                    moddedmc_api::warn(&format!(
                        "Storage: invalid filter slot counts in {file}; using release defaults"
                    ));
                    defaults
                }),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => defaults,
                Err(_) => {
                    moddedmc_api::warn(&format!(
                        "Storage: cannot read {file}; using release filter slot defaults"
                    ));
                    defaults
                }
            }
        })
    });
}

#[derive(Clone, Copy)]
pub(crate) enum Transfer {
    Input,
    Output,
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (id, name, model) in [
        (FILTER, "Filter Upgrade", "minecraft:item/hopper"),
        (
            ADVANCED_FILTER,
            "Advanced Filter Upgrade",
            "minecraft:item/comparator",
        ),
        (
            compacting::BASIC,
            "Compacting Upgrade",
            "minecraft:block/piston_inventory",
        ),
        (
            compacting::ADVANCED,
            "Advanced Compacting Upgrade",
            "minecraft:block/sticky_piston_inventory",
        ),
    ] {
        items.add_item(
            registry,
            &Item {
                id,
                display_name: name,
                carrier: "minecraft:paper",
                model,
            },
        )?;
    }
    Ok(())
}

pub(crate) fn advanced_recipe(recipe: &Finish<'_>) -> Option<Finished> {
    let (source, destination) = match recipe.recipe {
        ADVANCED_FILTER => (FILTER, ADVANCED_FILTER),
        compacting::ADVANCED => (compacting::BASIC, compacting::ADVANCED),
        _ => return None,
    };
    let input = recipe.grid.iter().find_map(|item| {
        let stack = decode_stack(item)?;
        (item_id(&stack) == Some(source)).then_some(stack)
    })?;
    let mut output = decode_stack(recipe.result)?;
    if item_id(&output) != Some(destination) {
        return None;
    }
    if let Some(components) = input.get("components") {
        output.insert("components".into(), components.clone());
    }
    let result = fastnbt::to_bytes(&output).ok()?;
    (result.len() <= moddedmc_api::stacks::MAX_STACK_BYTES).then_some(Finished {
        result,
        remainders: Vec::new(),
    })
}

pub(crate) fn slot_count(id: &str) -> Option<usize> {
    let family = match id {
        FILTER | ADVANCED_FILTER => 0,
        compacting::BASIC | compacting::ADVANCED => 1,
        magnets::BASIC | magnets::ADVANCED => 2,
        magnets::CONTACT | magnets::ADVANCED_CONTACT => 3,
        voiding::BASIC | voiding::ADVANCED => 4,
        feeding::BASIC | feeding::ADVANCED => 5,
        _ => return None,
    };
    let config = SLOT_CONFIG
        .get()
        .map_or(CONFIG_FILES[family].1, |configs| configs[family]);
    Some(if advanced(id) {
        config.advanced
    } else {
        config.basic
    })
}

pub(crate) fn advanced(id: &str) -> bool {
    matches!(
        id,
        ADVANCED_FILTER
            | compacting::ADVANCED
            | voiding::ADVANCED
            | magnets::ADVANCED
            | magnets::ADVANCED_CONTACT
            | feeding::ADVANCED
    )
}

/// Core retains existing item samples when the configured count shrinks. Its
/// item container contents extend through the last nonempty slot. The bound
/// here is the largest supported filter configuration, not a raw NBT index.
pub(crate) fn item_slots(configured: usize, settings: &Compound) -> usize {
    item_slots_bounded(configured, settings, MAX_FILTER_SLOTS)
}

pub(crate) fn item_slots_bounded(configured: usize, settings: &Compound, maximum: usize) -> usize {
    compound(settings, "filter_items")
        .into_iter()
        .flat_map(Compound::iter)
        .filter_map(|(key, value)| {
            let index = key.parse::<usize>().ok()?;
            if index >= maximum || index.to_string() != *key {
                return None;
            }
            let Value::Compound(stack) = value else {
                return None;
            };
            let id = item_id(stack)?;
            (id != "minecraft:air" && !id.is_empty()).then_some(index + 1)
        })
        .max()
        .unwrap_or(0)
        .max(configured)
}

pub(crate) fn item_id(stack: &Compound) -> Option<&str> {
    match stack.get("id")? {
        Value::String(id) => Some(id),
        _ => None,
    }
}

pub(crate) fn compound<'a>(data: &'a Compound, key: &str) -> Option<&'a Compound> {
    match data.get(key)? {
        Value::Compound(value) => Some(value),
        _ => None,
    }
}

pub(crate) fn settings(stack: &Compound) -> Option<&Compound> {
    compound(compound(compound(stack, "components")?, DATA)?, SETTINGS)
}

pub(crate) fn string<'a>(data: &'a Compound, field: &str, default: &'a str) -> &'a str {
    match data.get(field) {
        Some(Value::String(value)) => value,
        _ => default,
    }
}

pub(crate) fn flag(data: &Compound, field: &str) -> bool {
    matches!(data.get(field), Some(Value::Byte(value)) if *value != 0)
}

pub(crate) fn settings_mut(stack: &mut Compound) -> Option<&mut Compound> {
    let components = make_compound(stack, "components")?;
    let custom_data = make_compound(components, DATA)?;
    make_compound(custom_data, SETTINGS)
}

pub(crate) fn make_compound<'a>(data: &'a mut Compound, key: &str) -> Option<&'a mut Compound> {
    match data
        .entry(key.into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    {
        Value::Compound(value) => Some(value),
        _ => None,
    }
}

pub(crate) fn tag_keys(settings: &Compound) -> &[Value] {
    match settings.get("tag_keys") {
        Some(Value::List(keys)) => keys,
        _ => &[],
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Admission {
    Unfiltered,
    Filtered,
    Refused,
}

pub(crate) fn allows(inventory: &Inventory, stack: &[u8], transfer: Transfer) -> bool {
    admission(inventory, stack, transfer) != Admission::Refused
}

/// Distinguish an actual configured route from the ordinary permissive fallback.
pub(crate) fn admission(inventory: &Inventory, stack: &[u8], transfer: Transfer) -> Admission {
    let active = stack_upgrades::installed(inventory.entity_data())
        .iter()
        .filter_map(|value| {
            let Value::Compound(upgrade) = value else {
                return None;
            };
            let id = item_id(upgrade)?;
            if !matches!(id, FILTER | ADVANCED_FILTER) {
                return None;
            }
            let slots = slot_count(id)?;
            let config = settings(upgrade).unwrap_or(&DEFAULT_SETTINGS);
            if config.get("enabled") == Some(&Value::Byte(0)) {
                return None;
            }
            let direction = string(config, "direction", "both");
            if !matches!(
                (transfer, direction),
                (_, "both") | (Transfer::Input, "input") | (Transfer::Output, "output")
            ) {
                return None;
            }
            Some((
                item_slots(slots, config),
                config,
                FilterKind::Contents.resolve(config),
            ))
        })
        .collect::<Vec<_>>();
    if active.is_empty() {
        return Admission::Unfiltered;
    }

    let Some(stack) = decode_stack(stack) else {
        return Admission::Refused;
    };
    let Some(id) = item_id(&stack) else {
        return Admission::Refused;
    };
    let allows = |&(slots, config, policy): &(_, _, Policy)| {
        policy.matches_filter(slots, config, inventory, &stack, id)
    };
    let accepted = if active
        .iter()
        .any(|(_, _, policy)| policy.list != ListMode::Allow)
    {
        active.iter().all(allows)
    } else {
        active.iter().any(allows)
    };
    if accepted {
        Admission::Filtered
    } else {
        Admission::Refused
    }
}

impl Policy {
    pub(crate) fn matches_filter(
        self,
        slots: usize,
        config: &Compound,
        inventory: &Inventory,
        stack: &Compound,
        id: &str,
    ) -> bool {
        if self.list == ListMode::Storage {
            return inventory.any_stack(|sample| matches_sample(config, stack, id, sample))
                || crate::memory::matches_contents(inventory.entity_data(), stack)
                || crate::locking::reserves_item(inventory.entity_data(), id);
        }
        let matched = if self.primary == Primary::Tags {
            let Some(tags) = tags::require().ok() else {
                return false;
            };
            let mut matches = tag_keys(config).iter().filter_map(|value| {
                let Value::String(key) = value else {
                    return None;
                };
                Some(tags.contains("item", key, id))
            });
            if self.any_tag {
                matches.any(|found| found)
            } else {
                matches.all(|found| found)
            }
        } else {
            compound(config, "filter_items").is_some_and(|samples| {
                (0..slots).any(|slot| {
                    compound(samples, &slot.to_string())
                        .is_some_and(|sample| matches_sample(config, stack, id, sample))
                })
            })
        };
        self.allows(matched)
    }
}

pub(crate) fn matches_sample(
    config: &Compound,
    stack: &Compound,
    id: &str,
    sample: &Compound,
) -> bool {
    let Some(sample_id) = item_id(sample) else {
        return false;
    };
    let matches_primary = match Primary::read(config) {
        Primary::Mod => {
            id.split_once(':').map(|(ns, _)| ns) == sample_id.split_once(':').map(|(ns, _)| ns)
        }
        _ => id == sample_id,
    };
    if !matches_primary {
        return false;
    }
    let left = compound(stack, "components");
    let right = compound(sample, "components");
    let durability = |data: Option<&Compound>| match data.and_then(|data| data.get(DAMAGE)) {
        Some(Value::Int(value)) => *value,
        _ => 0,
    };
    if flag(config, "match_durability") && durability(left) != durability(right) {
        return false;
    }
    if !flag(config, "match_components") {
        return true;
    }
    let includes = |a: Option<&Compound>, b: Option<&Compound>| {
        a.into_iter()
            .flatten()
            .all(|(name, value)| name == DAMAGE || b.and_then(|data| data.get(name)) == Some(value))
    };
    includes(left, right) && includes(right, left)
}
