use std::sync::{LazyLock, OnceLock};

use fastnbt::Value;

use crate::{
    blocks::Storage,
    filters,
    inventory::{Compound, Inventory, decode_stack},
    stack_upgrades,
};

pub(crate) const BASIC: &str = "sophisticatedstorage:void_upgrade";
pub(crate) const ADVANCED: &str = "sophisticatedstorage:advanced_void_upgrade";
pub(crate) const MODE: &str = "void_type";
pub(crate) const WORK_IN_GUI: &str = "should_work_in_gui";
static ALLOW_LIST: LazyLock<Compound> =
    LazyLock::new(|| Compound::from([("is_allow_list".into(), Value::Byte(1))]));
static BLOCK_LIST: LazyLock<Compound> = LazyLock::new(Compound::new);
static CONFIG: OnceLock<VoidConfig> = OnceLock::new();

#[derive(Clone, Copy)]
struct VoidConfig {
    basic: bool,
    advanced: bool,
}

impl Default for VoidConfig {
    fn default() -> Self {
        Self {
            basic: true,
            advanced: true,
        }
    }
}

impl VoidConfig {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let object = json.as_object()?;
        let flag = |key| match object.get(key) {
            None => Some(true),
            Some(value) => value.as_bool(),
        };
        Some(Self {
            basic: flag("voidAlwaysEnabled")?,
            advanced: flag("advancedVoidAlwaysEnabled")?,
        })
    }
}

pub(crate) fn configure() {
    CONFIG.get_or_init(
        || match std::fs::read(moddedmc_api::data_dir().join("void.json")) {
            Ok(bytes) => VoidConfig::parse(&bytes).unwrap_or_else(|| {
                moddedmc_api::warn("Storage: invalid void.json; using release defaults");
                VoidConfig::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => VoidConfig::default(),
            Err(_) => {
                moddedmc_api::warn("Storage: cannot read void.json; using release defaults");
                VoidConfig::default()
            }
        },
    );
}

pub(crate) fn always_enabled(id: &str) -> bool {
    let config = CONFIG.get().copied().unwrap_or_default();
    if id == ADVANCED {
        config.advanced
    } else {
        config.basic
    }
}

/// A saved Always selection becomes slot overflow when that tier disallows it.
/// Keep the saved setting intact until the player explicitly changes the mode.
pub(crate) fn effective_mode<'a>(
    settings: &'a Compound,
    default: &'a str,
    always: bool,
) -> &'a str {
    let mode = filters::string(settings, MODE, default);
    if mode == "always" && !always {
        "slot_overflow"
    } else {
        mode
    }
}

pub(crate) fn next_mode(settings: &Compound, default: &str, always: bool) -> &'static str {
    match effective_mode(settings, default, always) {
        "always" => "slot_overflow",
        "slot_overflow" => "storage_overflow",
        _ if always => "always",
        _ => "slot_overflow",
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Insertion {
    Stored(usize),
    Voided,
}

impl Insertion {
    pub(crate) fn slot(self) -> usize {
        match self {
            Self::Stored(slot) => slot,
            Self::Voided => 0,
        }
    }
}

pub(crate) fn label(id: &str) -> Option<&'static str> {
    match id {
        BASIC => Some("Void Upgrade"),
        ADVANCED => Some("Advanced Void Upgrade"),
        _ => None,
    }
}

pub(crate) fn default_mode(storage: &Storage) -> &'static str {
    if storage.is_limited() {
        "slot_overflow"
    } else {
        "always"
    }
}

pub(crate) fn defaults(storage: &Storage) -> &'static Compound {
    if storage.is_limited() {
        &BLOCK_LIST
    } else {
        &ALLOW_LIST
    }
}

fn matches(
    inventory: &Inventory,
    storage: &Storage,
    stack: &Compound,
    mode: &str,
    gui: bool,
) -> bool {
    matches_where(inventory, storage, stack, mode, gui, |_| true)
}

fn matches_where(
    inventory: &Inventory,
    storage: &Storage,
    stack: &Compound,
    mode: &str,
    gui: bool,
    condition: impl Fn(&Compound) -> bool,
) -> bool {
    let Some(id) = filters::item_id(stack) else {
        return false;
    };
    stack_upgrades::installed(inventory.entity_data())
        .iter()
        .any(|entry| {
            let Value::Compound(upgrade) = entry else {
                return false;
            };
            let Some(upgrade_id) = filters::item_id(upgrade).filter(|id| label(id).is_some())
            else {
                return false;
            };
            let Some(slots) = filters::slot_count(upgrade_id) else {
                return false;
            };
            let settings = filters::settings(upgrade).unwrap_or_else(|| defaults(storage));
            let slots = filters::item_slots(slots, settings);
            if settings.get("enabled") == Some(&Value::Byte(0))
                || effective_mode(settings, default_mode(storage), always_enabled(upgrade_id))
                    != mode
                || gui && !filters::flag(settings, WORK_IN_GUI)
                || !condition(settings)
            {
                return false;
            }
            if settings.contains_key("is_allow_list") || storage.is_limited() {
                return filters::matches_filter(slots, settings, inventory, stack, id);
            }
            let mut settings = settings.clone();
            settings.insert("is_allow_list".into(), Value::Byte(1));
            filters::matches_filter(slots, &settings, inventory, stack, id)
        })
}

