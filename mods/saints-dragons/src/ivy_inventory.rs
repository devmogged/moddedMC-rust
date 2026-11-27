//! Ivy's persistent companion equipment and storage, exposed through a stock chest.
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    entities::{ENTITY_ALIVE, Entity},
    inventory_menu::{self, Access, Change, MenuKind, Validated, Validity, ValiditySlots},
    saved_data::{self, Key, SavedData},
    stacks::{self, StacksExtension},
};
use serde::{Deserialize, Serialize};

use crate::{ENTITIES, MOBS, STACKS, ivy, taming};

const REAL_SLOTS: usize = 32;
const MENU_SLOTS: usize = 36;
const EQUIPMENT: usize = 5;
type Slots = Vec<Option<Vec<u8>>>;

#[derive(Deserialize, Serialize)]
struct Record {
    uuid: [u8; 16],
    slots: Slots,
}

static SAVES: OnceLock<SavedData> = OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();
static MENUS: OnceLock<Validated> = OnceLock::new();
static KIND: OnceLock<MenuKind> = OnceLock::new();
static WRITE: Mutex<()> = Mutex::new(());

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = SAVES.set(saved_data::require()?);
    let _ = MENUS.set(inventory_menu::require_validity()?);
    stacks::require()?.require_extension(StacksExtension::Component)?;
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let saves = SAVES.get().ok_or(RegistrationError::InvalidDefinition)?;
    let menus = MENUS.get().ok_or(RegistrationError::InvalidDefinition)?;
    KEY.set(saves.register(reg, "ivy_inventory")?)
        .map_err(|_| RegistrationError::DuplicateId)?;
    KIND.set(menus.register(reg, changed, valid)?)
        .map_err(|_| RegistrationError::DuplicateId)
}

fn records(world: World<'_>) -> Option<Vec<Record>> {
    match SAVES.get()?.read(&world, *KEY.get()?) {
        None => Some(Vec::new()),
        Some(bytes) => serde_json::from_slice(&bytes).ok(),
    }
}

fn encode(records: &[Record]) -> Option<Vec<u8>> {
    let bytes = serde_json::to_vec(records).ok()?;
    (bytes.len() <= moddedmc_api::abi::MAX_SAVED_DATA_BYTES).then_some(bytes)
}

// The stable, one-based record index is the menu identity. Records are never reordered or
// removed, so live menu IDs cannot alias another Ivy even after entity IDs are recycled.
fn record_index(inventory: u64) -> Option<usize> {
    usize::try_from(inventory.checked_sub(1)?).ok()
}

fn reachable(viewer: Entity<'_>, ivy: Entity<'_>) -> bool {
    if ivy.flags() & ENTITY_ALIVE == 0
        || viewer.flags() & ENTITY_ALIVE == 0
        || MOBS.get().and_then(|mobs| mobs.kind(ivy)) != Some(ivy::KIND)
        || !taming::is_owner(ivy, viewer)
    {
        return false;
    }
    let (Some(viewer), Some(ivy)) = (viewer.view(), ivy.view()) else {
        return false;
    };
    viewer
        .position
        .into_iter()
        .zip(ivy.position)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        < 64.0
}

fn with_ivy(world: World<'_>, uuid: &[u8; 16], viewer: Entity<'_>) -> bool {
    let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
        return false;
    };
    mobs.by_uuid(world, uuid)
        .and_then(|id| entities.with_entity(world, id, |ivy| reachable(viewer, ivy)))
        == Some(true)
}

fn valid(view: Validity<'_>) -> bool {
    let Ok(uuid) = <[u8; 16]>::try_from(view.context) else {
        return false;
    };
    view.player.with_entity_context(|world, viewer| {
        world.dimension_id() == view.world.dimension_id() && with_ivy(world, &uuid, viewer)
    }) == Some(true)
}

fn component(stack: &[u8], name: &str) -> Option<Value> {
    let mut root: HashMap<String, Value> =
        fastnbt::from_bytes(&STACKS.get()?.component(stack, name)?).ok()?;
    root.remove("value")
}

fn attribute(stack: &[u8], kind: &str, slots: &[&str]) -> bool {
    let Some(Value::List(entries)) = component(stack, "minecraft:attribute_modifiers") else {
        return false;
    };
    entries.iter().any(|entry| {
        let Value::Compound(entry) = entry else {
            return false;
        };
        matches!(entry.get("type"), Some(Value::String(value)) if value == kind || value == kind.trim_start_matches("minecraft:"))
            && match entry.get("slot") {
                None => true,
                Some(Value::String(slot)) => slots.contains(&slot.as_str()),
                _ => false,
            }
    })
}

fn equipment_matches(index: usize, stack: &[u8]) -> bool {
    if index == 4 {
        return attribute(
            stack,
            "minecraft:attack_damage",
            &["mainhand", "hand", "any"],
        );
    }
    let slot = ["head", "chest", "legs", "feet"][index];
    // shortcut: component-based armor recognition replaces Java's ArmorItem class test;
    // use a dedicated item classification API if one becomes available.
    matches!(
        component(stack, "minecraft:equippable"),
        Some(Value::Compound(equip))
            if matches!(equip.get("slot"), Some(Value::String(value)) if value == slot)
    ) && attribute(stack, "minecraft:armor", &[slot, "armor", "any"])
}

