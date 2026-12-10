//! Release slot defaults for item storage, with per-block saved sizes.
use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::content::{self, ContentEvent, World};

use crate::{
    blocks::{STORAGE, Storage, storage},
    inventory::Compound,
    stack_upgrades,
};

const KEY: &str = "storageUpgradeSlots";
const MAX: usize = 10;
const INVENTORY_KEY: &str = "storageInventorySlots";
pub(crate) const MAX_INVENTORY: usize = 180;

#[derive(Default)]
struct Variant {
    upgrades: Option<usize>,
    inventory: Option<usize>,
}

#[derive(Default)]
struct Counts(HashMap<&'static str, Variant>);

impl Counts {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let mut counts = Self::default();
        for (id, entry) in json.as_object()? {
            let storage = STORAGE.iter().find(|storage| storage.id == id)?;
            let entry = entry.as_object()?;
            let mut variant = Variant::default();
            if let Some(value) = entry.get("upgradeSlotCount") {
                let count = usize::try_from(value.as_u64()?).ok()?;
                if count > MAX {
                    return None;
                }
                variant.upgrades = Some(count);
            }
            if let Some(value) = entry.get("inventorySlotCount") {
                let count = usize::try_from(value.as_u64()?).ok()?;
                if storage.is_limited() || !(1..=MAX_INVENTORY).contains(&count) {
                    return None;
                }
                variant.inventory = Some(count);
            }
            counts.0.insert(storage.id, variant);
        }
        Some(counts)
    }

    fn default_for(&self, storage: &Storage) -> usize {
        self.0
            .get(storage.id)
            .and_then(|variant| variant.upgrades)
            .unwrap_or(storage.upgrade_slots)
    }

    fn inventory_for(&self, storage: &Storage) -> usize {
        self.0
            .get(storage.id)
            .and_then(|variant| variant.inventory)
            .unwrap_or(storage.slots)
    }
}

static COUNTS: OnceLock<Counts> = OnceLock::new();

