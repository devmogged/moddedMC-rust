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
static MUTATIONS: OnceLock<inventory_menu::MutableMenus> = OnceLock::new();
static KIND: OnceLock<MenuKind> = OnceLock::new();
static WRITE: Mutex<()> = Mutex::new(());

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = SAVES.set(saved_data::require()?);
    let _ = MENUS.set(inventory_menu::require_validity()?);
    let _ = MUTATIONS.set(inventory_menu::require_mutation()?);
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

/// Wear the weapon used for this hit, only if it still matches the captured stack.
/// A broken weapon is removed from the shared menu and saved record.
pub fn wear_weapon(world: World<'_>, ivy: Entity<'_>, expected: &[u8], amount: u32) -> bool {
    wear_equipment(world, ivy, 4, amount, Some(expected), false)
}

/// Apply already calculated durability points to each equipped armor piece.
pub fn wear_armor(world: World<'_>, ivy: Entity<'_>, amount: u32, fire: bool) {
    for slot in 0..4 {
        wear_equipment(world, ivy, slot, amount, None, fire);
    }
}

fn wear_equipment(
    world: World<'_>,
    ivy: Entity<'_>,
    slot: usize,
    amount: u32,
    expected: Option<&[u8]>,
    fire: bool,
) -> bool {
    if amount == 0 {
        return false;
    }
    mutate_stack(world, ivy, slot, |stack| {
        if expected.is_some_and(|expected| !equivalent_stack(expected, stack))
            || !stack_valid(slot, stack)
            || STACKS
                .get()?
                .component(stack, "minecraft:unbreakable")
                .is_some()
            || (fire && fire_resistant(component(stack, "minecraft:damage_resistant")))
        {
            return None;
        }
        let Some(Value::Int(max)) = component(stack, "minecraft:max_damage") else {
            return None;
        };
        if max <= 0 {
            return None;
        }
        let damage = match component(stack, "minecraft:damage") {
            Some(Value::Int(damage)) => damage.max(0) as u32,
            _ => 0,
        };
        let level = unbreaking_level(component(stack, "minecraft:enchantments"));
        let wear = if slot == 4 {
            weapon_wear(amount, level, crate::ai::random)
        } else {
            armor_wear(amount, level, crate::ai::random)
        };
        if wear == 0 {
            return None;
        }
        damage_stack(stack, damage, max as u32, wear)
    })
}

fn fire_resistant(value: Option<Value>) -> bool {
    matches!(value, Some(Value::Compound(types))
        if matches!(types.get("types"), Some(Value::String(tag))
            if tag == "#minecraft:is_fire" || tag == "#is_fire"))
}

fn mutate_stack(
    world: World<'_>,
    ivy: Entity<'_>,
    slot: usize,
    change: impl FnOnce(&[u8]) -> Option<Option<Vec<u8>>>,
) -> bool {
    let (Some(uuid), Some(menus), Some(&kind), Some(&key)) = (
        MOBS.get().and_then(|mobs| mobs.uuid(ivy)),
        MUTATIONS.get(),
        KIND.get(),
        KEY.get(),
    ) else {
        return false;
    };
    let Some(index) =
        records(world).and_then(|records| records.iter().position(|r| r.uuid == uuid))
    else {
        return false;
    };
    // Hold the record lock until the host commits the returned bytes, rather
    // than only while constructing the replacement. Acquire it inside the
    // callback to preserve the menu -> record lock order used by clicks.
    let mut record_guard = None;
    menus.mutate_slot(world, kind, index as u64 + 1, slot, |live| {
        record_guard = Some(WRITE.lock().ok()?);
        let mut records = records(world)?;
        let record = records.get_mut(index)?;
        if record.uuid != uuid || record.slots.len() != REAL_SLOTS {
            return None;
        }
        let saved = record.slots.get(slot)?.as_deref()?;
        let stack = match live {
            Some(Some(stack)) if equivalent_stack(stack, saved) => stack,
            Some(Some(_)) => return None,
            Some(None) => return None,
            None => saved,
        };
        let replacement = change(stack)?;
        if replacement
            .as_deref()
            .is_some_and(|stack| !stack_valid(slot, stack))
        {
            return None;
        }
        record.slots[slot] = replacement.clone();
        Some((replacement, key, encode(&records)?))
    })
}

fn matches_id(stack: &[u8], id: &str) -> bool {
    let Ok(root) = fastnbt::from_bytes::<HashMap<String, Value>>(stack) else {
        return false;
    };
    matches!(root.get("id"), Some(Value::String(name)) if name == id
        || name.strip_prefix("minecraft:").unwrap_or(name) == id.strip_prefix("minecraft:").unwrap_or(id))
}

fn cooked_food(stack: &[u8]) -> bool {
    let Ok(root) = fastnbt::from_bytes::<HashMap<String, Value>>(stack) else {
        return false;
    };
    matches!(root.get("id"), Some(Value::String(id)) if id.rsplit(':').next().is_some_and(|path| path.contains("cooked")))
        && component(stack, "minecraft:food").is_some()
}

