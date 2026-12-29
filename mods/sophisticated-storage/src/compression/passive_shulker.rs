//! Exact ordinary Iron Shulker Compression with Stonecutter or Crafting custody.
//! Layout admission is distinct from each live placed workstation's own
//! exact paid-pair gate. A carried grant is local to quick_stash, not an editor
//! or linked/packed bank authority.

use super::{BANK_SIZE, DEFAULT_MAX, PHYSICAL_MODE, is_upgrade};
use crate::{blocks::Storage, inventory::Compound, stack_upgrades, upgrade_slots};
use fastnbt::Value;

const HOLDER: &str = "sophisticatedstorage:iron_shulker_box";
const STONECUTTER: &str = "sophisticatedstorage:stonecutter_upgrade";
const CRAFTING: &str = "sophisticatedstorage:crafting_upgrade";
pub(crate) const CARGO: usize = 54;
pub(crate) const UPGRADES: usize = 2;

pub(crate) fn is_holder(storage: &Storage) -> bool {
    storage.id == HOLDER && !storage.is_limited()
}

pub(crate) fn is_stonecutter(upgrade: &Compound) -> bool {
    crate::filters::item_id(upgrade) == Some(STONECUTTER)
}

fn is_crafting(upgrade: &Compound) -> bool {
    crate::filters::item_id(upgrade) == Some(CRAFTING)
        && crate::workstation::valid_local_crafting_wrapper(upgrade)
}

pub(crate) fn is_auxiliary(upgrade: &Compound) -> bool {
    is_stonecutter(upgrade) || is_crafting(upgrade)
}

// Provisional client routing is not admission: the live storage ID and
// complete physical wrapper list are checked again by prepare.
pub(crate) fn provisional_menu(view: crate::View, upgrade: &Compound) -> bool {
    view.kind == crate::upgrade_limits::Kind::Shulker
        && usize::from(view.primary_slots) == CARGO
        && view.secondary_slots == 0
        && usize::from(view.upgrade_slots) == UPGRADES
        && is_auxiliary(upgrade)
}

pub(crate) fn allows_slots<'a>(upgrades: impl Iterator<Item = &'a Compound>) -> bool {
    let mut compression = false;
    let mut auxiliary = false;
    for upgrade in upgrades {
        if upgrade.get("count") != Some(&Value::Int(1)) {
            return false;
        }
        if is_upgrade(upgrade) && !compression {
            compression = true;
        } else if is_auxiliary(upgrade) && !auxiliary {
            auxiliary = true;
        } else {
            return false;
        }
    }
    true
}

pub(crate) fn valid_data(data: &Compound) -> bool {
    if crate::filters::item_id(data) != Some(HOLDER)
        || !super::ordinary_auxiliary_data(data)
        || data.contains_key("controllerPos")
        || !matches!(
            data.get(upgrade_slots::INVENTORY_KEY),
            None | Some(Value::Int(54))
        )
        || !matches!(data.get("storageUpgradeSlots"), None | Some(Value::Byte(2)))
        || !matches!(data.get("UpgradeItems"), None | Some(Value::List(_)))
        || !stack_upgrades::installed(data).iter().all(|entry| {
            matches!(entry, Value::Compound(item)
                if matches!(item.get("Slot"), Some(Value::Byte(0 | 1)))
                    && item.get("count") == Some(&Value::Int(1)))
        })
    {
        return false;
    }
    let Some(slots) = stack_upgrades::read_slots(data, UPGRADES) else {
        return false;
    };
    if !allows_slots(slots.iter().flatten()) {
        return false;
    }
    if slots.iter().flatten().any(is_upgrade) {
        // Admit only the exact ordinary first, single paid range. Never
        // reinterpret a later layout or a default inferred from an old save.
        data.get(PHYSICAL_MODE) == Some(&Value::Byte(1))
            && data.get(BANK_SIZE) == Some(&Value::Byte(DEFAULT_MAX as i8))
            && !super::has_ranges(data)
    } else {
        !super::has_mode(data) && !data.contains_key(BANK_SIZE)
    }
}

pub(crate) fn slot_bound(storage: &Storage, data: &Compound) -> Option<usize> {
    (is_holder(storage)
        && storage.slots == CARGO
        && storage.upgrade_slots == UPGRADES
        && upgrade_slots::inventory_count(storage, data) == CARGO
        && upgrade_slots::declared_upgrade_count(storage, data) == Some(UPGRADES)
        && valid_data(data))
    .then_some(UPGRADES)
}

pub(crate) fn paid_pair_data(data: &Compound) -> bool {
    valid_data(data) && stack_upgrades::installed(data).len() == UPGRADES
}