pub(crate) fn configure() {
    COUNTS.get_or_init(|| {
        match std::fs::read(moddedmc_api::data_dir().join("storage-slots.json")) {
            Ok(bytes) => Counts::parse(&bytes).unwrap_or_else(|| {
                moddedmc_api::warn("Storage: invalid storage-slots.json; using release defaults");
                Counts::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Counts::default(),
            Err(_) => {
                moddedmc_api::warn(
                    "Storage: cannot read storage-slots.json; using release defaults",
                );
                Counts::default()
            }
        }
    });
}

pub(crate) fn configured(storage: &Storage) -> usize {
    COUNTS
        .get()
        .map_or(storage.upgrade_slots, |counts| counts.default_for(storage))
}

pub(crate) fn configured_inventory(storage: &Storage) -> usize {
    COUNTS
        .get()
        .map_or(storage.slots, |counts| counts.inventory_for(storage))
}

fn occupied_inventory(data: &Compound) -> usize {
    let Some(Value::List(items)) = data.get("Items") else {
        return 0;
    };
    items
        .iter()
        .filter_map(|item| {
            let Value::Compound(item) = item else {
                return None;
            };
            let Value::Byte(slot) = item.get("Slot")? else {
                return None;
            };
            Some(usize::from(slot.cast_unsigned()) + 1)
        })
        .max()
        .unwrap_or(0)
}

fn effective_inventory(default: usize, data: &Compound) -> usize {
    let saved = match data.get(INVENTORY_KEY) {
        Some(Value::Int(count)) if (1..=MAX_INVENTORY as i32).contains(count) => *count as usize,
        _ => 0,
    };
    default
        .max(saved)
        .max(occupied_inventory(data).min(MAX_INVENTORY))
}

pub(crate) fn inventory_count(storage: &Storage, data: &Compound) -> usize {
    if storage.is_limited() {
        storage.slots
    } else {
        effective_inventory(configured_inventory(storage), data)
    }
}

pub(crate) fn save_inventory(storage: &Storage, data: &mut Compound, count: usize) -> bool {
    if storage.is_limited() {
        return false;
    }
    let value = Value::Int(count as i32);
    if data.get(INVENTORY_KEY) == Some(&value) {
        return false;
    }
    data.insert(INVENTORY_KEY.into(), value);
    true
}

pub(crate) fn retier_inventory(target: &Storage, data: &mut Compound) -> Option<()> {
    let count = configured_inventory(target);
    if occupied_inventory(data) > count {
        return None;
    }
    save_inventory(target, data, count);
    Some(())
}

fn effective(default: usize, data: &Compound) -> usize {
    let saved = match data.get(KEY) {
        Some(Value::Byte(count)) if (0..=MAX as i8).contains(count) => *count as usize,
        _ => 0,
    };
    // Old Rust saves had no count. Recover the slots actually occupied, even
    // when the current configuration would otherwise make them inaccessible.
    let occupied = stack_upgrades::installed(data)
        .iter()
        .enumerate()
        .filter_map(|(index, stack)| {
            let Value::Compound(stack) = stack else {
                return None;
            };
            match stack.get("Slot") {
                Some(Value::Byte(slot)) => Some(usize::from(slot.cast_unsigned()) + 1),
                None => Some(index + 1),
                _ => None,
            }
        })
        .max()
        .unwrap_or(0)
        .min(MAX);
    default.max(saved).max(occupied)
}

pub(crate) fn count(storage: &Storage, data: &Compound) -> usize {
    effective(configured(storage), data)
}

fn save(data: &mut Compound, count: usize) -> bool {
    let value = Value::Byte(count as i8);
    if data.get(KEY) == Some(&value) {
        return false;
    }
    data.insert(KEY.into(), value);
    true
}

pub(crate) fn remember(storage: &Storage, data: &mut Compound) -> bool {
    let count = count(storage, data);
    let inventory = inventory_count(storage, data);
    save(data, count) | save_inventory(storage, data, inventory)
}

pub(crate) fn join(storage: &Storage, left: &Compound, right: &mut Compound) -> bool {
    let count = count(storage, left).max(count(storage, right));
    save(right, count)
}

pub(crate) fn retier(source: &Storage, target: &Storage, data: &mut Compound) -> Option<()> {
    let target_count = configured(target);
    let slots = stack_upgrades::read_slots(data, count(source, data))?;
    if slots.iter().skip(target_count).any(Option::is_some) {
        return None;
    }
    save(data, target_count);
    Some(())
}

pub(crate) fn tick(world: World<'_>, events: &[ContentEvent]) {
    for event in events {
        if event.reason != content::LOADED
            && !(event.reason == content::STATE_CHANGED
                && crate::blocks::storage(event.previous).is_none())
        {
            continue;
        }
        let Some(storage) = storage(event.state) else {
            continue;
        };
        let Some(snapshot) = world.entity_snapshot(event.position) else {
            continue;
        };
        let Ok(mut data) = fastnbt::from_bytes::<Compound>(&snapshot.nbt) else {
            continue;
        };
        if snapshot.state != event.state || crate::filters::item_id(&data) != Some(storage.id) {
            continue;
        }
        if remember(storage, &mut data)
            && let Ok(bytes) = fastnbt::to_bytes(&data)
        {
            world.compare_entity(event.position, &snapshot, &bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_are_per_variant_and_allow_zero_and_ten() {
        let counts = Counts::parse(br#"{"sophisticatedstorage:barrel":{"upgradeSlotCount":0},"sophisticatedstorage:limited_barrel_2":{"upgradeSlotCount":10}}"#).unwrap();
        assert_eq!(counts.default_for(&STORAGE[0]), 0);
        let limited = STORAGE
            .iter()
            .find(|storage| storage.id == "sophisticatedstorage:limited_barrel_2")
            .unwrap();
        assert_eq!(counts.default_for(limited), 10);
        assert_eq!(counts.default_for(&STORAGE[1]), STORAGE[1].upgrade_slots);
        for bad in ["-1", "11", "1.5", "true", "null"] {
            let input =
                format!(r#"{{"sophisticatedstorage:barrel":{{"upgradeSlotCount":{bad}}}}}"#);
            assert!(Counts::parse(input.as_bytes()).is_none());
        }
        assert!(
            Counts::parse(br#"{"sophisticatedstorage:tank":{"upgradeSlotCount":1}}"#).is_none()
        );
    }

    #[test]
    fn saved_and_occupied_sizes_survive_reduced_configuration() {
        let mut data = Compound::new();
        assert_eq!(effective(0, &data), 0);
        assert!(save(&mut data, 6));
        assert_eq!(effective(1, &data), 6);
        assert_eq!(effective(10, &data), 10);
        data.insert(
            "UpgradeItems".into(),
            Value::List(vec![Value::Compound(Compound::from([
                ("Slot".into(), Value::Byte(8)),
                (
                    "id".into(),
                    Value::String("sophisticatedstorage:magnet_upgrade".into()),
                ),
            ]))]),
        );
        assert_eq!(effective(1, &data), 9);
        assert_eq!(effective(10, &data), 10);
        assert!(save(&mut data, 9));
        data.remove("UpgradeItems");
        assert_eq!(effective(0, &data), 9);
    }

    #[test]
    fn inventory_counts_are_bounded_and_keep_occupied_slots() {
        let counts = Counts::parse(br#"{"sophisticatedstorage:barrel":{"inventorySlotCount":1},"sophisticatedstorage:netherite_chest":{"inventorySlotCount":180,"upgradeSlotCount":10}}"#).unwrap();
        let barrel = STORAGE
            .iter()
            .find(|s| s.id == "sophisticatedstorage:barrel")
            .unwrap();
        let chest = STORAGE
            .iter()
            .find(|s| s.id == "sophisticatedstorage:netherite_chest")
            .unwrap();
        assert_eq!(counts.inventory_for(barrel), 1);
        assert_eq!(counts.inventory_for(chest), 180);
        assert_eq!(counts.default_for(chest), 10);
        for bad in ["0", "181", "-1", "1.5", "true", "null"] {
            let input =
                format!(r#"{{"sophisticatedstorage:barrel":{{"inventorySlotCount":{bad}}}}}"#);
            assert!(Counts::parse(input.as_bytes()).is_none());
        }
        assert!(
            Counts::parse(br#"{"sophisticatedstorage:limited_barrel_2":{"inventorySlotCount":2}}"#)
                .is_none()
        );
        let mut data = Compound::from([(
            "Items".into(),
            Value::List(vec![Value::Compound(Compound::from([(
                "Slot".into(),
                Value::Byte(179u8.cast_signed()),
            )]))]),
        )]);
        assert_eq!(effective_inventory(1, &data), 180);
        assert!(save_inventory(barrel, &mut data, 180));
        data.remove("Items");
        assert_eq!(effective_inventory(1, &data), 180);
    }
}