fn storage_slots(
    world: World<'_>,
    ivy: Entity<'_>,
    predicate: impl Fn(&[u8]) -> bool,
) -> Vec<usize> {
    let Some(uuid) = MOBS.get().and_then(|mobs| mobs.uuid(ivy)) else {
        return Vec::new();
    };
    let Some(record) =
        records(world).and_then(|records| records.into_iter().find(|r| r.uuid == uuid))
    else {
        return Vec::new();
    };
    (EQUIPMENT..REAL_SLOTS)
        .filter(|&slot| {
            record
                .slots
                .get(slot)
                .and_then(Option::as_deref)
                .is_some_and(&predicate)
        })
        .collect()
}

pub fn has_item(world: World<'_>, ivy: Entity<'_>, item_id: &str) -> bool {
    !taming::is_tamed(ivy)
        || !storage_slots(world, ivy, |stack| matches_id(stack, item_id)).is_empty()
}

pub fn has_cooked_food(world: World<'_>, ivy: Entity<'_>) -> bool {
    !taming::is_tamed(ivy) || !storage_slots(world, ivy, cooked_food).is_empty()
}

pub fn consume_one(
    world: World<'_>,
    ivy: Entity<'_>,
    item_id: &str,
    remainder: Option<&str>,
) -> bool {
    consume_storage(world, ivy, |stack| matches_id(stack, item_id), remainder)
}

pub fn consume_cooked_food(world: World<'_>, ivy: Entity<'_>) -> bool {
    consume_storage(world, ivy, cooked_food, None)
}

fn consume_storage(
    world: World<'_>,
    ivy: Entity<'_>,
    predicate: impl Fn(&[u8]) -> bool,
    remainder: Option<&str>,
) -> bool {
    if !taming::is_tamed(ivy) {
        return true;
    }
    for slot in storage_slots(world, ivy, &predicate) {
        if mutate_stack(world, ivy, slot, |stack| {
            if !predicate(stack) {
                return None;
            }
            let count = STACKS.get()?.info(stack)?.count;
            consume_stack(stack, count, remainder)
        }) {
            return true;
        }
    }
    false
}

fn consume_stack(stack: &[u8], count: u32, remainder: Option<&str>) -> Option<Option<Vec<u8>>> {
    if count == 1 {
        return match remainder {
            None => Some(None),
            Some(id) => Some(Some(single_stack(id)?)),
        };
    }
    // shortcut: Java's milk bucket is unstackable. Refuse exotic stacked items
    // with remainders until a multi-slot atomic transaction is needed.
    if count == 0 || remainder.is_some() {
        return None;
    }
    let mut root: HashMap<String, Value> = fastnbt::from_bytes(stack).ok()?;
    root.insert("count".into(), Value::Int(i32::try_from(count - 1).ok()?));
    Some(Some(fastnbt::to_bytes(&root).ok()?))
}

fn single_stack(id: &str) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(id.to_owned())),
        ("count", Value::Int(1)),
        ("components", Value::Compound(HashMap::new())),
    ]))
    .ok()
}

// NBT compound order is not meaningful and can change on host round trips.
fn equivalent_stack(left: &[u8], right: &[u8]) -> bool {
    left == right
        || match (
            fastnbt::from_bytes::<HashMap<String, Value>>(left),
            fastnbt::from_bytes::<HashMap<String, Value>>(right),
        ) {
            (Ok(left), Ok(right)) => left == right,
            _ => false,
        }
}

fn unbreaking_level(enchantments: Option<Value>) -> u32 {
    let Some(Value::Compound(mut map)) = enchantments else {
        return 0;
    };
    if let Some(Value::Compound(levels)) = map.remove("levels") {
        map = levels;
    }
    match map
        .get("minecraft:unbreaking")
        .or_else(|| map.get("unbreaking"))
    {
        Some(Value::Int(level)) => (*level).clamp(0, 255) as u32,
        _ => 0,
    }
}

fn weapon_wear(amount: u32, level: u32, mut random: impl FnMut(u64) -> u64) -> u32 {
    if level == 0 {
        return amount;
    }
    (0..amount)
        .filter(|_| random(u64::from(level) + 1) == 0)
        .count() as u32
}

fn armor_wear(amount: u32, level: u32, mut random: impl FnMut(u64) -> u64) -> u32 {
    if level == 0 {
        return amount;
    }
    (0..amount)
        .filter(|_| random(10) < 6 || random(u64::from(level) + 1) == 0)
        .count() as u32
}

