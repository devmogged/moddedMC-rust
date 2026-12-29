use std::sync::{LazyLock, OnceLock};

use fastnbt::Value;
use moddedmc_api::content::World;

use crate::{
    blocks::Storage,
    filters::{self, FilterKind, VoidMode},
    inventory::{Compound, Inventory, decode_stack},
    release_settings, stack_upgrades,
};

pub(crate) const BASIC: &str = "sophisticatedstorage:void_upgrade";
pub(crate) const ADVANCED: &str = "sophisticatedstorage:advanced_void_upgrade";
pub(crate) const WORK_IN_GUI: &str = "should_work_in_gui";
static DEFAULT_SETTINGS: LazyLock<Compound> = LazyLock::new(Compound::new);
static CONFIG: OnceLock<VoidConfig> = OnceLock::new();

#[derive(Clone, Copy)]
struct VoidConfig {
    basic: bool,
    advanced: bool,
}

impl Default for VoidConfig {
    fn default() -> Self {
        Self {
            basic: release_settings::VOID_UPGRADE.2,
            advanced: release_settings::ADVANCED_VOID_UPGRADE.2,
        }
    }
}

impl VoidConfig {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let object = json.as_object()?;
        let defaults = Self::default();
        let flag = |key, default| match object.get(key) {
            None => Some(default),
            Some(value) => value.as_bool(),
        };
        Some(Self {
            basic: flag("voidAlwaysEnabled", defaults.basic)?,
            advanced: flag("advancedVoidAlwaysEnabled", defaults.advanced)?,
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

pub(crate) fn kind(id: &str, limited: bool) -> FilterKind {
    FilterKind::Void {
        limited,
        always: always_enabled(id),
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

pub(crate) fn matches(
    inventory: &Inventory,
    storage: &Storage,
    stack: &Compound,
    mode: VoidMode,
    gui: bool,
) -> bool {
    matches_where(inventory, storage, stack, mode, gui, |_| true)
}

fn matches_where(
    inventory: &Inventory,
    storage: &Storage,
    stack: &Compound,
    mode: VoidMode,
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
            let settings = filters::settings(upgrade).unwrap_or(&DEFAULT_SETTINGS);
            let policy = kind(upgrade_id, storage.is_limited()).resolve(settings);
            let slots = filters::item_slots(slots, settings);
            if settings.get("enabled") == Some(&Value::Byte(0))
                || policy.void_mode != Some(mode)
                || gui && !filters::flag(settings, WORK_IN_GUI)
                || !condition(settings)
            {
                return false;
            }
            policy.matches_filter(slots, settings, inventory, stack, id)
        })
}

fn slot_overflow_match(inventory: &Inventory, storage: &Storage, stack: &Compound) -> bool {
    slot_overflow_match_with(inventory, storage, stack, false, |_, _| false)
}

pub(crate) fn installed(inventory: &Inventory) -> bool {
    stack_upgrades::installed(inventory.entity_data())
        .iter()
        .any(|entry| {
            matches!(entry, Value::Compound(stack)
            if filters::item_id(stack).and_then(label).is_some())
        })
}

fn slot_overflow_enabled(inventory: &Inventory, storage: &Storage) -> bool {
    stack_upgrades::installed(inventory.entity_data())
        .iter()
        .any(|entry| {
            let Value::Compound(upgrade) = entry else {
                return false;
            };
            let Some(id) = filters::item_id(upgrade).filter(|id| label(id).is_some()) else {
                return false;
            };
            let settings = filters::settings(upgrade).unwrap_or(&DEFAULT_SETTINGS);
            settings.get("enabled") != Some(&Value::Byte(0))
                && kind(id, storage.is_limited()).resolve(settings).void_mode
                    == Some(VoidMode::SlotOverflow)
        })
}

pub(crate) fn slot_overflow_match_with(
    inventory: &Inventory,
    storage: &Storage,
    stack: &Compound,
    gui: bool,
    additional: impl Fn(&Compound, &str) -> bool,
) -> bool {
    let Some(id) = filters::item_id(stack) else {
        return false;
    };
    matches_where(
        inventory,
        storage,
        stack,
        VoidMode::SlotOverflow,
        gui,
        |settings| {
            // The original checks both full and partial stacks of the same item,
            // independently of the filter's primary match (item, mod or tags).
            additional(settings, id)
                || inventory.any_stack(|sample| {
                    filters::item_id(sample) == Some(id)
                        && filters::matches_sample(settings, stack, id, sample)
                })
        },
    )
}

/// Ordinary number-key offers to empty projected rungs use Core's released
/// distinction, whether the compression range has already formed or not.
/// The same installed Void wrapper must pass the filter, GUI flag and tracker;
/// another wrapper cannot lend its settings.
pub(crate) fn empty_hotbar_slot_overflow(
    inventory: &Inventory,
    storage: &Storage,
    stack: &Compound,
    exact_full: impl Fn() -> bool,
    additional: impl Fn(&Compound, &str) -> bool,
) -> bool {
    let Some(id) = filters::item_id(stack) else {
        return false;
    };
    matches_where(
        inventory,
        storage,
        stack,
        VoidMode::SlotOverflow,
        true,
        |settings| {
            empty_hotbar_tracker_match(settings, &exact_full, || {
                additional(settings, id)
                    || inventory.any_stack(|sample| {
                        filters::item_id(sample) == Some(id)
                            && filters::matches_sample(settings, stack, id, sample)
                    })
            })
        },
    )
}

fn empty_hotbar_tracker_match(
    settings: &Compound,
    exact_full: impl FnOnce() -> bool,
    partial_or_full: impl FnOnce() -> bool,
) -> bool {
    if filters::flag(settings, "match_durability") && filters::flag(settings, "match_components") {
        exact_full()
    } else {
        partial_or_full()
    }
}

pub(crate) fn gui(inventory: &Inventory, storage: &Storage, bytes: &[u8]) -> bool {
    decode_stack(bytes)
        .is_some_and(|stack| matches(inventory, storage, &stack, VoidMode::Always, true))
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
    filters::item_id(&stack)?;
    let data = inventory.entity_data();
    if !crate::memory::allows(data, slot, &stack) {
        return None;
    }
    let matches_memory = crate::locking::matches_reserved(data, slot, &stack);
    let reserved = crate::locking::reserved(data, slot).is_some();
    if (reserved || (existing_only && !same_slot)) && !matches_memory {
        return None;
    }
    let slot_overflow = matches(inventory, storage, &stack, VoidMode::SlotOverflow, false);
    let storage_overflow = matches(inventory, storage, &stack, VoidMode::StorageOverflow, false);
    if matches(inventory, storage, &stack, VoidMode::Always, false)
        || (slot_overflow && inventory.contains_full(&stack, limit))
        || (inventory.empty_slot(slot)
            && (!reserved || matches_memory)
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
    let (last, remaining) = offer(inventory, storage, bytes, limit)?;
    (remaining == 0).then_some(last.map_or(Insertion::Voided, Insertion::Stored))
}

/// Keep the exact unpaid remainder for cursor offers. Ordinary automation can
/// still require the entire offer to fit through the same released policy.
pub(crate) fn offer(
    inventory: &mut Inventory,
    storage: &Storage,
    bytes: &[u8],
    limit: u32,
) -> Option<(Option<usize>, i32)> {
    quote_offer(inventory, storage, bytes, limit, |inventory, stack| {
        let void_empty = slot_overflow_match(inventory, storage, stack);
        inventory.insert_with_void(bytes, limit, void_empty)
    })
}

fn ordered_stash_callbacks(
    inventory: &Inventory,
    storage: &Storage,
    local_carried: bool,
    canonical_ordered: bool,
) -> bool {
    crate::compacting::active(inventory)
        && (slot_overflow_enabled(inventory, storage)
            || ((local_carried || canonical_ordered)
                && !installed(inventory)
                && !crate::locking::is_locked(inventory.entity_data())))
}

/// This additional route is private to a local unlocked ordinary carrier
/// with exactly one basic Compacting and one enabled Advanced Void wrapper
/// in its explicitly authored exact-component Always allowlist mode.
fn local_carried_single_always(
    inventory: &Inventory,
    storage: &Storage,
    local_carried: bool,
) -> bool {
    if !local_carried || crate::locking::is_locked(inventory.entity_data()) {
        return false;
    }
    let installed = stack_upgrades::installed(inventory.entity_data());
    if installed.len() != 2
        || !installed.iter().any(|entry| {
            matches!(entry, Value::Compound(upgrade)
                if filters::item_id(upgrade) == Some(crate::compacting::BASIC))
        })
    {
        return false;
    }
    let mut voids = installed.iter().filter_map(|entry| {
        let Value::Compound(upgrade) = entry else {
            return None;
        };
        let id = filters::item_id(upgrade).filter(|id| label(id).is_some())?;
        Some((id, upgrade))
    });
    let Some((id, upgrade)) = voids.next() else {
        return false;
    };
    let Some(settings) = filters::settings(upgrade) else {
        return false;
    };
    id == ADVANCED
        && voids.next().is_none()
        && matches!(settings.get("enabled"), None | Some(Value::Byte(1)))
        && filters::string(settings, "void_type", "") == "always"
        && settings.get("is_allow_list") == Some(&Value::Byte(1))
        && settings.get("match_components") == Some(&Value::Byte(1))
        && matches!(settings.get("filter_items"), Some(Value::Compound(_)))
        && kind(id, storage.is_limited()).resolve(settings).void_mode == Some(VoidMode::Always)
}

/// The ordinary stash offer and canonical carried stash pay the same trial.
/// Slot Overflow must observe the contents left by each paid compactor callback.
/// For an unlocked local carrier or an explicitly qualified ordinary linked
/// canonical bank with no Void wrapper, a paid callback can also free the
/// ordinary slot needed for the rest of the very same offer.
pub(crate) fn offer_stash(
    world: Option<World<'_>>,
    inventory: &mut Inventory,
    storage: &Storage,
    bytes: &[u8],
    limit: u32,
    local_carried: bool,
    canonical_ordered: bool,
) -> Option<(Option<usize>, i32)> {
    if let Some(world) = world
        && local_carried_single_always(inventory, storage, local_carried)
        && let Some(plan) = crate::compacting::local_always_plan(world, inventory, bytes)
    {
        // The existing whole-offer Always precheck still wins. Each real paid
        // ordinary slot then runs the compactor against the private live trial,
        // and any generated output uses the same installed Always filter.
        return quote_offer(inventory, storage, bytes, limit, |inventory, _| {
            inventory.insert_ordered(
                bytes,
                limit,
                |inventory, stack, _| matches(inventory, storage, stack, VoidMode::Always, false),
                |inventory| {
                    crate::compacting::apply_local_always_plan(storage, inventory, &plan);
                },
            )
        });
    }
    if let Some(world) = world
        && ordered_stash_callbacks(inventory, storage, local_carried, canonical_ordered)
    {
        return quote_offer(inventory, storage, bytes, limit, |inventory, _| {
            inventory.insert_ordered(
                bytes,
                limit,
                |inventory, stack, empty| {
                    matches(inventory, storage, stack, VoidMode::Always, false)
                        || (empty && slot_overflow_match(inventory, storage, stack))
                },
                |inventory| {
                    crate::compacting::on_insert(world, storage, inventory, bytes, false);
                },
            )
        });
    }
    let result = offer(inventory, storage, bytes, limit)?;
    if result.0.is_some()
        && let Some(world) = world
    {
        crate::compacting::on_insert(world, storage, inventory, bytes, false);
    }
    Some(result)
}

fn quote_offer(
    inventory: &mut Inventory,
    storage: &Storage,
    bytes: &[u8],
    limit: u32,
    insert: impl FnOnce(&mut Inventory, &Compound) -> Option<(Option<usize>, i32)>,
) -> Option<(Option<usize>, i32)> {
    let stack = decode_stack(bytes)?;
    if matches(inventory, storage, &stack, VoidMode::Always, false)
        || (inventory.contains_full(&stack, limit)
            && matches(inventory, storage, &stack, VoidMode::SlotOverflow, false))
    {
        return Some((None, 0));
    }
    let (last, remaining) = insert(inventory, &stack)?;
    let void_rest = remaining != 0
        && inventory.contains_full(&stack, limit)
        && (matches(inventory, storage, &stack, VoidMode::SlotOverflow, false)
            || (matches(inventory, storage, &stack, VoidMode::StorageOverflow, false)
                && !inventory.has_space(&stack, limit)));
    Some((last, if void_rest { 0 } else { remaining }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_hotbar_never_counts_partial_when_both_flags_are_strict() {
        let mut settings = Compound::from([
            ("match_durability".into(), Value::Byte(1)),
            ("match_components".into(), Value::Byte(1)),
        ]);
        let partial_called = std::cell::Cell::new(false);
        assert!(!empty_hotbar_tracker_match(
            &settings,
            || false,
            || {
                partial_called.set(true);
                true
            }
        ));
        assert!(empty_hotbar_tracker_match(
            &settings,
            || true,
            || {
                partial_called.set(true);
                false
            }
        ));
        assert!(!partial_called.get());
        settings.insert("match_durability".into(), Value::Byte(0));
        assert!(empty_hotbar_tracker_match(&settings, || false, || true));
        assert!(!empty_hotbar_tracker_match(&settings, || true, || false));
        settings.insert("match_durability".into(), Value::Byte(1));
        settings.insert("match_components".into(), Value::Byte(0));
        assert!(empty_hotbar_tracker_match(&settings, || false, || true));
    }

    #[test]
    fn ordered_plain_carried_compactor_does_not_change_other_stash_guards() {
        let storage = crate::blocks::STORAGE
            .iter()
            .find(|storage| storage.id == "sophisticatedstorage:iron_shulker_box")
            .unwrap();
        let compact = fastnbt::nbt!({
            "id": "sophisticatedstorage:compacting_upgrade",
            "count": 1i32
        });
        let make = |upgrades: Vec<Value>, locked| {
            let data = Compound::from([
                ("UpgradeItems".into(), Value::List(upgrades)),
                ("locked".into(), Value::Byte(i8::from(locked))),
            ]);
            Inventory::read(&fastnbt::to_bytes(&data).unwrap(), 54).unwrap()
        };
        let plain = make(vec![compact.clone()], false);
        assert!(ordered_stash_callbacks(&plain, storage, true, false));
        assert!(!ordered_stash_callbacks(&plain, storage, false, false));
        assert!(!ordered_stash_callbacks(
            &make(vec![compact.clone()], true),
            storage,
            true,
            false
        ));
        assert!(!ordered_stash_callbacks(
            &make(vec![], false),
            storage,
            true,
            false
        ));
        let disabled = fastnbt::nbt!({
            "id": "sophisticatedstorage:compacting_upgrade",
            "count": 1i32,
            "components": {"minecraft:custom_data": {
                "sophisticatedstorage:filter_settings": {"enabled": 0i8}
            }}
        });
        assert!(!ordered_stash_callbacks(
            &make(vec![disabled], false),
            storage,
            true,
            false
        ));
        let always = fastnbt::nbt!({
            "id": "sophisticatedstorage:advanced_void_upgrade",
            "count": 1i32,
            "components": {"minecraft:custom_data": {
                "sophisticatedstorage:filter_settings": {"void_type": "always"}
            }}
        });
        assert!(!ordered_stash_callbacks(
            &make(vec![compact.clone(), always], false),
            storage,
            true,
            false
        ));
        let overflow = fastnbt::nbt!({
            "id": "sophisticatedstorage:advanced_void_upgrade",
            "count": 1i32,
            "components": {"minecraft:custom_data": {
                "sophisticatedstorage:filter_settings": {"void_type": "slot_overflow"}
            }}
        });
        assert!(ordered_stash_callbacks(
            &make(vec![compact, overflow], true),
            storage,
            false,
            false
        ));
    }

    #[test]
    fn ordinary_carried_always_route_requires_one_active_advanced_void() {
        let storage = crate::blocks::STORAGE
            .iter()
            .find(|storage| storage.id == "sophisticatedstorage:iron_shulker_box")
            .unwrap();
        let upgrade = |mode: &str, enabled: i8| {
            fastnbt::nbt!({
                "id": ADVANCED,
                "count": 1i32,
                "components": {"minecraft:custom_data": {
                    "sophisticatedstorage:filter_settings": {
                        "void_type": mode,
                        "enabled": enabled,
                        "is_allow_list": 1i8,
                        "match_components": 1i8,
                        "filter_items": {"0": {"id": "minecraft:stone", "count": 1i32}}
                    }
                }}
            })
        };
        let make = |mut upgrades: Vec<Value>, locked| {
            upgrades.push(fastnbt::nbt!({
                "id": crate::compacting::BASIC,
                "count": 1i32
            }));
            let data = Compound::from([
                ("UpgradeItems".into(), Value::List(upgrades)),
                ("locked".into(), Value::Byte(i8::from(locked))),
            ]);
            Inventory::read(&fastnbt::to_bytes(&data).unwrap(), 54).unwrap()
        };
        let active = make(vec![upgrade("always", 1)], false);
        assert!(local_carried_single_always(&active, storage, true));
        assert!(!local_carried_single_always(&active, storage, false));
        for inventory in [
            make(vec![upgrade("always", 0)], false),
            make(vec![upgrade("always", 2)], false),
            make(vec![upgrade("always", 1)], true),
            make(vec![upgrade("slot_overflow", 1)], false),
            make(vec![upgrade("storage_overflow", 1)], false),
            make(vec![upgrade("always", 1), upgrade("always", 0)], false),
            make(vec![], false),
        ] {
            assert!(!local_carried_single_always(&inventory, storage, true));
        }
    }

    #[test]
    fn omitted_void_flags_follow_their_own_release_profile() {
        let defaults = VoidConfig::parse(br#"{}"#).unwrap();
        assert_eq!(defaults.basic, release_settings::VOID_UPGRADE.2);
        assert_eq!(defaults.advanced, release_settings::ADVANCED_VOID_UPGRADE.2);
        assert!(defaults.basic && defaults.advanced);
        let basic = VoidConfig::parse(br#"{"voidAlwaysEnabled":false}"#).unwrap();
        assert!(!basic.basic && basic.advanced);
        let advanced = VoidConfig::parse(br#"{"advancedVoidAlwaysEnabled":false}"#).unwrap();
        assert!(advanced.basic && !advanced.advanced);
        assert!(VoidConfig::parse(br#"{"voidAlwaysEnabled":1}"#).is_none());
    }
}