fn slot_overflow_match(inventory: &Inventory, storage: &Storage, stack: &Compound) -> bool {
    let Some(id) = filters::item_id(stack) else {
        return false;
    };
    matches_where(
        inventory,
        storage,
        stack,
        "slot_overflow",
        false,
        |settings| {
            // The original checks both full and partial stacks of the same item,
            // independently of the filter's primary match (item, mod or tags).
            inventory.any_stack(|sample| {
                filters::item_id(sample) == Some(id)
                    && filters::matches_sample(settings, stack, id, sample)
            })
        },
    )
}

pub(crate) fn gui(inventory: &Inventory, storage: &Storage, bytes: &[u8]) -> bool {
    decode_stack(bytes).is_some_and(|stack| matches(inventory, storage, &stack, "always", true))
}

pub(crate) fn insert_slot(
    inventory: &mut Inventory,
    storage: &Storage,
    slot: usize,
    bytes: &[u8],
    limit: u32,
    existing_only: bool,
) -> Option<(i32, bool)> {
    let stack = decode_stack(bytes)?;
    let same_slot = inventory.stack_matches(slot, &stack);
    let id = filters::item_id(&stack)?;
    if existing_only
        && !same_slot
        && crate::locking::reserved(inventory.entity_data(), slot) != Some(id)
    {
        return None;
    }
    let slot_overflow = matches(inventory, storage, &stack, "slot_overflow", false);
    let storage_overflow = matches(inventory, storage, &stack, "storage_overflow", false);
    if matches(inventory, storage, &stack, "always", false)
        || (slot_overflow && inventory.contains_full(&stack, limit))
        || (inventory.empty_slot(slot)
            && crate::locking::reserved(inventory.entity_data(), slot)
                .is_none_or(|reserved| reserved == id)
            && slot_overflow_match(inventory, storage, &stack))
        || (storage_overflow
            && inventory.contains_full(&stack, limit)
            && !inventory.has_space(&stack, limit))
    {
        return Some((0, false));
    }
    let remaining = inventory.insert_slot(slot, bytes, limit, existing_only)?;
    let void_rest = remaining != 0
        && ((same_slot && slot_overflow)
            || (inventory.contains_full(&stack, limit)
                && (slot_overflow || (storage_overflow && !inventory.has_space(&stack, limit)))));
    Some((if void_rest { 0 } else { remaining }, true))
}

pub(crate) fn insert(
    inventory: &mut Inventory,
    storage: &Storage,
    bytes: &[u8],
    limit: u32,
) -> Option<Insertion> {
    let stack = decode_stack(bytes)?;
    if matches(inventory, storage, &stack, "always", false)
        || (inventory.contains_full(&stack, limit)
            && matches(inventory, storage, &stack, "slot_overflow", false))
    {
        return Some(Insertion::Voided);
    }
    let void_empty = slot_overflow_match(inventory, storage, &stack);
    let (last, remaining) = inventory.insert_with_void(bytes, limit, void_empty)?;
    if remaining == 0
        || (inventory.contains_full(&stack, limit)
            && (matches(inventory, storage, &stack, "slot_overflow", false)
                || (matches(inventory, storage, &stack, "storage_overflow", false)
                    && !inventory.has_space(&stack, limit))))
    {
        Some(last.map_or(Insertion::Voided, Insertion::Stored))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configuration_is_independent_for_each_tier() {
        let config = VoidConfig::parse(br#"{"voidAlwaysEnabled":false}"#).unwrap();
        assert!(!config.basic);
        assert!(config.advanced);
        let config = VoidConfig::parse(br#"{"advancedVoidAlwaysEnabled":false}"#).unwrap();
        assert!(config.basic);
        assert!(!config.advanced);
        assert!(VoidConfig::parse(br#"{"voidAlwaysEnabled":"false"}"#).is_none());
    }

    #[test]
    fn overflow_only_policy_applies_to_saved_always_and_cycles() {
        let settings = Compound::from([(MODE.into(), Value::String("always".into()))]);
        assert_eq!(effective_mode(&settings, "always", false), "slot_overflow");
        assert_eq!(
            effective_mode(&Compound::new(), "always", false),
            "slot_overflow"
        );
        assert_eq!(next_mode(&settings, "always", false), "storage_overflow");
        let overflow = Compound::from([(MODE.into(), Value::String("storage_overflow".into()))]);
        assert_eq!(next_mode(&overflow, "always", false), "slot_overflow");
        assert_eq!(next_mode(&overflow, "always", true), "always");
        assert_eq!(filters::string(&settings, MODE, ""), "always");
    }
}