fn damage_stack(stack: &[u8], damage: u32, max: u32, amount: u32) -> Option<Option<Vec<u8>>> {
    let damage = damage.saturating_add(amount);
    if damage >= max {
        return Some(None);
    }
    let mut root: HashMap<String, Value> = fastnbt::from_bytes(stack).ok()?;
    let Value::Compound(components) = root
        .entry("components".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    components.remove("!minecraft:damage");
    components.remove("!damage");
    components.remove("damage");
    components.insert(
        "minecraft:damage".into(),
        Value::Int(i32::try_from(damage).ok()?),
    );
    Some(Some(fastnbt::to_bytes(&root).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expected_weapon_detects_replacement_and_ignores_nbt_order() {
        let sword = single_stack("minecraft:iron_sword").unwrap();
        let replacement = single_stack("minecraft:diamond_sword").unwrap();
        let same: HashMap<String, Value> = fastnbt::from_bytes(&sword).unwrap();
        assert!(equivalent_stack(&sword, &fastnbt::to_bytes(&same).unwrap()));
        assert!(!equivalent_stack(&sword, &replacement));
        assert!(!equivalent_stack(
            &sword,
            &damage_stack(&sword, 0, 250, 1).unwrap().unwrap()
        ));
    }

    #[test]
    fn fire_resistance_only_matches_fire_tag() {
        let types = |tag: &str| {
            Some(Value::Compound(HashMap::from([(
                "types".into(),
                Value::String(tag.into()),
            )])))
        };
        assert!(fire_resistant(types("#minecraft:is_fire")));
        assert!(!fire_resistant(types("#minecraft:is_explosion")));
        assert!(!fire_resistant(None));
    }

    #[test]
    fn unbreaking_rolls_once_per_point_of_weapon_wear() {
        assert_eq!(weapon_wear(3, 0, |_| panic!("no roll needed")), 3);
        let mut rolls = [0, 3, 1, 0].into_iter();
        assert_eq!(
            weapon_wear(4, 3, |bound| {
                assert_eq!(bound, 4);
                rolls.next().unwrap()
            }),
            2
        );
        assert_eq!(weapon_wear(1, 3, |_| 1), 0);
        assert_eq!(weapon_wear(1, 3, |_| 0), 1);
    }

    #[test]
    fn armor_unbreaking_keeps_the_vanilla_sixty_percent_wear_chance() {
        let mut rolls = [5, 6, 1, 9, 0].into_iter();
        assert_eq!(armor_wear(3, 3, |_| rolls.next().unwrap()), 2);
        assert_eq!(armor_wear(3, 0, |_| panic!("no roll needed")), 3);
    }

    #[test]
    fn consume_preserves_components_and_returns_bucket() {
        let mut root: HashMap<String, Value> =
            fastnbt::from_bytes(&single_stack("saintsdragons:arrow_of_venom").unwrap()).unwrap();
        root.insert("count".into(), Value::Int(2));
        root.insert(
            "components".into(),
            Value::Compound(HashMap::from([(
                "minecraft:repair_cost".into(),
                Value::Int(7),
            )])),
        );
        let stack = fastnbt::to_bytes(&root).unwrap();
        let next = consume_stack(&stack, 2, None).unwrap().unwrap();
        let next_root: HashMap<String, Value> = fastnbt::from_bytes(&next).unwrap();
        assert_eq!(next_root["count"], Value::Int(1));
        assert_eq!(next_root["components"], root["components"]);
        assert!(matches_id(&next, "saintsdragons:arrow_of_venom"));
        assert!(!matches_id(&next, "minecraft:arrow"));
        assert_eq!(consume_stack(&next, 1, None), Some(None));
        let milk = single_stack("minecraft:milk_bucket").unwrap();
        let bucket = consume_stack(&milk, 1, Some("minecraft:bucket"))
            .unwrap()
            .unwrap();
        assert!(matches_id(&bucket, "bucket"));
        assert_eq!(consume_stack(&milk, 2, Some("minecraft:bucket")), None);
    }

    #[test]
    fn unbreaking_reads_current_and_legacy_component_shapes() {
        let levels = HashMap::from([("minecraft:unbreaking".into(), Value::Int(3))]);
        assert_eq!(unbreaking_level(Some(Value::Compound(levels.clone()))), 3);
        assert_eq!(
            unbreaking_level(Some(Value::Compound(HashMap::from([(
                "levels".into(),
                Value::Compound(levels)
            ),])))),
            3
        );
        assert_eq!(unbreaking_level(None), 0);
    }

    #[test]
    fn wear_preserves_other_components_and_removes_broken_stack() {
        let root = HashMap::from([
            (
                "id".to_owned(),
                Value::String("minecraft:diamond_sword".into()),
            ),
            ("count".to_owned(), Value::Int(1)),
            (
                "components".to_owned(),
                Value::Compound(HashMap::from([(
                    "minecraft:repair_cost".to_owned(),
                    Value::Int(7),
                )])),
            ),
        ]);
        let stack = fastnbt::to_bytes(&root).unwrap();
        let changed = damage_stack(&stack, 2, 10, 3).unwrap().unwrap();
        let parsed: HashMap<String, Value> = fastnbt::from_bytes(&changed).unwrap();
        let Value::Compound(components) = &parsed["components"] else {
            panic!()
        };
        assert_eq!(components["minecraft:damage"], Value::Int(5));
        assert_eq!(components["minecraft:repair_cost"], Value::Int(7));
        assert_eq!(damage_stack(&stack, 8, 10, 2), Some(None));
    }
}
