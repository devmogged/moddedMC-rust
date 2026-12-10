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
    magnets, stack_upgrades, voiding,
};

pub(crate) const FILTER: &str = "sophisticatedstorage:filter_upgrade";
pub(crate) const ADVANCED_FILTER: &str = "sophisticatedstorage:advanced_filter_upgrade";

const SETTINGS: &str = "sophisticatedstorage:filter_settings";
const DATA: &str = "minecraft:custom_data";
const DAMAGE: &str = "minecraft:damage";
static DEFAULT_SETTINGS: LazyLock<Compound> = LazyLock::new(Compound::new);
pub(crate) const MAX_FILTER_SLOTS: usize = 20;
const CONFIG_FILES: [&str; 6] = [
    "filter.json",
    "compacting.json",
    "magnet.json",
    "pickup.json",
    "void.json",
    "feeding.json",
];
static SLOT_CONFIG: OnceLock<[SlotConfig; CONFIG_FILES.len()]> = OnceLock::new();

#[derive(Clone, Copy)]
struct SlotConfig {
    basic: usize,
    advanced: usize,
}

impl Default for SlotConfig {
    fn default() -> Self {
        Self {
            basic: 9,
            advanced: 16,
        }
    }
}

impl SlotConfig {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let object = json.as_object()?;
        let count = |key, default| match object.get(key) {
            None => Some(default),
            Some(value) => usize::try_from(value.as_u64()?)
                .ok()
                .filter(|n| (1..=MAX_FILTER_SLOTS).contains(n)),
        };
        Some(Self {
            basic: count("filterSlots", 9)?,
            advanced: count("advancedFilterSlots", 16)?,
        })
    }
}

pub(crate) fn configure() {
    SLOT_CONFIG.get_or_init(|| {
        CONFIG_FILES.map(
            |file| match std::fs::read(moddedmc_api::data_dir().join(file)) {
                Ok(bytes) => SlotConfig::parse(&bytes).unwrap_or_else(|| {
                    moddedmc_api::warn(&format!(
                        "Storage: invalid filter slot counts in {file}; using release defaults"
                    ));
                    SlotConfig::default()
                }),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => SlotConfig::default(),
                Err(_) => {
                    moddedmc_api::warn(&format!(
                        "Storage: cannot read {file}; using release filter slot defaults"
                    ));
                    SlotConfig::default()
                }
            },
        )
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
        .map_or_else(SlotConfig::default, |configs| configs[family]);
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

fn invalid_contents_mode(data: &Compound) -> bool {
    flag(data, "filter_by_storage") && string(data, "primary_match", "item") == "tags"
}

/// Tag matching has only allow/block modes. Repair combinations saved by older
/// editors using the same storage-to-allow transition as the released UI.
pub(crate) fn normalize_contents_mode(data: &mut Compound) {
    if invalid_contents_mode(data) {
        data.insert("filter_by_storage".into(), Value::Byte(0));
        data.insert("is_allow_list".into(), Value::Byte(1));
    }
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

pub(crate) fn any_tag(settings: &Compound) -> bool {
    settings.get("match_any_tag") != Some(&Value::Byte(0))
}

pub(crate) fn allows(inventory: &Inventory, stack: &[u8], transfer: Transfer) -> bool {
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
            Some((item_slots(slots, config), config))
        })
        .collect::<Vec<_>>();
    if active.is_empty() {
        return true;
    }

    let Some(stack) = decode_stack(stack) else {
        return false;
    };
    let Some(id) = item_id(&stack) else {
        return false;
    };
    let allows = |&(slots, config)| matches_filter(slots, config, inventory, &stack, id);
    if active.iter().any(|(_, config)| !allow_list(config)) {
        active.iter().all(allows)
    } else {
        active.iter().any(allows)
    }
}

pub(crate) fn matches_filter(
    slots: usize,
    config: &Compound,
    inventory: &Inventory,
    stack: &Compound,
    id: &str,
) -> bool {
    if flag(config, "filter_by_storage") && !invalid_contents_mode(config) {
        return inventory.any_stack(|sample| matches_sample(config, stack, id, sample))
            || crate::locking::reserves_item(inventory.entity_data(), id);
    }
    let matched = if string(config, "primary_match", "item") == "tags" {
        let Some(tags) = tags::require().ok() else {
            return false;
        };
        let mut matches = tag_keys(config).iter().filter_map(|value| {
            let Value::String(key) = value else {
                return None;
            };
            Some(tags.contains("item", key, id))
        });
        if any_tag(config) {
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
    matched == allow_list(config)
}

fn allow_list(config: &Compound) -> bool {
    flag(config, "is_allow_list") || invalid_contents_mode(config)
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
    let matches_primary = match string(config, "primary_match", "item") {
        "mod" => {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_count_configuration_is_independent_of_upgrade_tier() {
        let config = SlotConfig::parse(br#"{"filterSlots":20,"advancedFilterSlots":1}"#).unwrap();
        assert_eq!(config.basic, 20);
        assert_eq!(config.advanced, 1);
        assert!(!advanced(magnets::BASIC));
        assert!(advanced(magnets::ADVANCED));
        assert_eq!(SlotConfig::parse(b"{}").unwrap().advanced, 16);
        assert!(SlotConfig::parse(br#"{"filterSlots":0}"#).is_none());
        assert!(SlotConfig::parse(br#"{"advancedFilterSlots":21}"#).is_none());
    }

    #[test]
    fn saved_item_samples_extend_the_configured_count_but_direct_fluids_do_not() {
        let mut settings = fastnbt::nbt!({
            "filter_items": {"15": {"id": "minecraft:diamond", "count": 1i32}, "99": {"id": "minecraft:dirt"}},
            "filter_fluids": {"19": "minecraft:water"}
        });
        let Value::Compound(ref mut settings) = settings else {
            panic!("compound")
        };
        assert_eq!(item_slots(2, settings), 16);
        assert_eq!(item_slots(20, settings), 20);
        settings.remove("filter_items");
        assert_eq!(item_slots(2, settings), 2);
    }
}