pub(crate) fn paid_pair(storage: &Storage, data: &Compound) -> bool {
    slot_bound(storage, data).is_some() && paid_pair_data(data)
}

pub(crate) fn paid_crafting_pair(storage: &Storage, data: &Compound) -> bool {
    paid_pair(storage, data)
        && stack_upgrades::installed(data)
            .iter()
            .any(|entry| matches!(entry, Value::Compound(upgrade) if is_crafting(upgrade)))
}

// Existing passive Stonecutter custody deliberately remains broader than
// active editor admission. Validate the local owned state before granting it.
pub(crate) fn paid_stonecutter_pair(storage: &Storage, data: &Compound) -> bool {
    paid_pair(storage, data)
        && stack_upgrades::installed(data).iter().any(|entry| {
            matches!(entry, Value::Compound(upgrade)
                if is_stonecutter(upgrade)
                    && crate::workstation::valid_local_stonecutter_wrapper(upgrade))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{blocks::STORAGE, inventory::Inventory};

    fn storage() -> &'static Storage {
        STORAGE.iter().find(|s| s.id == HOLDER).unwrap()
    }

    fn wrapper(id: &str, slot: i8) -> Value {
        let mut stack = Compound::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(1)),
            ("Slot".into(), Value::Byte(slot)),
        ]);
        if id == STONECUTTER {
            let input = Compound::from([
                ("id".into(), Value::String("minecraft:stone".into())),
                ("count".into(), Value::Int(3)),
            ]);
            stack.insert(
                "components".into(),
                Value::Compound(Compound::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(Compound::from([(
                        "sophisticatedstorage:stonecutter".into(),
                        Value::Compound(Compound::from([("input".into(), Value::Compound(input))])),
                    )])),
                )])),
            );
        }
        Value::Compound(stack)
    }

    fn pair(reverse: bool) -> Compound {
        let (compression, stone) = if reverse { (1, 0) } else { (0, 1) };
        Compound::from([
            ("id".into(), Value::String(HOLDER.into())),
            (PHYSICAL_MODE.into(), Value::Byte(1)),
            (BANK_SIZE.into(), Value::Byte(5)),
            ("storageUpgradeSlots".into(), Value::Byte(2)),
            (upgrade_slots::INVENTORY_KEY.into(), Value::Int(54)),
            (
                "UpgradeItems".into(),
                Value::List(vec![
                    wrapper(super::super::STORAGE_UPGRADE, compression),
                    wrapper(STONECUTTER, stone),
                ]),
            ),
        ])
    }

    #[test]
    fn exact_paid_pair_has_only_local_layout_authority_and_retains_passive_state() {
        let storage = storage();
        for reverse in [false, true] {
            let data = pair(reverse);
            let raw = fastnbt::to_bytes(&data).unwrap();
            assert!(paid_pair(storage, &data));
            let mut placed = Inventory::read_storage(&raw, storage).unwrap();
            assert!(!placed.ordinary_auxiliary_layout());
            assert!(!super::super::active_for_capacity(storage, &data, CARGO));
            assert!(!super::super::active_inventory(storage, &placed));
            placed.admit_ordinary_auxiliary_layout(storage, &raw);
            assert!(super::super::active_inventory(storage, &placed));
            assert_eq!(placed.ordinary_auxiliary_slots(), Some(UPGRADES));
            assert!(super::super::protected(&placed, 4));
            assert!(!super::super::protected(&placed, 5));
            let mut carried = Inventory::read_storage(&raw, storage).unwrap();
            assert!(carried.admit_carried_iron_shulker_layout(storage, &data));
            assert!(super::super::active_inventory(storage, &carried));
            let saved: Compound = fastnbt::from_bytes(&carried.encode().unwrap()).unwrap();
            assert_eq!(saved.get("UpgradeItems"), data.get("UpgradeItems"));
            assert!(
                !Inventory::read_bank(&raw, storage)
                    .unwrap()
                    .ordinary_auxiliary_layout()
            );
        }
        // The prior ordinary Stonecutter wrapper may have paid input, but
        // absent Compression is never a carried auxiliary layout grant.
        let mut standalone = pair(false);
        standalone.remove(PHYSICAL_MODE);
        standalone.remove(BANK_SIZE);
        standalone.insert(
            "UpgradeItems".into(),
            Value::List(vec![wrapper(STONECUTTER, 0)]),
        );
        assert!(slot_bound(storage, &standalone).is_some());
        assert!(!paid_pair(storage, &standalone));
    }

    #[test]
    fn exact_crafting_pair_retains_grid_without_granting_another_auxiliary() {
        let storage = storage();
        for reverse in [false, true] {
            let mut data = pair(reverse);
            let Some(Value::List(upgrades)) = data.get_mut("UpgradeItems") else {
                unreachable!()
            };
            let Value::Compound(stone) = &mut upgrades[1] else {
                unreachable!()
            };
            let Some(Value::Byte(slot)) = stone.get("Slot") else {
                unreachable!()
            };
            let Value::Compound(mut craft) = wrapper(CRAFTING, *slot) else {
                unreachable!()
            };
            let iron = Compound::from([
                ("id".into(), Value::String("minecraft:iron_ingot".into())),
                ("count".into(), Value::Int(1)),
            ]);
            let grid = Compound::from([
                ("input1".into(), Value::Compound(iron.clone())),
                ("input3".into(), Value::Compound(iron)),
                ("refill".into(), Value::Byte(0)),
                ("shift_storage".into(), Value::Byte(1)),
            ]);
            craft.insert(
                "components".into(),
                Value::Compound(Compound::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(Compound::from([(
                        "sophisticatedstorage:crafting".into(),
                        Value::Compound(grid),
                    )])),
                )])),
            );
            // A negative custom-data patch must not coexist with the new owned
            // grid or become a simultaneous positive/negative patch on edit.
            let mut removed = craft.clone();
            let Some(Value::Compound(components)) = removed.get_mut("components") else {
                unreachable!()
            };
            components.insert(
                "!minecraft:custom_data".into(),
                Value::Compound(Compound::new()),
            );
            assert!(!crate::workstation::valid_local_crafting_wrapper(&removed));
            let Some(Value::Compound(components)) = removed.get_mut("components") else {
                unreachable!()
            };
            components.remove("minecraft:custom_data");
            assert!(!crate::workstation::valid_local_crafting_wrapper(&removed));
            *stone = craft;
            let raw = fastnbt::to_bytes(&data).unwrap();
            assert!(paid_crafting_pair(storage, &data));
            let mut carried = Inventory::read_storage(&raw, storage).unwrap();
            assert!(carried.admit_carried_iron_shulker_layout(storage, &data));
            assert!(super::super::active_inventory(storage, &carried));
            assert_eq!(carried.ordinary_auxiliary_slots(), Some(UPGRADES));
            let saved: Compound = fastnbt::from_bytes(&carried.encode().unwrap()).unwrap();
            assert_eq!(saved.get("UpgradeItems"), data.get("UpgradeItems"));
            assert!(!paid_crafting_pair(storage, &pair(reverse)));
            let Some(Value::List(upgrades)) = data.get_mut("UpgradeItems") else {
                unreachable!()
            };
            let Value::Compound(craft) = &mut upgrades[1] else {
                unreachable!()
            };
            let custom = crate::filters::make_compound(
                crate::filters::make_compound(craft, "components").unwrap(),
                "minecraft:custom_data",
            )
            .unwrap();
            let grid =
                crate::filters::make_compound(custom, "sophisticatedstorage:crafting").unwrap();
            grid.insert("input1".into(), Value::String("invalid".into()));
            assert!(!paid_pair(storage, &data));
        }
    }

    #[test]
    fn exact_stonecutter_pair_grants_only_valid_local_editor_state() {
        let storage = storage();
        for reverse in [false, true] {
            let valid = pair(reverse);
            assert!(paid_stonecutter_pair(storage, &valid));
            assert!(!paid_crafting_pair(storage, &valid));
            let mut new = valid.clone();
            let Some(Value::List(upgrades)) = new.get_mut("UpgradeItems") else {
                unreachable!()
            };
            let Value::Compound(stone) = &mut upgrades[1] else {
                unreachable!()
            };
            stone.remove("components");
            assert!(paid_stonecutter_pair(storage, &new));
            for invalid in [
                "opaque",
                "tombstone",
                "other",
                "input",
                "selection",
                "origin",
                "flag",
            ] {
                let mut data = valid.clone();
                let Some(Value::List(upgrades)) = data.get_mut("UpgradeItems") else {
                    unreachable!()
                };
                let Value::Compound(stone) = &mut upgrades[1] else {
                    unreachable!()
                };
                let components = crate::filters::make_compound(stone, "components").unwrap();
                match invalid {
                    "opaque" => {
                        components.insert("minecraft:container".into(), Value::List(vec![]));
                    }
                    "tombstone" => {
                        components.insert(
                            "!minecraft:custom_data".into(),
                            Value::Compound(Compound::new()),
                        );
                    }
                    _ => {
                        let custom =
                            crate::filters::make_compound(components, "minecraft:custom_data")
                                .unwrap();
                        if invalid == "other" {
                            custom.insert(
                                "sophisticatedstorage:crafting".into(),
                                Value::Compound(Compound::new()),
                            );
                        } else {
                            let state = crate::filters::make_compound(
                                custom,
                                "sophisticatedstorage:stonecutter",
                            )
                            .unwrap();
                            let (key, value) = match invalid {
                                "input" => ("input", Value::String("invalid".into())),
                                "selection" => ("selected", Value::String("invalid".into())),
                                "origin" => ("selected_from", Value::Int(1)),
                                "flag" => ("refill", Value::Byte(2)),
                                _ => unreachable!(),
                            };
                            state.insert(key.into(), value);
                        }
                    }
                }
                assert!(paid_pair(storage, &data)); // Do not change passive custody.
                assert!(!paid_stonecutter_pair(storage, &data));
            }
            let mut unrelated = valid;
            unrelated.insert("controllerPos".into(), Value::Int(1));
            assert!(!paid_stonecutter_pair(storage, &unrelated));
        }
    }

    #[test]
    fn no_legacy_recovery_or_other_holder_grants_the_passive_pair() {
        let storage = storage();
        let good = pair(false);
        for invalid in [
            (
                "id",
                Value::String("sophisticatedstorage:copper_shulker_box".into()),
            ),
            ("storageUpgradeSlots", Value::Byte(3)),
            (upgrade_slots::INVENTORY_KEY, Value::Int(55)),
            (PHYSICAL_MODE, Value::Byte(2)),
            (BANK_SIZE, Value::Byte(3)),
            ("controllerPos", Value::Int(1)),
            (crate::packing::PACKED, Value::Byte(1)),
            ("sophisticatedstorage:shared_bank", Value::Byte(1)),
            ("sophisticatedstorage:paired_bank", Value::Byte(1)),
            ("sophisticatedstorage:paired_bank_side", Value::Byte(1)),
            (super::super::DOUBLE, Value::Byte(1)),
            (super::super::PAIRED_CAPACITY, Value::Int(54)),
        ] {
            let mut data = good.clone();
            data.insert(invalid.0.into(), invalid.1);
            assert!(!paid_pair(storage, &data));
        }
        for mutation in [
            "missing slot",
            "missing count",
            "duplicate slot",
            "craft",
            "third",
        ] {
            let mut data = good.clone();
            let Some(Value::List(upgrades)) = data.get_mut("UpgradeItems") else {
                unreachable!()
            };
            let Value::Compound(stone) = &mut upgrades[1] else {
                unreachable!()
            };
            match mutation {
                "missing slot" => {
                    stone.remove("Slot");
                }
                "missing count" => {
                    stone.remove("count");
                }
                "duplicate slot" => {
                    stone.insert("Slot".into(), Value::Byte(0));
                }
                "craft" => {
                    stone.insert(
                        "id".into(),
                        Value::String("sophisticatedstorage:crafting_upgrade".into()),
                    );
                }
                "third" => upgrades.push(wrapper("sophisticatedstorage:stack_upgrade_tier_1", 2)),
                _ => unreachable!(),
            }
            assert!(!paid_pair(storage, &data));
        }
        let copper = STORAGE
            .iter()
            .find(|s| s.id == "sophisticatedstorage:copper_shulker_box")
            .unwrap();
        assert!(!paid_pair(copper, &good));
        let view = crate::View {
            position: moddedmc_api::Pos { x: 0, y: 0, z: 0 },
            incarnation: 1,
            partner: 0,
            page: 0,
            kind: crate::upgrade_limits::Kind::Shulker,
            base_limit: 64,
            upgrade_start: 45,
            upgrade_slots: 2,
            primary_slots: 54,
            secondary_slots: 0,
            compression: true,
            compression_mask: 31,
        };
        let Value::Compound(stone) = wrapper(STONECUTTER, 0) else {
            unreachable!()
        };
        let Value::Compound(craft) = wrapper("sophisticatedstorage:crafting_upgrade", 0) else {
            unreachable!()
        };
        assert!(super::super::accepts_placed_auxiliary(view, &stone));
        assert!(super::super::accepts_placed_auxiliary(view, &craft));
        assert!(!super::super::accepts_placed_auxiliary(
            crate::View {
                primary_slots: 45,
                ..view
            },
            &craft,
        ));
        assert!(!super::super::accepts_placed_auxiliary(
            crate::View { partner: 2, ..view },
            &craft,
        ));
        assert!(!allows_slots([&stone, &craft].into_iter()));
        assert!(!super::super::accepts_placed_auxiliary(
            crate::View {
                primary_slots: 45,
                ..view
            },
            &stone,
        ));
        assert!(!super::super::accepts_placed_auxiliary(
            crate::View { partner: 2, ..view },
            &stone,
        ));
    }
}