fn stack_valid(index: usize, stack: &[u8]) -> bool {
    STACKS
        .get()
        .and_then(|stacks| stacks.info(stack))
        .is_some_and(|info| {
            info.count > 0
                && info.count <= info.max_count
                && (index >= EQUIPMENT || (info.count == 1 && equipment_matches(index, stack)))
        })
}

fn slots_valid(slots: &[Option<Vec<u8>>]) -> bool {
    slots.len() == REAL_SLOTS
        && slots.iter().enumerate().all(|(index, stack)| {
            stack
                .as_deref()
                .is_none_or(|stack| stack_valid(index, stack))
        })
}

pub fn open(world: World<'_>, viewer: Entity<'_>, ivy: Entity<'_>) -> bool {
    if !reachable(viewer, ivy) {
        return false;
    }
    let (Some(player), Some(uuid), Some(menus), Some(&kind), Some(saves), Some(&key)) = (
        viewer.as_player(),
        MOBS.get().and_then(|mobs| mobs.uuid(ivy)),
        MENUS.get(),
        KIND.get(),
        SAVES.get(),
        KEY.get(),
    ) else {
        return false;
    };
    let inventory = {
        let Ok(_guard) = WRITE.lock() else {
            return false;
        };
        let Some(mut records) = records(world) else {
            return false;
        };
        if let Some(index) = records.iter().position(|record| record.uuid == uuid) {
            index as u64 + 1
        } else {
            records.push(Record {
                uuid,
                slots: vec![None; REAL_SLOTS],
            });
            let Some(bytes) = encode(&records) else {
                return false;
            };
            if !saves.write(&world, key, &bytes) {
                return false;
            }
            records.len() as u64
        }
    };
    let access = std::array::from_fn::<_, MENU_SLOTS, _>(|index| Access {
        take: index < REAL_SLOTS,
        insert: index < REAL_SLOTS,
    });
    // shortcut: stock chest shift-click cannot route by item type. Invalid equipment
    // placement is rejected atomically; use direct clicks until per-slot predicates exist.
    menus.open(
        &player,
        kind,
        inventory,
        ivy::NAME,
        ValiditySlots {
            world,
            access: &access,
            context: &uuid,
        },
        || {
            let _guard = WRITE.lock().ok()?;
            let records = records(world)?;
            let record = records.get(record_index(inventory)?)?;
            if record.uuid != uuid || !slots_valid(&record.slots) {
                return None;
            }
            let mut slots = record.slots.clone();
            slots.resize(MENU_SLOTS, None);
            Some(slots)
        },
    )
}

fn changed(mut change: Change<'_>) {
    if change.overflow().len() != 0 || change.slots().len() != MENU_SLOTS {
        return;
    }
    let (Some(&key), Some(index), Some(mobs), Some(entities)) = (
        KEY.get(),
        record_index(change.inventory),
        MOBS.get(),
        ENTITIES.get(),
    ) else {
        return;
    };
    let Ok(_guard) = WRITE.lock() else { return };
    let Some(mut records) = records(change.world) else {
        return;
    };
    let Some(record) = records.get_mut(index) else {
        return;
    };
    let Some(viewer_id) = mobs.by_uuid(change.world, &change.player_uuid) else {
        return;
    };
    if entities.with_entity(change.world, viewer_id, |viewer| {
        with_ivy(change.world, &record.uuid, viewer)
    }) != Some(true)
    {
        return;
    }
    if change.slots().skip(REAL_SLOTS).any(|slot| slot.is_some()) {
        return;
    }
    let slots: Slots = change
        .slots()
        .take(REAL_SLOTS)
        .map(|slot| slot.map(<[u8]>::to_vec))
        .collect();
    if !slots_valid(&slots) {
        return;
    }
    record.slots = slots;
    if let Some(bytes) = encode(&records) {
        change.commit(key, &bytes);
    }
}

pub fn equipped(world: World<'_>, ivy: Entity<'_>, slot: usize) -> Option<Vec<u8>> {
    if slot >= EQUIPMENT {
        return None;
    }
    let uuid = MOBS.get()?.uuid(ivy)?;
    let record = records(world)?
        .into_iter()
        .find(|record| record.uuid == uuid)?;
    let stack = record.slots.get(slot)?.as_ref()?;
    stack_valid(slot, stack).then(|| stack.clone())
}

/// Read every equipment slot from one persistent snapshot, so combat does not
/// deserialize the same inventory separately for each piece of armor.
pub fn gear(world: World<'_>, ivy: Entity<'_>) -> Option<[Option<Vec<u8>>; EQUIPMENT]> {
    let uuid = MOBS.get()?.uuid(ivy)?;
    let record = records(world)?
        .into_iter()
        .find(|record| record.uuid == uuid)?;
    Some(std::array::from_fn(|slot| {
        record
            .slots
            .get(slot)
            .and_then(Option::as_deref)
            .filter(|stack| stack_valid(slot, stack))
            .map(<[u8]>::to_vec)
    }))
}
