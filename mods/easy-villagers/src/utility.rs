//! Survival utility stations from Easy Villagers 1.1.49+26.4.
//!
//! Inventories, captured villagers and progress live in the same persisted
//! block-entity record, and each actor uses an incarnation-aware CAS update.

use std::{
    collections::{HashMap, HashSet},
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use fastnbt::{ByteArray, IntArray, Value};
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Content, EntitySnapshot, World},
    interaction::{BlockUseResult, UseBlock},
    inventory_menu::{
        self, Access, Action, Control, ManagedChange, ManagedSlots, MenuKind, Validity,
    },
    item_input::{Offer, Take},
    native_screen::{Layout, Role, Slot, State as ScreenState, Texture, TextureRegion},
    player_transactions::{BlockEntityEdit, SlotEdit},
};

use crate::{RUNTIME, capsule};

pub(crate) mod banks;
mod merchant;

type Compound = HashMap<String, Value>;
type Bank = [Option<Vec<u8>>; 4];

// Keep the station's state machine independent of the host's loot evaluator.
type HarvestDrops = Vec<(Vec<u8>, u32)>;

trait Harvest {
    fn crop_max_age(&self, seed: &str) -> Option<i32>;
    fn crop_drops(&self, seed: &str, age: i32, pos: Pos, random: i64) -> Option<HarvestDrops>;
    fn golem_drops(&self, pos: Pos, random: i64) -> Option<HarvestDrops>;
}

struct WorldHarvest<'a> {
    world: World<'a>,
    runtime: &'a crate::Runtime,
}

impl WorldHarvest<'_> {
    fn limits(&self, drops: Vec<Vec<u8>>) -> Option<HarvestDrops> {
        let stacks = self.runtime.stacks?;
        drops
            .into_iter()
            .map(|stack| {
                let info = stacks.info(&stack)?;
                Some((stack, info.max_count))
            })
            .collect()
    }
}

impl Harvest for WorldHarvest<'_> {
    fn crop_max_age(&self, seed: &str) -> Option<i32> {
        let loot = self.runtime.loot;
        let state = loot.item_block_state(seed)?;
        let (_, max) = loot.integer_state(state, "age", 0)?;
        Some(max)
    }

    fn crop_drops(&self, seed: &str, age: i32, pos: Pos, random: i64) -> Option<HarvestDrops> {
        let loot = self.runtime.loot;
        let state = loot.item_block_state(seed)?;
        let (state, _) = loot.integer_state(state, "age", age)?;
        self.limits(loot.roll_block(self.world, pos, state, &[], random)?)
    }

    fn golem_drops(&self, pos: Pos, random: i64) -> Option<HarvestDrops> {
        self.limits(self.runtime.loot.roll_entity(
            self.world,
            pos,
            "minecraft:entities/iron_golem",
            "minecraft:iron_golem",
            "minecraft:lava",
            random,
        )?)
    }
}

fn seed_allowed(id: &str) -> bool {
    RUNTIME.get().is_some_and(|runtime| {
        valid_crop(
            id,
            &crate::config::get(),
            |tag, item| runtime.tags.contains("item", tag, item),
            |item| runtime.loot.item_block_state(item).is_some(),
        )
    })
}

fn valid_crop(
    id: &str,
    settings: &crate::config::Settings,
    in_tag: impl Fn(&str, &str) -> bool,
    is_block_item: impl Fn(&str) -> bool,
) -> bool {
    // FarmerTileentity.getSeedCrop requires all three conditions.
    is_block_item(id)
        && in_tag("minecraft:villager_plantable_seeds", id)
        && settings.crop_allowed(id, in_tag)
}

const RECORD: &str = "EasyVillagersUtility";
// Host permits 2 MiB block-entity snapshots. A breeder can hold two villagers
// with up to 64 KiB of preserved NBT each, plus several item-backed capsules.
// Give utility stations enough headroom without exhausting the host ceiling.
const MAX_STATE: usize = 1024 * 1024;
const INTERVAL: u64 = 20;
static VILLAGER_COUNTER: AtomicU64 = AtomicU64::new(1);
static STATION_MENU: OnceLock<MenuKind> = OnceLock::new();

pub fn register_station_menus(
    menus: inventory_menu::Managed,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    // The SDK registers one managed callback set per mod. The view ID and
    // opening context distinguish the resident viewer from the machine banks.
    let kind = menus.register(
        reg,
        |event| {
            if banks::is_context(event.context) {
                banks::changed(event);
            } else if event.change.inventory & 1 == 0 {
                station_changed(event);
            } else {
                viewer_changed(event);
            }
        },
        |event| {
            if event.inventory & 3 == 2 {
                banks::select_offer(event);
            } else {
                station_trade(event);
            }
        },
        |event| {
            if banks::is_context(event.context) {
                banks::valid(event)
            } else if event.inventory & 1 == 0 {
                station_valid(event)
            } else {
                viewer_valid(event)
            }
        },
        |context, slot, bytes| {
            if banks::is_context(context) {
                banks::accepts(context, slot, bytes)
            } else if context.len() == 12 {
                station_accepts(context, slot, bytes)
            } else {
                viewer_accepts(context, slot, bytes)
            }
        },
        |context, bytes| {
            if banks::is_context(context) {
                u64::from(banks::accepts(context, 0, bytes)) * 0x0f
            } else if context.len() == 12 {
                station_route(context, bytes)
            } else {
                viewer_route(context, bytes)
            }
        },
    )?;
    STATION_MENU
        .set(kind)
        .map_err(|_| RegistrationError::DuplicateId)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Kind {
    Trader,
    Breeder,
    Incubator,
    Converter,
    Farmer,
    IronFarm,
    InventoryViewer,
}

pub const TRADER: &str = crate::release_machine_owners::TRADER[0];
pub const FARMER: &str = crate::release_machine_owners::FARMER[0];
pub const IRON_FARM: &str = crate::release_machine_owners::IRON_FARM[0];
pub const BLOCKS: [&str; 7] = crate::release_machine_owners::UTILITY_NATIVE_IDS;

impl Kind {
    fn ticks_individually(self) -> bool {
        matches!(self, Self::Breeder | Self::Incubator | Self::Converter)
    }

    fn id(self) -> &'static str {
        match self {
            Self::Trader => BLOCKS[0],
            Self::Breeder => BLOCKS[1],
            Self::Incubator => BLOCKS[2],
            Self::Converter => BLOCKS[3],
            Self::Farmer => BLOCKS[4],
            Self::IronFarm => BLOCKS[5],
            Self::InventoryViewer => BLOCKS[6],
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Trader => "Trader",
            Self::Breeder => "Breeder",
            Self::Incubator => "Incubator",
            Self::Converter => "Converter",
            Self::Farmer => "Farmer",
            Self::IronFarm => "Iron Farm",
            Self::InventoryViewer => "Inventory Viewer",
        }
    }

    fn all() -> [Self; 7] {
        [
            Self::Trader,
            Self::Breeder,
            Self::Incubator,
            Self::Converter,
            Self::Farmer,
            Self::IronFarm,
            Self::InventoryViewer,
        ]
    }
}

pub(crate) fn presentation(state: u32, facing: u8, saved: &[u8]) -> Option<String> {
    let kind = from_state(state)?;
    let machine = Machine::read(kind, saved)?;
    let model = match kind {
        Kind::Trader => machine.workstation.as_deref(),
        Kind::Farmer => machine.seed.as_deref(),
        _ => None,
    };
    let settings = crate::config::get();
    let zombified =
        kind == Kind::Converter && (60..120 + settings.converting_time).contains(&machine.progress);
    let mut visual = crate::presentation_json(
        facing,
        model,
        machine.villagers.iter().flatten().map(Vec::as_slice),
        (kind == Kind::Farmer).then_some(machine.crop_age),
        zombified,
    );
    if zombified && machine.progress >= 120 {
        visual["curing"] = true.into();
    }
    if kind == Kind::IronFarm
        && (settings.iron_farm_spawn_time - 200..settings.iron_farm_spawn_time)
            .contains(&machine.progress)
    {
        visual["golem"] = true.into();
    }
    Some(visual.to_string())
}

fn from_state(state: u32) -> Option<Kind> {
    let id = crate::blocks::lookup(state)?.id;
    Kind::all().into_iter().find(|kind| kind.id() == id)
}

pub fn register(content: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for kind in Kind::all() {
        crate::blocks::register(content, reg, kind.id(), kind.title())?;
    }
    Ok(())
}

fn blob(bytes: &[u8]) -> Value {
    Value::ByteArray(ByteArray::new(
        bytes.iter().map(|byte| *byte as i8).collect(),
    ))
}

fn unblob(value: &Value) -> Option<Vec<u8>> {
    if let Value::ByteArray(bytes) = value {
        Some(bytes.iter().map(|byte| *byte as u8).collect())
    } else {
        None
    }
}

fn stack_info(bytes: &[u8]) -> Option<(Compound, String, i32)> {
    let fields: Compound = fastnbt::from_bytes(bytes).ok()?;
    let Value::String(id) = fields.get("id")? else {
        return None;
    };
    if !id.contains(':') || id == "minecraft:air" {
        return None;
    }
    let count = match fields.get("count")? {
        Value::Int(count) => *count,
        Value::Byte(count) => i32::from(*count),
        _ => return None,
    };
    let maximum = match fields.get("components") {
        None => 99,
        Some(Value::Compound(components)) => match components.get("minecraft:max_stack_size") {
            None => 99,
            Some(Value::Int(maximum)) if (1..=99).contains(maximum) => *maximum,
            _ => return None,
        },
        Some(_) => return None,
    };
    (count > 0 && count <= maximum).then(|| (fields.clone(), id.clone(), count))
}

fn stack_id(bytes: &[u8]) -> Option<String> {
    stack_info(bytes).map(|(_, id, _)| id)
}

fn stack_count(bytes: &[u8]) -> Option<i32> {
    stack_info(bytes).map(|(_, _, count)| count)
}

fn with_count(bytes: &[u8], count: i32) -> Option<Vec<u8>> {
    if !(1..=99).contains(&count) {
        return None;
    }
    let (mut fields, _, _) = stack_info(bytes)?;
    fields.insert("count".into(), Value::Int(count));
    fastnbt::to_bytes(&fields).ok()
}

fn make_stack(id: &str, count: i32) -> Option<Vec<u8>> {
    (1..=99).contains(&count).then_some(())?;
    fastnbt::to_bytes(&Compound::from([
        ("id".into(), Value::String(id.into())),
        ("count".into(), Value::Int(count)),
    ]))
    .ok()
}

fn same_item(left: &[u8], right: &[u8]) -> bool {
    let (mut a, _, _) = match stack_info(left) {
        Some(data) => data,
        None => return false,
    };
    let (mut b, _, _) = match stack_info(right) {
        Some(data) => data,
        None => return false,
    };
    a.remove("count");
    b.remove("count");
    // The hopper decodes and reserializes its peek. Pumpkin writes empty
    // patches and the default colors list omitted by saved villager items.
    for fields in [&mut a, &mut b] {
        let Some(Value::Compound(components)) = fields.get_mut("components") else {
            continue;
        };
        if let Some(Value::Compound(model)) = components.get_mut("minecraft:custom_model_data")
            && matches!(model.get("colors"), Some(Value::List(colors)) if colors.is_empty())
        {
            model.remove("colors");
        }
        if components.is_empty() {
            fields.remove("components");
        }
    }
    a == b
}

/// The native output ABI peeks with no expected stack, then commits exactly
/// one item after the hopper has room. Never mutate on peek or a stale match.
pub(crate) fn take_automation_slot(
    slot: &mut Option<Vec<u8>>,
    expected: Option<&[u8]>,
) -> Option<Vec<u8>> {
    let stored = slot.as_deref()?;
    let one = with_count(stored, 1)?;
    if let Some(expected) = expected {
        if stack_count(expected) != Some(1) || !same_item(&one, expected) {
            return None;
        }
        let count = stack_count(stored)?;
        *slot = if count == 1 {
            None
        } else {
            Some(with_count(stored, count - 1)?)
        };
    }
    Some(one)
}

/// Accept at most maximum units; mutate the bank only after all slots decode.
fn insert(bank: &mut [Option<Vec<u8>>], stack: &[u8], maximum: u32) -> u32 {
    if maximum == 0 {
        return 0;
    }
    let Some((_, id, count)) = stack_info(stack) else {
        return 0;
    };
    if id == capsule::ITEM && count != 1 {
        return 0;
    }
    let max = i32::try_from(maximum).unwrap_or(99).clamp(1, 99);
    if count > max {
        return 0;
    }
    if bank.iter().flatten().any(|item| stack_info(item).is_none()) {
        return 0;
    }
    let mut next = bank.to_vec();
    let mut left = count;
    for slot in next.iter_mut().flatten() {
        if !same_item(slot, stack) {
            continue;
        }
        let occupied = stack_count(slot).unwrap_or(99);
        let taken = left.min((max - occupied).max(0));
        if taken > 0 {
            let Some(replacement) = with_count(slot, occupied + taken) else {
                return 0;
            };
            *slot = replacement;
            left -= taken;
        }
        if left == 0 {
            break;
        }
    }
    for slot in &mut next {
        if left == 0 {
            break;
        }
        if slot.is_some() {
            continue;
        }
        let taken = left.min(max);
        let Some(replacement) = with_count(stack, taken) else {
            return 0;
        };
        *slot = Some(replacement);
        left -= taken;
    }
    let accepted = count - left;
    if accepted > 0 {
        bank.clone_from_slice(&next);
    }
    accepted as u32
}

fn nutrition(id: &str) -> i32 {
    match id {
        "minecraft:bread" => 4,
        "minecraft:carrot" | "minecraft:potato" | "minecraft:beetroot" => 1,
        _ => 0,
    }
}

fn effective_component(stack: &[u8], fields: &Compound, id: &str) -> Option<Value> {
    if let Some(runtime) = RUNTIME.get() {
        let saved = runtime.stacks?.component(stack, id)?;
        let mut component: Compound = fastnbt::from_bytes(&saved).ok()?;
        return component.remove("value");
    }
    // Pure state-machine tests have no native registry.
    let Some(Value::Compound(components)) = fields.get("components") else {
        return None;
    };
    if components.contains_key(&format!("!{id}")) {
        return None;
    }
    components.get(id).cloned()
}

fn food_value(stack: &[u8]) -> i32 {
    let Some((fields, id, _)) = stack_info(stack) else {
        return 0;
    };
    // BreederTileentity.canBreed and removeBreedingItems read the effective
    // VILLAGER_FOOD, including native defaults and explicit removals.
    match effective_component(stack, &fields, "minecraft:villager_food") {
        Some(Value::Int(value)) => value.clamp(0, 24),
        Some(Value::Compound(food)) => match food.get("nutrition") {
            Some(Value::Int(value)) => (*value).clamp(0, 24),
            _ => 0,
        },
        None if RUNTIME.get().is_none()
            && !matches!(fields.get("components"), Some(Value::Compound(components)) if components.contains_key("!minecraft:villager_food")) =>
        {
            // Standalone tests use the vanilla defaults without a registry.
            nutrition(&id)
        }
        _ => 0,
    }
}

fn is_weakness(bytes: &[u8]) -> bool {
    let Some((fields, id, _)) = stack_info(bytes) else {
        return false;
    };
    // ConverterTileentity.isWeakness checks the potion component, not the
    // carrier item. Tipped arrows can therefore also supply weakness.
    // Never consume a unique captured villager as a commodity.
    if id == capsule::ITEM {
        return false;
    }
    let Some(Value::Compound(contents)) =
        effective_component(bytes, &fields, "minecraft:potion_contents")
    else {
        return false;
    };
    matches!(contents.get("potion"), Some(Value::String(p)) if matches!(p.strip_prefix("minecraft:").unwrap_or(p), "weakness" | "long_weakness"))
}

fn take_one(bank: &mut Bank, index: usize) -> bool {
    let Some(bytes) = bank.get(index).and_then(Option::as_deref) else {
        return false;
    };
    let Some(count) = stack_count(bytes) else {
        return false;
    };
    let next = if count == 1 {
        None
    } else {
        with_count(bytes, count - 1)
    };
    if count > 1 && next.is_none() {
        return false;
    }
    bank[index] = next;
    true
}

fn take_breeding_food(bank: &mut Bank) -> bool {
    let total: i32 = bank
        .iter()
        .flatten()
        .filter_map(|slot| Some(food_value(slot) * stack_count(slot)?))
        .sum();
    if total < 24 {
        return false;
    }
    let mut next = bank.clone();
    let mut obtained = 0;
    for index in 0..next.len() {
        let Some(bytes) = next[index].as_deref() else {
            continue;
        };
        let value = food_value(bytes);
        if value == 0 {
            continue;
        }
        let Some(count) = stack_count(bytes) else {
            return false;
        };
        let taken = count.min((24 - obtained + value - 1) / value);
        obtained += taken * value;
        next[index] = if taken == count {
            None
        } else {
            with_count(bytes, count - taken)
        };
        if obtained >= 24 {
            *bank = next;
            return true;
        }
    }
    false
}

fn take_conversion_items(bank: &mut Bank) -> bool {
    // ConverterTileentity.java:122-143 selects the last resource of each
    // kind, then extracts one of each by resource identity.
    let apple = bank
        .iter()
        .rev()
        .flatten()
        .find(|stack| stack_id(stack).as_deref() == Some("minecraft:golden_apple"));
    let potion = bank.iter().rev().flatten().find(|stack| is_weakness(stack));
    let (Some(apple), Some(potion)) = (apple, potion) else {
        return false;
    };
    let mut next = bank.clone();
    for resource in [apple, potion] {
        let Some(index) = next.iter().position(|slot| {
            slot.as_deref()
                .is_some_and(|stack| same_item(stack, resource))
        }) else {
            return false;
        };
        if !take_one(&mut next, index) {
            return false;
        }
    }
    *bank = next;
    true
}

fn age(bytes: &[u8]) -> Option<i32> {
    let fields: Compound = fastnbt::from_bytes(bytes).ok()?;
    match fields.get("Age") {
        Some(Value::Int(age)) => Some(*age),
        None => Some(0),
        _ => None,
    }
}

fn set_age(bytes: &mut Vec<u8>, next: i32) -> bool {
    let Ok(mut fields) = fastnbt::from_bytes::<Compound>(bytes) else {
        return false;
    };
    fields.insert("Age".into(), Value::Int(next));
    let Ok(updated) = fastnbt::to_bytes(&fields) else {
        return false;
    };
    if capsule::validate_mob(&updated).is_err() {
        return false;
    }
    *bytes = updated;
    true
}

pub(crate) fn advance_age(bytes: &mut Vec<u8>, amount: i32) -> bool {
    let Some(previous) = age(bytes) else {
        return false;
    };
    if previous >= 0 {
        // Vanilla adult villagers stay at age zero. Advancing them forever
        // would churn the chunk's NBT on every scheduler wakeup.
        return false;
    }
    set_age(bytes, previous.saturating_add(amount).min(0))
}

pub(crate) fn is_baby(villager: &[u8]) -> bool {
    age(villager).is_some_and(|age| age < 0)
}

fn is_adult(villager: &[u8]) -> bool {
    age(villager).is_some_and(|age| age >= 0)
}

fn farmer_profession(villager: &[u8]) -> bool {
    let Ok(fields) = fastnbt::from_bytes::<Compound>(villager) else {
        return false;
    };
    matches!(fields.get("VillagerData"), Some(Value::Compound(data)) if data.get("profession") == Some(&Value::String("minecraft:farmer".into())))
}

fn convert_farmer(villager: &mut Vec<u8>) {
    let Ok(mut fields) = fastnbt::from_bytes::<Compound>(villager.as_slice()) else {
        return;
    };
    let can_change_profession = match fields.get("Xp") {
        None => true,
        Some(Value::Int(xp)) => *xp <= 0,
        _ => false,
    };
    if !can_change_profession {
        return;
    }
    let Some(Value::Compound(data)) = fields.get_mut("VillagerData") else {
        return;
    };
    if matches!(
        data.get("profession"),
        Some(Value::String(id)) if id == "minecraft:nitwit" || id == "minecraft:farmer"
    ) {
        return;
    }
    data.insert(
        "profession".into(),
        Value::String("minecraft:farmer".into()),
    );
    // A profession change invalidates the old profession's merchant offers.
    fields.remove("Offers");
    if let Ok(bytes) = fastnbt::to_bytes(&fields) {
        *villager = bytes;
    }
}

/// A novice without trade XP adopts the profession of an installed jobsite.
/// Experienced villagers and nitwits retain their career and their offers.
pub(crate) fn assign_workstation(villager: &mut Vec<u8>, id: &str) -> bool {
    let Some(profession) = crate::station::workstation_profession(id) else {
        return false;
    };
    let Ok(mut fields) = fastnbt::from_bytes::<Compound>(villager) else {
        return false;
    };
    let can_change_profession = match fields.get("Xp") {
        None => true,
        Some(Value::Int(xp)) => *xp <= 0,
        _ => false,
    };
    if !can_change_profession {
        return false;
    }
    let Some(Value::Compound(data)) = fields.get_mut("VillagerData") else {
        return false;
    };
    if data.get("profession") == Some(&Value::String("minecraft:nitwit".into())) {
        return false;
    }
    if matches!(data.get("profession"), Some(Value::String(current)) if *current == profession) {
        return false;
    }
    data.insert("profession".into(), Value::String(profession));
    // A novice changing jobs must not keep offers from its old profession.
    fields.remove("Offers");
    let Ok(saved) = fastnbt::to_bytes(&fields) else {
        return false;
    };
    if capsule::validate_mob(&saved).is_err() {
        return false;
    }
    *villager = saved;
    true
}

/// The villager's eight native inventory stacks are stored in the entity's
/// own `Inventory` list, not a secondary container that could be lost when
/// the capsule is released. Existing custom item fields remain intact.
fn viewer_items(villager: &[u8]) -> Option<Vec<Option<Vec<u8>>>> {
    let data: Compound = fastnbt::from_bytes(villager).ok()?;
    let items = match data.get("Inventory") {
        None => &[][..],
        Some(Value::List(items)) => &items[..],
        _ => return None,
    };
    if items.len() > 8 {
        return None;
    }
    let mut slots = vec![None; 8];
    for (index, value) in items.iter().enumerate() {
        let Value::Compound(fields) = value else {
            return None;
        };
        if fields.is_empty() {
            continue;
        }
        let mut stack = fields.clone();
        let target = match stack.remove("Slot") {
            None => index,
            Some(Value::Byte(slot)) if (0..8).contains(&slot) => slot as usize,
            _ => return None,
        };
        let saved = fastnbt::to_bytes(&stack).ok()?;
        stack_info(&saved)?;
        if slots[target].replace(saved).is_some() {
            return None;
        }
    }
    Some(slots)
}

fn viewer_replace(villager: &[u8], slots: &[Option<Vec<u8>>]) -> Option<Vec<u8>> {
    if slots.len() != 8 {
        return None;
    }
    let mut data: Compound = fastnbt::from_bytes(villager).ok()?;
    // Native villager snapshots are compact lists. While installed, the
    // viewer exposes fixed slots: taking an earlier item must not move a
    // later item under a player's selection or a pending hopper peek.
    // Preserve holes with slot tags; the native release loader reads the
    // item compounds themselves and ignores the extra Slot field.
    let tagged = matches!(data.get("Inventory"), Some(Value::List(items)) if items.iter().any(|item| matches!(item, Value::Compound(fields) if fields.contains_key("Slot"))))
        || slots
            .iter()
            .skip_while(|slot| slot.is_some())
            .any(Option::is_some);
    let mut items = Vec::new();
    for (index, saved) in slots.iter().enumerate() {
        let Some(saved) = saved.as_deref() else {
            continue;
        };
        let mut fields: Compound = fastnbt::from_bytes(saved).ok()?;
        fields.remove("Slot");
        stack_info(saved)?;
        if tagged {
            fields.insert("Slot".into(), Value::Byte(index as i8));
        }
        items.push(Value::Compound(fields));
    }
    data.insert("Inventory".into(), Value::List(items));
    let updated = fastnbt::to_bytes(&data).ok()?;
    capsule::validate_mob(&updated).ok()?;
    Some(updated)
}

/// Inventory Viewer armor slots follow the vanilla boots-to-head order.
const ARMOR_KEYS: [&str; 4] = ["feet", "legs", "chest", "head"];

fn viewer_armor(villager: &[u8]) -> Option<[Option<Vec<u8>>; 4]> {
    let data: Compound = fastnbt::from_bytes(villager).ok()?;
    let saved = match data.get("equipment") {
        Some(Value::Compound(equipment)) => ARMOR_KEYS.map(|key| equipment.get(key)),
        Some(_) => return None,
        None => match data.get("ArmorItems") {
            Some(Value::List(items)) if items.len() == 4 => {
                std::array::from_fn(|index| items.get(index))
            }
            Some(_) => return None,
            None => [None; 4],
        },
    };
    let mut armor = [None, None, None, None];
    for (slot, value) in armor.iter_mut().zip(saved) {
        let Some(value) = value else { continue };
        let Value::Compound(fields) = value else {
            return None;
        };
        if !fields.is_empty() {
            let encoded = fastnbt::to_bytes(fields).ok()?;
            stack_info(&encoded)?;
            *slot = Some(encoded);
        }
    }
    Some(armor)
}

fn viewer_replace_armor(villager: &[u8], armor: &[Option<Vec<u8>>; 4]) -> Option<Vec<u8>> {
    let mut data: Compound = fastnbt::from_bytes(villager).ok()?;
    let mut equipment = match data.remove("equipment") {
        Some(Value::Compound(equipment)) => equipment,
        Some(_) => return None,
        None => Compound::new(),
    };
    for (key, item) in ARMOR_KEYS.into_iter().zip(armor) {
        if let Some(bytes) = item {
            let fields: Compound = fastnbt::from_bytes(bytes).ok()?;
            equipment.insert(key.into(), Value::Compound(fields));
        } else {
            equipment.remove(key);
        }
    }
    data.remove("ArmorItems");
    data.insert("equipment".into(), Value::Compound(equipment));
    let updated = fastnbt::to_bytes(&data).ok()?;
    capsule::validate_mob(&updated).ok()?;
    Some(updated)
}

fn armor_slot(id: &str) -> Option<usize> {
    if id.ends_with("_boots") {
        Some(0)
    } else if id.ends_with("_leggings") {
        Some(1)
    } else if id.ends_with("_chestplate") || id == "minecraft:elytra" {
        Some(2)
    } else if id.ends_with("_helmet")
        || matches!(id, "minecraft:carved_pumpkin" | "minecraft:player_head")
    {
        Some(3)
    } else {
        None
    }
}

fn viewer_put(villager: &mut Vec<u8>, incoming: &[u8], limit: u32) -> u32 {
    if let Some((_, id, count)) = stack_info(incoming)
        && count == 1
        && limit == 1
        && let Some(slot) = if RUNTIME.get().is_some() {
            native_armor_slot(incoming)
        } else {
            armor_slot(&id)
        }
        && let Some(mut armor) = viewer_armor(villager)
        && armor[slot].is_none()
    {
        armor[slot] = Some(incoming.to_vec());
        if let Some(next) = viewer_replace_armor(villager, &armor) {
            *villager = next;
            return 1;
        }
    }
    viewer_put_inventory(villager, incoming, limit)
}

fn viewer_put_inventory(villager: &mut Vec<u8>, incoming: &[u8], limit: u32) -> u32 {
    let Some(mut slots) = viewer_items(villager) else {
        return 0;
    };
    let received = insert(&mut slots, incoming, limit);
    if received == 0 {
        return 0;
    }
    let Some(next) = viewer_replace(villager, &slots) else {
        return 0;
    };
    *villager = next;
    received
}

fn viewer_preview(villager: &[u8]) -> Option<Vec<Option<Vec<u8>>>> {
    let mut slots = viewer_items(villager)?;
    slots.extend(viewer_armor(villager)?);
    slots.resize(18, None);
    Some(slots)
}

#[derive(Clone, Copy)]
struct ViewerContext {
    position: Pos,
    incarnation: u64,
    generation: u64,
    farmer: bool,
}

impl ViewerContext {
    fn encode(self) -> [u8; 29] {
        let mut bytes = [0; 29];
        bytes[0..4].copy_from_slice(&self.position.x.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.position.y.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.position.z.to_le_bytes());
        bytes[12..20].copy_from_slice(&self.incarnation.to_le_bytes());
        bytes[20..28].copy_from_slice(&self.generation.to_le_bytes());
        bytes[28] = u8::from(self.farmer);
        bytes
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != 29 || bytes[28] > 1 {
            return None;
        }
        Some(Self {
            position: Pos {
                x: i32::from_le_bytes(bytes[0..4].try_into().ok()?),
                y: i32::from_le_bytes(bytes[4..8].try_into().ok()?),
                z: i32::from_le_bytes(bytes[8..12].try_into().ok()?),
            },
            incarnation: u64::from_le_bytes(bytes[12..20].try_into().ok()?),
            generation: u64::from_le_bytes(bytes[20..28].try_into().ok()?),
            farmer: bytes[28] != 0,
        })
    }

    fn snapshot(self, world: World<'_>) -> Option<(content::EntitySnapshot, Machine)> {
        let snapshot = world.entity_snapshot(self.position)?;
        if snapshot.incarnation != self.incarnation
            || from_state(snapshot.state) != Some(Kind::InventoryViewer)
        {
            return None;
        }
        let machine = Machine::read(Kind::InventoryViewer, &snapshot.nbt)?;
        if machine.viewer_generation != self.generation || machine.villagers[0].is_none() {
            return None;
        }
        Some((snapshot, machine))
    }
}

fn viewer_valid(event: Validity<'_>) -> bool {
    let Some(context) = ViewerContext::decode(event.context) else {
        return false;
    };
    let pos = event.player.position();
    let distance = (pos.x - f64::from(context.position.x) - 0.5).powi(2)
        + (pos.y - f64::from(context.position.y) - 0.5).powi(2)
        + (pos.z - f64::from(context.position.z) - 0.5).powi(2);
    distance <= 64.0 && context.snapshot(event.world).is_some()
}

fn native_armor_slot(bytes: &[u8]) -> Option<usize> {
    use moddedmc_api::equipment::Slot;
    match RUNTIME.get()?.equipment.stack_slot(bytes)? {
        Slot::Feet => Some(0),
        Slot::Legs => Some(1),
        Slot::Chest => Some(2),
        Slot::Head => Some(3),
        _ => None,
    }
}

fn viewer_accepts(context: &[u8], slot: u8, bytes: &[u8]) -> bool {
    let (Some(context), Some(runtime), Some(id)) = (
        ViewerContext::decode(context),
        RUNTIME.get(),
        stack_id(bytes),
    ) else {
        return false;
    };
    match slot {
        0..=7 => {
            runtime
                .tags
                .contains("item", "minecraft:villager_picks_up", &id)
                || runtime.stacks.is_some_and(|stacks| {
                    stacks.component(bytes, "minecraft:villager_food").is_some()
                })
                || context.farmer
                    && matches!(
                        id.as_str(),
                        "minecraft:wheat"
                            | "minecraft:wheat_seeds"
                            | "minecraft:beetroot_seeds"
                            | "minecraft:bone_meal"
                    )
        }
        8..=11 => native_armor_slot(bytes) == Some(usize::from(slot - 8)),
        _ => false,
    }
}

fn viewer_route(context: &[u8], bytes: &[u8]) -> u64 {
    let armor = native_armor_slot(bytes).map_or(0, |slot| 1 << (8 + slot));
    if viewer_accepts(context, 0, bytes) {
        armor | 0xff
    } else {
        armor
    }
}

fn same_viewer_stack(a: Option<&[u8]>, b: Option<&[u8]>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => same_item(a, b) && stack_count(a) == stack_count(b),
        _ => false,
    }
}

fn viewer_changed(mut event: ManagedChange<'_>) {
    let Some(context) = ViewerContext::decode(event.context) else {
        return;
    };
    let world = event.change.world;
    let Some((snapshot, mut machine)) = context.snapshot(world) else {
        return;
    };
    let Some(villager) = machine.villagers[0].as_deref() else {
        return;
    };
    let Some(current) = viewer_preview(villager) else {
        return;
    };
    let Some(before) = event.change.before_slots() else {
        return;
    };
    if before.len() != current.len()
        || !before
            .zip(&current)
            .all(|(a, b)| same_viewer_stack(a, b.as_deref()))
    {
        return;
    }
    let next: Vec<_> = event
        .change
        .slots()
        .map(|slot| slot.map(<[u8]>::to_vec))
        .collect();
    if next.len() != 18
        || next[12..].iter().any(Option::is_some)
        || event.change.overflow().len() != 0
    {
        return;
    }
    // The player mode is read at commit time, not captured when the menu opened.
    let creative = RUNTIME.get().is_some_and(|runtime| {
        runtime
            .entities
            .with_entity_uuid(world, event.change.player_uuid, |_, player| {
                runtime.mobs.and_then(|mobs| mobs.game_mode(player))
            })
            .flatten()
            == Some(1)
    });
    for index in 8..12 {
        if same_viewer_stack(current[index].as_deref(), next[index].as_deref()) {
            continue;
        }
        if !creative
            && current[index].as_deref().is_some_and(|stack| {
                RUNTIME
                    .get()
                    .and_then(|runtime| runtime.equipment.stack_prevents_armor_change(stack))
                    != Some(false)
            })
        {
            return;
        }
        if next[index].as_deref().is_some_and(|stack| {
            stack_count(stack) != Some(1) || native_armor_slot(stack) != Some(index - 8)
        }) {
            return;
        }
    }
    let Some(villager) = viewer_replace(villager, &next[..8]) else {
        return;
    };
    let Ok(armor) = <&[Option<Vec<u8>>; 4]>::try_from(&next[8..12]) else {
        return;
    };
    let Some(villager) = viewer_replace_armor(&villager, armor) else {
        return;
    };
    machine.villagers[0] = Some(villager);
    let Some(replacement) = machine.write(context.position) else {
        return;
    };
    let _ = event.commit_block_entity(context.position, &snapshot, &replacement);
}

const STATION_SLOTS: usize = 18;
const TRADE: u64 = 0;
const PREVIOUS_OFFER: u64 = 1;
const NEXT_OFFER: u64 = 2;
const STATION_CONTROLS: [Control; 3] = [
    Control {
        slot: 8,
        tag: PREVIOUS_OFFER,
    },
    Control {
        slot: 9,
        tag: TRADE,
    },
    Control {
        slot: 10,
        tag: NEXT_OFFER,
    },
];

fn station_position(bytes: &[u8]) -> Option<Pos> {
    let [x0, x1, x2, x3, y0, y1, y2, y3, z0, z1, z2, z3] = *bytes else {
        return None;
    };
    Some(Pos {
        x: i32::from_le_bytes([x0, x1, x2, x3]),
        y: i32::from_le_bytes([y0, y1, y2, y3]),
        z: i32::from_le_bytes([z0, z1, z2, z3]),
    })
}

fn station_context(pos: Pos) -> [u8; 12] {
    let mut bytes = [0; 12];
    for (part, value) in bytes
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip([pos.x, pos.y, pos.z])
    {
        part.copy_from_slice(&value.to_le_bytes());
    }
    bytes
}

fn station_snapshot(
    world: World<'_>,
    position: Pos,
    incarnation: u64,
) -> Option<(content::EntitySnapshot, Machine)> {
    let snapshot = world.entity_snapshot(position)?;
    let kind = from_state(snapshot.state)?;
    if snapshot.incarnation != incarnation || kind == Kind::InventoryViewer {
        return None;
    }
    let machine = Machine::read(kind, &snapshot.nbt)?;
    Some((snapshot, machine))
}

fn station_valid(event: Validity<'_>) -> bool {
    let Some(position) = station_position(event.context) else {
        return false;
    };
    let player = event.player.position();
    let distance = (player.x - f64::from(position.x) - 0.5).powi(2)
        + (player.y - f64::from(position.y) - 0.5).powi(2)
        + (player.z - f64::from(position.z) - 0.5).powi(2);
    distance <= 64.0 && station_snapshot(event.world, position, event.inventory / 4).is_some()
}

fn station_accepts(_: &[u8], slot: u8, stack: &[u8]) -> bool {
    // The commit validates against the live station kind as well as its exact slot images.
    slot < 4 && stack_count(stack).is_some_and(|count| count > 0)
}

fn station_route(context: &[u8], stack: &[u8]) -> u64 {
    if station_accepts(context, 0, stack) {
        0x0f
    } else {
        0
    }
}

fn station_input(kind: Kind, stack: &[u8]) -> bool {
    let Some(id) = stack_id(stack) else {
        return false;
    };
    match kind {
        Kind::Breeder => food_value(stack) > 0,
        Kind::Incubator => id == capsule::ITEM && capsule::decode_item(stack).is_ok(),
        Kind::Converter => {
            (id == capsule::ITEM && capsule::decode_item(stack).is_ok())
                || id == "minecraft:golden_apple"
                || is_weakness(stack)
        }
        Kind::Trader => id != capsule::ITEM && id != "minecraft:clock",
        _ => false,
    }
}

fn station_slots(machine: &Machine) -> Vec<Option<Vec<u8>>> {
    let mut stacks: Vec<_> = machine
        .input
        .iter()
        .chain(&machine.output)
        .cloned()
        .collect();
    if machine.kind == Kind::Trader {
        stacks.extend([
            station_button("minecraft:arrow", "Previous offer"),
            station_button("minecraft:emerald", "Trade selected offer"),
            station_button("minecraft:arrow", "Next offer"),
        ]);
    }
    stacks.resize(STATION_SLOTS, None);
    stacks
}

fn station_button(id: &str, label: &str) -> Option<Vec<u8>> {
    let item = Compound::from([
        ("id".to_owned(), Value::String(id.to_owned())),
        ("count".to_owned(), Value::Int(1)),
        (
            "components".to_owned(),
            Value::Compound(Compound::from([(
                "minecraft:custom_name".to_owned(),
                Value::String(label.to_owned()),
            )])),
        ),
    ]);
    fastnbt::to_bytes(&item).ok()
}

fn station_changed(mut event: ManagedChange<'_>) {
    let Some(position) = station_position(event.context) else {
        return;
    };
    let Some((snapshot, mut machine)) =
        station_snapshot(event.change.world, position, event.change.inventory / 4)
    else {
        return;
    };
    let Some(before) = event.change.before_slots() else {
        return;
    };
    let current = station_slots(&machine);
    let next: Vec<_> = event.change.slots().collect();
    if next.len() != STATION_SLOTS
        || before.len() != STATION_SLOTS
        || event.change.overflow().len() != 0
        || !before
            .zip(&current)
            .all(|(a, b)| same_viewer_stack(a, b.as_deref()))
        || !next[8..]
            .iter()
            .zip(&current[8..])
            .all(|(a, b)| same_viewer_stack(*a, b.as_deref()))
    {
        return;
    }
    for (index, replacement) in next[..4].iter().enumerate() {
        if !same_viewer_stack(*replacement, current[index].as_deref())
            && let Some(stack) = replacement
            && (!station_input(machine.kind, stack)
                || (stack_id(stack).as_deref() == Some(capsule::ITEM)
                    && (stack_count(stack) != Some(1)
                        || capsule::decode_item(stack)
                            .ok()
                            .and_then(|mob| capsule::validate_mob(&mob).ok())
                            .is_none_or(|uuid| machine.contains_villager_uuid(uuid)))))
        {
            return;
        }
    }
    machine.input = std::array::from_fn(|slot| next[slot].map(<[u8]>::to_vec));
    machine.output = std::array::from_fn(|slot| next[slot + 4].map(<[u8]>::to_vec));
    if let Some(replacement) = machine.write(position) {
        event.commit_block_entity(position, &snapshot, &replacement);
    }
}

fn station_access(kind: Kind) -> [Access; STATION_SLOTS] {
    let input = matches!(
        kind,
        Kind::Trader | Kind::Breeder | Kind::Incubator | Kind::Converter
    );
    std::array::from_fn(|slot| Access {
        take: (slot < 4 && input) || (4..8).contains(&slot),
        insert: slot < 4 && input,
    })
}

fn save_station_projection(
    world: World<'_>,
    position: Pos,
    snapshot: &content::EntitySnapshot,
    machine: &Machine,
    replacement: &[u8],
) -> bool {
    let (Some(runtime), Some(&kind), Some(inventory)) = (
        RUNTIME.get(),
        STATION_MENU.get(),
        snapshot.incarnation.checked_mul(4),
    ) else {
        return world.compare_entity(position, snapshot, replacement);
    };
    runtime.menus.mutate(
        world,
        kind,
        inventory,
        &station_access(machine.kind),
        &station_slots(machine),
        || world.compare_entity(position, snapshot, replacement),
    )
}

fn trader_status(machine: &Machine) -> String {
    let count = machine.offer_count();
    if count == 0 {
        "No available offers".to_owned()
    } else {
        format!("Offer {} of {count}", machine.selected % count + 1)
    }
}

fn station_trade(event: Action<'_>) {
    let (Some(runtime), Some(&menu_kind)) = (RUNTIME.get(), STATION_MENU.get()) else {
        return;
    };
    let Some((view, bytes)) = runtime
        .screens
        .context(&event.player, menu_kind, event.inventory)
    else {
        return;
    };
    let Some(position) = station_position(&bytes) else {
        return;
    };
    let Some((snapshot, mut machine)) =
        station_snapshot(event.world, position, event.inventory / 4)
    else {
        return;
    };
    let count = machine.offer_count();
    if machine.kind != Kind::Trader || count == 0 {
        return;
    }
    let _ = event.player.with_entity_context(|world, player| {
        let player_uuid = runtime.mobs.and_then(|mobs| mobs.uuid(player));
        let hero = runtime
            .effects
            .effect_instance(player, "minecraft:hero_of_the_village")
            .map(|effect| effect.amplifier);
        match event.tag {
            TRADE if machine.output.iter().all(Option::is_none) => {
                if machine
                    .trade_once(player_uuid, hero, world, position)
                    .is_err()
                {
                    if let Some(offer) = machine.villagers[0].as_deref().and_then(|villager| {
                        crate::trading::offer_feedback(
                            villager,
                            machine.selected,
                            true,
                            player_uuid,
                            hero,
                        )
                    }) {
                        runtime.screens.update(
                            &event.player,
                            view,
                            ScreenState {
                                text: &offer,
                                ..ScreenState::default()
                            },
                        );
                    }
                    return;
                }
            }
            TRADE => return,
            PREVIOUS_OFFER => machine.selected = (machine.selected % count + count - 1) % count,
            NEXT_OFFER => machine.selected = (machine.selected % count + 1) % count,
            _ => return,
        }
        if let Some(replacement) = machine.write(position)
            && save_station_projection(world, position, &snapshot, &machine, &replacement)
        {
            runtime.screens.update(
                &event.player,
                view,
                ScreenState {
                    text: &trader_status(&machine),
                    ..ScreenState::default()
                },
            );
        }
    });
}

fn open_station(
    player: &moddedmc_api::Player<'_>,
    world: World<'_>,
    position: Pos,
    incarnation: u64,
    machine: &Machine,
) -> bool {
    let (Some(runtime), Some(&menu_kind), Some(inventory)) = (
        RUNTIME.get(),
        STATION_MENU.get(),
        incarnation.checked_mul(4),
    ) else {
        return false;
    };
    if !runtime.screens.available(player) {
        return false;
    }
    let access = station_access(machine.kind);
    let input = access[0].insert;
    let trade = machine.kind == Kind::Trader;
    let title = match machine.kind {
        Kind::Trader => "Trader",
        Kind::Breeder => "Breeder",
        Kind::Incubator => "Incubator",
        Kind::Converter => "Converter",
        Kind::Farmer => "Farmer",
        Kind::IronFarm => "Iron Farm",
        Kind::InventoryViewer => return false,
    };
    if !runtime.menus.open(
        player,
        menu_kind,
        inventory,
        title,
        ManagedSlots {
            world,
            access: &access,
            controls: if trade { &STATION_CONTROLS } else { &[] },
            context: &station_context(position),
        },
        || Some(station_slots(machine)),
    ) {
        return false;
    }
    let slots: Vec<_> = (0..STATION_SLOTS)
        .filter_map(|index| {
            let (role, x, y) = match index {
                0..4 if input => (
                    Role::Input,
                    (if trade { 53 } else { 52 }) + index as u16 * 18,
                    if trade { 57 } else { 20 },
                ),
                4..8 => (
                    Role::Result,
                    (if trade { 53 } else { 52 }) + (index - 4) as u16 * 18,
                    if trade {
                        88
                    } else if input {
                        51
                    } else {
                        20
                    },
                ),
                8 if trade => (Role::Control, 8, 19),
                9 if trade => (Role::Control, 120, 22),
                10 if trade => (Role::Control, 152, 19),
                _ => return None,
            };
            Some(Slot {
                index: index as u8,
                role,
                x,
                y,
            })
        })
        .collect();
    let (height, inventory_y) = if trade {
        (202, 120)
    } else if input {
        (164, 82)
    } else {
        (133, 51)
    };
    let layout = Layout {
        width: 176,
        height,
        inventory: [8, inventory_y, inventory_y + 58],
        slots: &slots,
    };
    let resource = if trade {
        "easy_villagers:textures/gui/container/auto_trader.png"
    } else if input {
        "easy_villagers:textures/gui/container/input_output.png"
    } else {
        "easy_villagers:textures/gui/container/output.png"
    };
    let status = if trade {
        trader_status(machine)
    } else {
        String::new()
    };
    runtime.screens.show_textured(
        player,
        menu_kind,
        inventory,
        layout,
        ScreenState {
            text: &status,
            ..ScreenState::default()
        },
        Texture {
            resource,
            width: 256,
            height: 256,
            status_y: if trade { 43 } else { 17 },
            regions: &[TextureRegion {
                x: 0,
                y: 0,
                u: 0,
                v: 0,
                width: 176,
                height,
            }],
        },
    );
    true
}

fn scramble(mut value: u64) -> u64 {
    value ^= value >> 30;
    value = value.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value ^= value >> 27;
    value = value.wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^ (value >> 31)
}

pub(crate) fn random_seed(pos: Pos, salt: i64) -> u64 {
    scramble(
        (pos.x as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (pos.y as i64 as u64).rotate_left(21)
            ^ (pos.z as i64 as u64).rotate_left(37)
            ^ salt as u64,
    )
}

// The source emits five hearts uniformly within the block immediately above
// the breeder. A separate seed per particle and axis avoids identical offsets.
fn breeder_hearts(pos: Pos, now: i64) -> [[f64; 3]; 5] {
    let seed = random_seed(pos, now);
    std::array::from_fn(|particle| {
        let offset = |axis: usize| {
            let sample = scramble(seed.wrapping_add((particle * 3 + axis + 1) as u64));
            (sample >> 11) as f64 / ((1u64 << 53) as f64)
        };
        [
            f64::from(pos.x) + offset(0),
            f64::from(pos.y) + 1.0 + offset(1),
            f64::from(pos.z) + offset(2),
        ]
    })
}

fn villager_type(biome: &str) -> &'static str {
    if biome.contains("desert") || biome.contains("badlands") {
        "minecraft:desert"
    } else if biome.contains("jungle") {
        "minecraft:jungle"
    } else if biome.contains("savanna") {
        "minecraft:savanna"
    } else if biome.contains("snow") || biome.contains("frozen") || biome.contains("ice_spikes") {
        "minecraft:snow"
    } else if biome.contains("swamp") {
        "minecraft:swamp"
    } else if biome.contains("taiga") {
        "minecraft:taiga"
    } else {
        "minecraft:plains"
    }
}

fn newborn(parent: &[u8], pos: Pos, tick: i64, biome: Option<&str>) -> Option<Vec<u8>> {
    let fields: Compound = fastnbt::from_bytes(parent).ok()?;
    let original_variant = match fields.get("VillagerData") {
        Some(Value::Compound(data)) => match data.get("type") {
            Some(Value::String(value)) => value.clone(),
            _ => "minecraft:plains".into(),
        },
        _ => "minecraft:plains".into(),
    };
    let variant = biome.map_or(original_variant, |biome| villager_type(biome).to_string());
    fresh_villager(variant, capsule::BABY_AGE, random_seed(pos, tick))
}

pub(crate) fn fresh_villager(variant: String, age: i32, seed: u64) -> Option<Vec<u8>> {
    // Multiple breeders or dispensers can produce villagers in the same tick.
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let salt = seed ^ VILLAGER_COUNTER.fetch_add(1, Ordering::Relaxed);
    let first = scramble(nanos as u64 ^ salt);
    let second = scramble((nanos >> 64) as u64 ^ salt.rotate_left(29) ^ first);
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&first.to_be_bytes());
    bytes[8..].copy_from_slice(&second.to_be_bytes());
    bytes[6] = (bytes[6] & 0x0F) | 0x40;
    bytes[8] = (bytes[8] & 0x3F) | 0x80;
    let uuid: Vec<_> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(i32::from_be_bytes)
        .collect();
    let villager = Compound::from([
        ("id".into(), Value::String(capsule::VILLAGER.into())),
        ("UUID".into(), Value::IntArray(IntArray::new(uuid))),
        ("Age".into(), Value::Int(age)),
        (
            "VillagerData".into(),
            Value::Compound(Compound::from([
                ("type".into(), Value::String(variant)),
                ("profession".into(), Value::String("minecraft:none".into())),
                ("level".into(), Value::Int(1)),
            ])),
        ),
        ("Xp".into(), Value::Int(0)),
    ]);
    let saved = fastnbt::to_bytes(&villager).ok()?;
    capsule::validate_mob(&saved).ok()?;
    Some(saved)
}

#[derive(Clone)]
struct Machine {
    base: Compound,
    kind: Kind,
    villagers: [Option<Vec<u8>>; 2],
    input: Bank,
    output: Bank,
    workstation: Option<String>,
    seed: Option<String>,
    crop_age: i32,
    progress: i64,
    selected: usize,
    last_tick: i64,
    owner: Option<[u8; 16]>,
    viewer_generation: u64,
}

impl Machine {
    fn empty(kind: Kind) -> Self {
        Self {
            base: Compound::new(),
            kind,
            villagers: [None, None],
            input: [None, None, None, None],
            output: [None, None, None, None],
            workstation: None,
            seed: None,
            crop_age: 0,
            progress: 0,
            selected: 0,
            last_tick: 0,
            owner: None,
            viewer_generation: 0,
        }
    }

    fn read(kind: Kind, bytes: &[u8]) -> Option<Self> {
        if bytes.len() > MAX_STATE {
            return None;
        }
        let base: Compound = fastnbt::from_bytes(bytes).ok()?;
        let mut machine = Self::empty(kind);
        machine.base = base;
        let Some(saved) = machine.base.get(RECORD) else {
            return Some(machine);
        };
        let Value::Compound(fields) = saved else {
            return None;
        };
        if fields.get("Version") != Some(&Value::Int(1))
            || fields.get("Kind") != Some(&Value::String(kind.id().into()))
        {
            return None;
        }
        for (key, target) in [
            ("Villagers", &mut machine.villagers[..]),
            ("Input", &mut machine.input[..]),
            ("Output", &mut machine.output[..]),
        ] {
            let Some(Value::List(values)) = fields.get(key) else {
                return None;
            };
            if values.len() != target.len() {
                return None;
            }
            for (entry, value) in target.iter_mut().zip(values) {
                let bytes = unblob(value)?;
                *entry = (!bytes.is_empty()).then_some(bytes);
            }
        }
        let mut identities = HashSet::new();
        for stored in machine.villagers.iter().flatten() {
            if !identities.insert(capsule::validate_mob(stored).ok()?) {
                return None;
            }
        }
        for stored in machine.input.iter().chain(machine.output.iter()).flatten() {
            let (_, id, count) = stack_info(stored)?;
            if id == capsule::ITEM {
                if count != 1 {
                    return None;
                }
                let villager = capsule::decode_item(stored).ok()?;
                if !identities.insert(capsule::validate_mob(&villager).ok()?) {
                    return None;
                }
            }
        }
        machine.seed = match fields.get("Seed") {
            None => None,
            Some(Value::String(seed)) if !seed.is_empty() && seed.len() <= 256 => {
                Some(seed.clone())
            }
            _ => return None,
        };
        machine.crop_age = match fields.get("CropAge") {
            Some(Value::Int(age)) if *age >= 0 => *age,
            _ => return None,
        };
        machine.progress = match fields.get("Progress") {
            Some(Value::Long(value)) if *value >= 0 => *value,
            _ => return None,
        };
        machine.selected = match fields.get("Selected") {
            None => 0,
            Some(Value::Int(value)) if (0..=1024).contains(value) => *value as usize,
            _ => return None,
        };
        machine.last_tick = match fields.get("LastTick") {
            Some(Value::Long(value)) if *value >= 0 => *value,
            _ => return None,
        };
        machine.workstation = match fields.get("Workstation") {
            None => None,
            Some(Value::String(value)) => Some(value.clone()),
            _ => return None,
        };
        machine.owner = match fields.get("Owner") {
            None => None,
            Some(Value::ByteArray(bytes)) if bytes.len() == 16 => Some(
                bytes
                    .iter()
                    .map(|byte| *byte as u8)
                    .collect::<Vec<_>>()
                    .try_into()
                    .ok()?,
            ),
            _ => return None,
        };
        machine.viewer_generation = match fields.get("ViewerGeneration") {
            None => 0,
            Some(Value::Long(value)) => *value as u64,
            _ => return None,
        };
        Some(machine)
    }

    fn write(&self, pos: Pos) -> Option<Vec<u8>> {
        let mut base = self.base.clone();
        base.entry("id".into())
            .or_insert_with(|| Value::String(self.kind.id().into()));
        for (key, number) in [("x", pos.x), ("y", pos.y), ("z", pos.z)] {
            base.entry(key.into()).or_insert_with(|| Value::Int(number));
        }
        let mut record = Compound::from([
            ("Version".into(), Value::Int(1)),
            ("Kind".into(), Value::String(self.kind.id().into())),
            (
                "Villagers".into(),
                Value::List(
                    self.villagers
                        .iter()
                        .map(|slot| blob(slot.as_deref().unwrap_or_default()))
                        .collect(),
                ),
            ),
            (
                "Input".into(),
                Value::List(
                    self.input
                        .iter()
                        .map(|slot| blob(slot.as_deref().unwrap_or_default()))
                        .collect(),
                ),
            ),
            (
                "Output".into(),
                Value::List(
                    self.output
                        .iter()
                        .map(|slot| blob(slot.as_deref().unwrap_or_default()))
                        .collect(),
                ),
            ),
            ("CropAge".into(), Value::Int(self.crop_age)),
            ("Progress".into(), Value::Long(self.progress)),
            ("Selected".into(), Value::Int(self.selected as i32)),
            ("LastTick".into(), Value::Long(self.last_tick)),
        ]);
        if let Some(seed) = self.seed.as_deref() {
            record.insert("Seed".into(), Value::String(seed.into()));
        }
        if let Some(workstation) = self.workstation.as_deref() {
            record.insert("Workstation".into(), Value::String(workstation.into()));
        }
        if let Some(owner) = self.owner {
            record.insert("Owner".into(), blob(&owner));
        }
        if self.kind == Kind::InventoryViewer {
            record.insert(
                "ViewerGeneration".into(),
                Value::Long(self.viewer_generation as i64),
            );
        }
        base.insert(RECORD.into(), Value::Compound(record));
        let bytes = fastnbt::to_bytes(&base).ok()?;
        (bytes.len() <= MAX_STATE).then_some(bytes)
    }

    fn invalidate_viewer(&mut self) {
        if self.kind == Kind::InventoryViewer {
            self.viewer_generation = self.viewer_generation.wrapping_add(1);
        }
    }

    /// A villager UUID may exist in exactly one logical storage location in a
    /// station: a resident slot or one capsule in either item bank. This
    /// prevents two copies of one captured villager being queued for separate
    /// release from the same machine. Existing unrelated item stacks are
    /// ignored; malformed capsule stacks fail closed.
    fn contains_villager_uuid(&self, identity: [i32; 4]) -> bool {
        if self
            .villagers
            .iter()
            .flatten()
            .any(|villager| capsule::validate_mob(villager).ok() == Some(identity))
        {
            return true;
        }
        self.input
            .iter()
            .chain(&self.output)
            .flatten()
            .filter(|item| stack_id(item).as_deref() == Some(capsule::ITEM))
            .any(|item| {
                capsule::decode_item(item)
                    .ok()
                    .and_then(|villager| capsule::validate_mob(&villager).ok())
                    .is_none_or(|stored| stored == identity)
            })
    }

    fn drops(&self) -> Vec<Vec<u8>> {
        let mut drops: Vec<_> = self
            .input
            .iter()
            .chain(&self.output)
            .flatten()
            .cloned()
            .collect();
        for villager in self.villagers.iter().flatten() {
            if let Ok(item) = capsule::encode_item(villager) {
                drops.push(item);
            }
        }
        if let Some(seed) = self.seed.as_deref().and_then(|seed| make_stack(seed, 1)) {
            drops.push(seed);
        }
        if let Some(workstation) = self.workstation.as_deref().and_then(|id| make_stack(id, 1)) {
            drops.push(workstation);
        }
        drops
    }

    fn receive(&mut self, saved: &[u8], limit: u32) -> u32 {
        self.receive_at(saved, limit, None)
    }

    fn receive_at(&mut self, saved: &[u8], limit: u32, now: Option<i64>) -> u32 {
        self.receive_with_seed(saved, limit, seed_allowed, now)
    }

    fn receive_with_seed(
        &mut self,
        saved: &[u8],
        limit: u32,
        allowed_crop: impl Fn(&str) -> bool,
        now: Option<i64>,
    ) -> u32 {
        if limit == 0 {
            return 0;
        }
        let Some((_, id, count)) = stack_info(saved) else {
            return 0;
        };
        if count as u32 > limit {
            return 0;
        }
        if id == capsule::ITEM {
            let Ok(villager) = capsule::decode_item(saved) else {
                return 0;
            };
            let Ok(identity) = capsule::validate_mob(&villager) else {
                return 0;
            };
            if self.contains_villager_uuid(identity) {
                return 0;
            }
        }
        match self.kind {
            Kind::Breeder if id == capsule::ITEM => {
                if count != 1 || capsule::decode_item(saved).is_err() {
                    return 0;
                }
                let Some(index) = self.villagers.iter().position(Option::is_none) else {
                    return 0;
                };
                let Ok(villager) = capsule::decode_item(saved) else {
                    return 0;
                };
                if self.villagers.iter().flatten().any(|other| {
                    capsule::validate_mob(other).ok() == capsule::validate_mob(&villager).ok()
                }) {
                    return 0;
                }
                self.villagers[index] = Some(villager);
                1
            }
            Kind::Breeder if food_value(saved) > 0 => insert(&mut self.input, saved, limit),
            Kind::Incubator if id == capsule::ITEM && capsule::decode_item(saved).is_ok() => {
                insert(&mut self.input, saved, 1)
            }
            Kind::Converter if id == capsule::ITEM && capsule::decode_item(saved).is_ok() => {
                insert(&mut self.input, saved, 1)
            }
            Kind::Converter if id == "minecraft:golden_apple" || is_weakness(saved) => {
                insert(&mut self.input, saved, limit)
            }
            Kind::Farmer if id == capsule::ITEM => self.install_single(saved),
            Kind::Farmer if self.seed.is_none() && count >= 1 && allowed_crop(&id) => {
                self.seed = Some(id);
                self.crop_age = 0;
                1
            }
            Kind::IronFarm if id == capsule::ITEM => {
                let Some(now) = now.filter(|tick| *tick >= 0) else {
                    return 0;
                };
                let accepted = self.install_single(saved);
                if accepted == 1 {
                    // Empty farms do not tick. Resume the saved cycle from
                    // admission, without aging the resident during the vacancy.
                    self.last_tick = now;
                }
                accepted
            }
            Kind::Trader | Kind::InventoryViewer if id == capsule::ITEM => {
                self.install_single(saved)
            }
            Kind::InventoryViewer => self.villagers[0]
                .as_mut()
                .map_or(0, |villager| viewer_put(villager, saved, limit)),
            Kind::Trader if id == "minecraft:clock" => 0,
            Kind::Trader
                if crate::station::workstation_profession(&id).is_some()
                    && self.workstation.is_none() =>
            {
                if let Some(villager) = self.villagers[0].as_mut()
                    && assign_workstation(villager, &id)
                {
                    self.selected = 0;
                }
                self.workstation = Some(id);
                1
            }
            Kind::Trader => insert(&mut self.input, saved, limit),
            _ => 0,
        }
    }

    fn install_single(&mut self, item: &[u8]) -> u32 {
        if self.villagers[0].is_some() {
            return 0;
        }
        let Ok(mut villager) = capsule::decode_item(item) else {
            return 0;
        };
        let Ok(identity) = capsule::validate_mob(&villager) else {
            return 0;
        };
        if self.contains_villager_uuid(identity) {
            return 0;
        }
        if self.kind == Kind::Farmer {
            convert_farmer(&mut villager);
        } else if self.kind == Kind::Trader
            && let Some(workstation) = self.workstation.as_deref()
        {
            let _ = assign_workstation(&mut villager, workstation);
        }
        self.villagers[0] = Some(villager);
        // IronFarmTileentity keeps its timer when the resident changes.
        if self.kind != Kind::IronFarm {
            self.progress = 0;
        }
        self.selected = 0;
        1
    }

    /// The source exposes only its input resource handler, not the manual
    /// resident/workstation/seed controls. Viewer hoppers see eight inventory
    /// slots, never the four armor slots.
    fn receive_automation(&mut self, saved: &[u8], limit: u32) -> u32 {
        match self.kind {
            Kind::Breeder if stack_id(saved).as_deref() == Some(capsule::ITEM) => 0,
            Kind::Breeder | Kind::Incubator | Kind::Converter => self.receive(saved, limit),
            Kind::InventoryViewer if stack_id(saved).as_deref() != Some(capsule::ITEM) => self
                .villagers[0]
                .as_mut()
                .map_or(0, |villager| viewer_put_inventory(villager, saved, limit)),
            _ => 0,
        }
    }

    fn take_automation(&mut self, index: usize, expected: Option<&[u8]>) -> Option<Vec<u8>> {
        match self.kind {
            Kind::Trader => None,
            Kind::InventoryViewer => {
                let villager = self.villagers[0].as_mut()?;
                let mut slots = viewer_items(villager)?;
                let result = take_automation_slot(slots.get_mut(index)?, expected)?;
                if expected.is_some() {
                    *villager = viewer_replace(villager, &slots)?;
                }
                Some(result)
            }
            _ => take_automation_slot(self.output.get_mut(index)?, expected),
        }
    }

    fn iron_resident_requested(&self, sneaking: bool) -> bool {
        self.kind == Kind::IronFarm && sneaking && self.villagers[0].is_some()
    }

    fn extract(&mut self, sneaking: bool) -> Option<Vec<u8>> {
        if !sneaking {
            return self.output.iter_mut().find_map(Option::take);
        }
        // FarmerBlock.java:81-96 removes the crop before the resident.
        if let Some(seed) = self.seed.as_deref().and_then(|s| make_stack(s, 1)) {
            self.seed = None;
            self.crop_age = 0;
            return Some(seed);
        }
        // BreederBlock.java:80-103 removes the second parent first.
        let order = if self.kind == Kind::Breeder {
            [1, 0]
        } else {
            [0, 1]
        };
        for index in order {
            let villager = &mut self.villagers[index];
            if let Some(bytes) = villager.as_deref() {
                let item = capsule::encode_item(bytes).ok()?;
                *villager = None;
                if self.kind != Kind::IronFarm {
                    self.progress = 0;
                }
                return Some(item);
            }
        }
        // TraderBlockBase.java:68-93 removes the villager, then the jobsite,
        // independently of any remaining trade items.
        if let Some(workstation) = self.workstation.as_deref().and_then(|s| make_stack(s, 1)) {
            self.workstation = None;
            return Some(workstation);
        }
        if let Some(input) = self.input.iter_mut().find_map(Option::take) {
            return Some(input);
        }
        if let Some(output) = self.output.iter_mut().find_map(Option::take) {
            return Some(output);
        }
        None
    }

    /// Advance one loaded interval in a cloned state; output and consumed inputs
    /// commit in the same NBT replacement. An operation that cannot fit waits.
    fn tick(
        &mut self,
        pos: Pos,
        now: i64,
        biome: Option<&str>,
        harvest: &impl Harvest,
        owner_online: impl FnOnce([u8; 16]) -> bool,
    ) -> bool {
        if now < 0 || self.kind == Kind::InventoryViewer {
            return false;
        }
        // Inert placed stations have no world-time work and should never
        // rewrite their entire block-entity NBT every 20 ticks. A converter
        // and incubator also wake when input contains an unprocessed capsule;
        // crops grow even before a villager is installed.
        if self.villagers.iter().all(Option::is_none)
            && !(self.kind == Kind::Farmer && self.seed.is_some())
            && !(matches!(self.kind, Kind::Converter | Kind::Incubator)
                && self
                    .input
                    .iter()
                    .flatten()
                    .any(|item| stack_id(item).as_deref() == Some(capsule::ITEM)))
        {
            return false;
        }
        let elapsed = if self.kind.ticks_individually() {
            // Residents only accrue ticks they spend in the active station.
            i64::from(self.last_tick != now)
        } else if self.last_tick > 0 && self.last_tick <= now {
            (now - self.last_tick).clamp(0, INTERVAL as i64)
        } else {
            INTERVAL as i64
        };
        if elapsed == 0 {
            return false;
        }
        let mut changed = false;
        let prior_progress = self.progress;
        let prior_crop = self.crop_age;
        if !matches!(self.kind, Kind::Incubator | Kind::Converter) {
            for villager in self.villagers.iter_mut().flatten() {
                if matches!(self.kind, Kind::IronFarm | Kind::Farmer) {
                    // IronFarmTileentity.tick and FarmerTileentity.tickServer
                    // advance age on every occupied tick, including adulthood.
                    if let Some(previous) = age(villager) {
                        changed |= set_age(villager, previous.saturating_add(elapsed as i32));
                    }
                } else {
                    changed |= advance_age(villager, elapsed as i32);
                }
            }
        }
        match self.kind {
            Kind::Breeder => {
                if breeding_boundary(now, crate::config::get().breeding_time)
                    && self
                        .villagers
                        .iter()
                        .all(|v| v.as_deref().is_some_and(is_adult))
                    && self.input.iter().any(Option::is_some)
                {
                    // Save the sampled game tick even when the birth cannot
                    // fit. Replaying that tick after restart must not retry
                    // the attempt, and the food/output remain transactional.
                    let _ = self.breed(pos, now, biome);
                    changed = true;
                }
            }
            Kind::Incubator => changed |= self.incubate(elapsed as i32),
            Kind::Converter => changed |= self.convert(elapsed, owner_online),
            Kind::Farmer => changed |= self.farm(pos, now, harvest),
            Kind::IronFarm => self.iron(pos, now, elapsed, harvest),
            Kind::Trader => self.restock(now),
            Kind::InventoryViewer => {}
        }
        changed |= self.progress != prior_progress || self.crop_age != prior_crop;
        if changed {
            self.last_tick = now;
        }
        changed
    }

    fn breed(&mut self, pos: Pos, now: i64, biome: Option<&str>) -> bool {
        if !breeding_boundary(now, crate::config::get().breeding_time) {
            return false;
        }
        let (Some(parent), Some(second)) =
            (self.villagers[0].as_deref(), self.villagers[1].as_deref())
        else {
            return false;
        };
        if !is_adult(parent) || !is_adult(second) {
            return false;
        }
        let Some(baby_mob) = newborn(parent, pos, now, biome) else {
            return false;
        };
        let Ok(baby_uuid) = capsule::validate_mob(&baby_mob) else {
            return false;
        };
        if self.contains_villager_uuid(baby_uuid) {
            return false;
        }
        let Ok(baby) = capsule::encode_item(&baby_mob) else {
            return false;
        };
        let mut food = self.input.clone();
        let mut output = self.output.clone();
        if take_breeding_food(&mut food) && insert(&mut output, &baby, 1) == 1 {
            self.input = food;
            self.output = output;
            return true;
        }
        false
    }

    fn incubate(&mut self, elapsed: i32) -> bool {
        let mut changed = false;
        if self.villagers[0].is_none() {
            let Some((index, villager)) = self.input.iter().enumerate().find_map(|(i, item)| {
                item.as_deref()
                    .filter(|bytes| stack_id(bytes).as_deref() == Some(capsule::ITEM))
                    .and_then(|item| capsule::decode_item(item).ok().map(|data| (i, data)))
            }) else {
                return false;
            };
            self.villagers[0] = Some(villager);
            let _ = take_one(&mut self.input, index);
            changed = true;
        }
        let Some(villager) = self.villagers[0].as_mut() else {
            return changed;
        };
        let Some(previous) = age(villager) else {
            return changed;
        };
        let next = if previous < 0 {
            // Source incubator applies configured speed per baby tick, but the final baby
            // tick clamps to zero. Adult ticks then increment by one.
            let speed = crate::config::get().incubator_speed;
            let baby_ticks = (-i64::from(previous) + i64::from(speed) - 1) / i64::from(speed);
            let baby_ticks = baby_ticks.min(i64::from(elapsed)) as i32;
            let after_baby = previous
                .saturating_add(baby_ticks.saturating_mul(speed))
                .min(0);
            after_baby.saturating_add(elapsed - baby_ticks)
        } else {
            previous.saturating_add(elapsed)
        };
        if next != previous {
            changed |= set_age(villager, next);
        }
        if next <= 20 {
            return changed;
        }
        // The Java incubator tries to export every ready tick. If output is
        // available, use the age at the first opportunity in this interval.
        let ready_age = if previous > 20 {
            previous.saturating_add(1)
        } else {
            21
        };
        let mut ready = villager.clone();
        if !set_age(&mut ready, ready_age) {
            return changed;
        }
        let Ok(item) = capsule::encode_item(&ready) else {
            return changed;
        };
        if insert(&mut self.output, &item, 1) == 1 {
            self.villagers[0] = None;
            self.progress = 0;
            return true;
        }
        changed
    }

    fn convert(&mut self, elapsed: i64, owner_online: impl FnOnce([u8; 16]) -> bool) -> bool {
        let mut changed = false;
        if self.villagers[0].is_none() {
            let Some((index, villager)) =
                self.input.iter().enumerate().find_map(|(index, input)| {
                    input
                        .as_deref()
                        .filter(|item| stack_id(item).as_deref() == Some(capsule::ITEM))
                        .and_then(|item| capsule::decode_item(item).ok().map(|mob| (index, mob)))
                })
            else {
                return false;
            };
            let mut input = self.input.clone();
            if !take_one(&mut input, index) || !take_conversion_items(&mut input) {
                return false;
            }
            self.input = input;
            self.villagers[0] = Some(villager);
            self.progress = 0;
            changed = true;
        }
        // ConverterTileentity.tickServer ages the resident after loading it
        // from input, including the first conversion tick and finalization.
        let Some(villager) = self.villagers[0].as_mut() else {
            return changed;
        };
        changed |= advance_age(villager, elapsed as i32);
        let duration = crate::config::get().converting_time + 180;
        let ready = self.progress >= duration;
        self.progress = self.progress.saturating_add(elapsed).min(duration);
        if !ready {
            return changed;
        }
        // The original converter finalizes only while the recorded owner is
        // online (in any dimension). Keep the resident and finished timer
        // intact while waiting; the ingredients were already consumed.
        let Some(owner) = self.owner.filter(|owner| owner_online(*owner)) else {
            return changed;
        };
        let Some(updated) = add_cure_reputation(villager, owner) else {
            return changed;
        };
        let Ok(item) = capsule::encode_item(&updated) else {
            return changed;
        };
        if insert(&mut self.output, &item, 1) == 1 {
            self.villagers[0] = None;
            self.progress = 0;
            changed = true;
        }
        changed
    }

    fn iron(&mut self, pos: Pos, now: i64, elapsed: i64, harvest: &impl Harvest) {
        if self.villagers[0].is_none() {
            return;
        }
        let duration = crate::config::get().iron_farm_spawn_time;
        // Java resets the timer on the completion tick, then counts the
        // following ticks toward the next cycle. Do not lose the tail of a
        // sampled interval when a saved timer or custom duration is unaligned.
        let until_completion = (duration - self.progress).max(1);
        if elapsed < until_completion {
            self.progress += elapsed;
            return;
        }
        let remaining = elapsed - until_completion;
        self.progress = duration;
        let completion_tick = now - remaining;
        let Some(drops) = harvest.golem_drops(pos, random_seed(pos, completion_tick) as i64) else {
            return;
        };
        let mut output = self.output.clone();
        // The source commits whatever fits and discards the overflow, then
        // starts the next golem cycle even when every slot is full.
        for (stack, max) in drops {
            insert(&mut output, &stack, max);
        }
        self.output = output;
        self.progress = remaining;
    }

    fn farm(&mut self, pos: Pos, now: i64, harvest: &impl Harvest) -> bool {
        let Some(seed) = self.seed.as_deref() else {
            return false;
        };
        // One growth opportunity every 20 ticks, success rate 1 in 10.
        if !random_seed(pos, now).is_multiple_of(crate::config::get().farm_speed) {
            return false;
        }
        let Some(max_age) = harvest.crop_max_age(seed) else {
            return false;
        };
        if self.crop_age < max_age {
            self.crop_age += 1;
            return true;
        }
        if !self.villagers[0]
            .as_deref()
            .is_some_and(|v| is_adult(v) && farmer_profession(v))
        {
            return false;
        }
        let Some(drops) = harvest.crop_drops(seed, max_age, pos, random_seed(pos, now + 1) as i64)
        else {
            return false;
        };
        let mut output = self.output.clone();
        // A harvested crop resets even if some or all of its loot cannot fit.
        for (stack, max) in drops {
            insert(&mut output, &stack, max);
        }
        self.output = output;
        self.crop_age = 0;
        true
    }

    fn restock(&mut self, now: i64) {
        let Some(villager) = self.villagers[0].as_ref() else {
            return;
        };
        let Some(workstation) = self.workstation.as_deref() else {
            return;
        };
        let Ok(nbt) = fastnbt::from_bytes::<Compound>(villager.as_slice()) else {
            return;
        };
        let Some(Value::Compound(data)) = nbt.get("VillagerData") else {
            return;
        };
        let Some(Value::String(profession)) = data.get("profession") else {
            return;
        };
        if crate::station::workstation_profession(workstation).as_deref()
            != Some(profession.as_str())
            || now <= self.progress
        {
            return;
        }
        let mut trade = crate::trading::Machine {
            villager: villager.clone(),
            ..Default::default()
        };
        if trade.restock() {
            self.villagers[0] = Some(trade.villager);
        }
        // TraderTileentityBase.java:152 uses a strict elapsed-time comparison.
        // Persist the deadline so reloading cannot force early restocks.
        let settings = crate::config::get();
        let cooldown = crate::config::restock_delay(
            scramble(now as u64 ^ 0xEBAB_A2D5),
            settings.trader_restock_min_time,
            settings.trader_restock_max_time,
        );
        self.progress = now.saturating_add(cooldown);
    }

    fn offer_count(&self) -> usize {
        let Some(villager) = self.villagers[0].as_deref() else {
            return 0;
        };
        let Ok(nbt) = fastnbt::from_bytes::<Compound>(villager) else {
            return 0;
        };
        let Some(Value::Compound(offers)) = nbt.get("Offers") else {
            return 0;
        };
        let Some(Value::List(recipes)) = offers.get("Recipes") else {
            return 0;
        };
        recipes.len()
    }

    fn trade_once(
        &mut self,
        player: Option<[u8; 16]>,
        hero_amplifier: Option<u8>,
        world: World<'_>,
        pos: Pos,
    ) -> Result<crate::trading::TradeResult, crate::trading::TradeError> {
        self.trade_once_with_limits(
            |saved| {
                RUNTIME
                    .get()
                    .and_then(|runtime| runtime.stacks)
                    .and_then(|stacks| stacks.info(saved))
                    .map(|info| info.max_count)
            },
            player,
            hero_amplifier,
            Some((world, pos)),
        )
    }

    fn trade_once_with_limits(
        &mut self,
        max_count: impl Fn(&[u8]) -> Option<u32>,
        player: Option<[u8; 16]>,
        hero_amplifier: Option<u8>,
        native: Option<(World<'_>, Pos)>,
    ) -> Result<crate::trading::TradeResult, crate::trading::TradeError> {
        let Some(villager) = self.villagers[0].as_ref() else {
            return Err(crate::trading::TradeError::InvalidVillager);
        };
        if !is_adult(villager) {
            return Err(crate::trading::TradeError::InvalidVillager);
        }
        let nbt: Compound = fastnbt::from_bytes(villager)
            .map_err(|_| crate::trading::TradeError::InvalidVillager)?;
        let Some(Value::Compound(data)) = nbt.get("VillagerData") else {
            return Err(crate::trading::TradeError::InvalidVillager);
        };
        if !matches!(data.get("profession"), Some(Value::String(profession))
            if profession != "minecraft:none" && profession != "minecraft:nitwit")
        {
            return Err(crate::trading::TradeError::InvalidVillager);
        }
        let mut machine = crate::trading::Machine {
            villager: villager.clone(),
            input: self.input.clone(),
            output: self.output.clone(),
            selected: self.selected,
        };
        let result = machine.trade_with_limits(max_count, true, player, hero_amplifier, native)?;
        self.villagers[0] = Some(machine.villager);
        self.input = machine.input;
        self.output = machine.output;
        Ok(result)
    }
}

/// Vanilla's cure reputation event adds major-positive (20) and
/// minor-positive (25) gossip for the player whose UUID is recorded as owner.
/// Both must commit with the converted villager's preserved NBT.
fn add_cure_reputation(villager: &[u8], owner: [u8; 16]) -> Option<Vec<u8>> {
    let mut fields: Compound = fastnbt::from_bytes(villager).ok()?;
    let uuid: Vec<_> = owner
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(i32::from_be_bytes)
        .collect();
    let mut gossips = match fields.remove("Gossips") {
        None => Vec::new(),
        Some(Value::List(gossips)) => gossips,
        _ => return None,
    };
    for (kind, amount, maximum) in [("major_positive", 20, 100), ("minor_positive", 25, 200)] {
        let mut found = false;
        for gossip in &mut gossips {
            let Value::Compound(data) = gossip else {
                return None;
            };
            if data.get("Type") == Some(&Value::String(kind.into()))
                && data.get("Target") == Some(&Value::IntArray(IntArray::new(uuid.clone())))
            {
                let current = match data.get("Value") {
                    Some(Value::Int(v)) => *v,
                    _ => return None,
                };
                data.insert(
                    "Value".into(),
                    Value::Int(current.saturating_add(amount).clamp(0, maximum)),
                );
                found = true;
            }
        }
        if !found {
            gossips.push(Value::Compound(Compound::from([
                ("Type".into(), Value::String(kind.into())),
                (
                    "Target".into(),
                    Value::IntArray(IntArray::new(uuid.clone())),
                ),
                ("Value".into(), Value::Int(amount)),
            ])));
        }
    }
    fields.insert("Gossips".into(), Value::List(gossips));
    let updated = fastnbt::to_bytes(&fields).ok()?;
    capsule::validate_mob(&updated).ok()?;
    Some(updated)
}

fn breeding_boundary(now: i64, period: i64) -> bool {
    now >= 0 && now.rem_euclid(period) == 0
}

// The host owns the active block entities across unloads, moves and reloads.
// Reject idle ticks before asking for a copy of the station's inventory.
pub fn tick_due(id: &str, now: i64) -> bool {
    !matches!(id, TRADER | FARMER | IRON_FARM) || breeding_boundary(now, INTERVAL as i64)
}

const MACHINE_WAKE_CACHE_CAP: usize = 4096;

struct CachedMachineWake {
    incarnation: u64,
    nbt: Vec<u8>,
    inert: bool,
    occupied: bool,
    has_baby: bool,
    all_adults: bool,
    has_input: bool,
}

static MACHINE_WAKE_CACHE: std::sync::LazyLock<
    std::sync::Mutex<HashMap<(usize, Pos), CachedMachineWake>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));

impl Machine {
    fn wake_summary(&self, incarnation: u64, nbt: Vec<u8>) -> CachedMachineWake {
        let occupied = self.villagers.iter().any(Option::is_some);
        let inert = !occupied
            && !(self.kind == Kind::Farmer && self.seed.is_some())
            && !(matches!(self.kind, Kind::Converter | Kind::Incubator)
                && self
                    .input
                    .iter()
                    .flatten()
                    .any(|item| stack_id(item).as_deref() == Some(capsule::ITEM)));
        let has_baby = self.villagers.iter().flatten().any(|v| is_baby(v));
        let all_adults = self
            .villagers
            .iter()
            .all(|v| v.as_deref().is_some_and(is_adult));
        let has_input = self.input.iter().any(Option::is_some);
        CachedMachineWake {
            incarnation,
            nbt,
            inert,
            occupied,
            has_baby,
            all_adults,
            has_input,
        }
    }
}

fn cache_machine_wake(world_id: usize, pos: Pos, summary: CachedMachineWake) {
    if let Ok(mut cache) = MACHINE_WAKE_CACHE.lock() {
        if cache.len() >= MACHINE_WAKE_CACHE_CAP && !cache.contains_key(&(world_id, pos)) {
            cache.clear();
        }
        cache.insert((world_id, pos), summary);
    }
}

fn tick_interval(world: World<'_>, now: i64, pos: Pos, snapshot: &EntitySnapshot, kind: Kind) {
    let world_id = world.id();
    if let Ok(cache) = MACHINE_WAKE_CACHE.lock()
        && let Some(entry) = cache.get(&(world_id, pos))
        && entry.incarnation == snapshot.incarnation
        && entry.nbt == snapshot.nbt
    {
        if kind == Kind::InventoryViewer {
            let occupied = entry.occupied;
            drop(cache);
            if occupied {
                crate::sound::ambient(world, pos, now, INTERVAL, crate::sound::AMBIENT);
            }
            return;
        }
        if entry.inert && !entry.occupied {
            return;
        }
    }
    let Some(mut machine) = Machine::read(kind, &snapshot.nbt) else {
        return;
    };
    let previous_progress = machine.progress;
    let previous_crop = machine.crop_age;
    let previous_slots = (machine.input.clone(), machine.output.clone());
    let occupied = machine.villagers.iter().any(Option::is_some);
    if occupied {
        crate::sound::ambient(world, pos, now, INTERVAL, crate::sound::AMBIENT);
        if kind == Kind::IronFarm {
            crate::sound::ambient(world, pos, now, INTERVAL, crate::sound::ZOMBIE);
        }
    }
    let Some(runtime) = RUNTIME.get() else {
        return;
    };
    let harvest = WorldHarvest { world, runtime };
    let initialized = kind == Kind::Trader
        && machine.villagers[0]
            .as_mut()
            .is_some_and(|villager| crate::trading::ensure_native_offers(world, pos, villager));
    let changed = machine.tick(pos, now, None, &harvest, |_| false) || initialized;
    if !changed {
        cache_machine_wake(
            world_id,
            pos,
            machine.wake_summary(snapshot.incarnation, snapshot.nbt.clone()),
        );
        return;
    }
    if let Some(saved) = machine.write(pos)
        && if machine.input != previous_slots.0 || machine.output != previous_slots.1 {
            save_station_projection(world, pos, snapshot, &machine, &saved)
        } else {
            world.compare_entity(pos, snapshot, &saved)
        }
    {
        cache_machine_wake(
            world_id,
            pos,
            machine.wake_summary(snapshot.incarnation, saved),
        );
        if occupied || previous_crop != machine.crop_age {
            crate::publish_station(world, pos, snapshot.state);
        } else {
            banks::refresh(world, pos, snapshot.state, snapshot.incarnation);
        }
        match kind {
            Kind::Farmer if previous_crop > machine.crop_age => {
                crate::sound::play(world, pos, crate::sound::FARMER);
            }
            Kind::Trader if machine.progress != previous_progress => {
                if let Some(workstation) = machine.workstation.as_deref() {
                    crate::sound::work(world, pos, workstation);
                }
            }
            Kind::IronFarm if occupied => {
                let duration = crate::config::get().iron_farm_spawn_time;
                let after = if machine.progress < previous_progress {
                    duration
                } else {
                    machine.progress
                };
                for cue in crate::sound::iron_cues(previous_progress, after, duration) {
                    crate::sound::play(world, pos, cue);
                }
            }
            _ => {}
        }
    }
}

pub fn tick_active(world: World<'_>, now: i64, pos: Pos, snapshot: &EntitySnapshot) {
    let Some(kind) = from_state(snapshot.state) else {
        return;
    };
    if !kind.ticks_individually() {
        return tick_interval(world, now, pos, snapshot, kind);
    }
    let Some(runtime) = RUNTIME.get() else {
        return;
    };
    let settings = crate::config::get();
    let world_id = world.id();
    if let Ok(cache) = MACHINE_WAKE_CACHE.lock()
        && let Some(entry) = cache.get(&(world_id, pos))
        && entry.incarnation == snapshot.incarnation
        && entry.nbt == snapshot.nbt
    {
        if entry.inert && !entry.occupied {
            return;
        }
        if kind == Kind::Breeder && !entry.has_baby {
            let ambient_due = entry.occupied && breeding_boundary(now, INTERVAL as i64);
            let breed_due = entry.all_adults
                && entry.has_input
                && breeding_boundary(now, settings.breeding_time);
            if !ambient_due && !breed_due {
                return;
            }
        }
    }
    let Some(mut machine) = Machine::read(kind, &snapshot.nbt) else {
        return;
    };
    let previous_progress = machine.progress;
    let occupied = machine.villagers.iter().any(Option::is_some);
    if occupied && breeding_boundary(now, INTERVAL as i64) {
        let ambient = if kind == Kind::Converter {
            crate::sound::ambient(world, pos, now, INTERVAL, crate::sound::ZOMBIE);
            crate::sound::converter_phase(previous_progress, settings.converting_time)
        } else {
            crate::sound::AMBIENT
        };
        crate::sound::ambient(world, pos, now, INTERVAL, ambient);
    }
    let biome = if kind == Kind::Breeder && breeding_boundary(now, settings.breeding_time) {
        let quart = Pos {
            x: pos.x.div_euclid(4),
            y: pos.y.div_euclid(4),
            z: pos.z.div_euclid(4),
        };
        runtime
            .worldgen
            .and_then(|lookup| lookup.noise_biomes(world, &[quart]))
            .and_then(|biomes| biomes.into_iter().next())
    } else {
        None
    };
    let previous_output = machine.output.iter().flatten().count();
    let harvest = WorldHarvest { world, runtime };
    let changed = machine.tick(pos, now, biome.as_deref(), &harvest, |owner| {
        runtime
            .entities
            .with_entity_uuid(world, owner, |_, entity| entity.as_player().is_some())
            == Some(true)
    });
    if !changed {
        cache_machine_wake(
            world_id,
            pos,
            machine.wake_summary(snapshot.incarnation, snapshot.nbt.clone()),
        );
        return;
    }
    if let Some(saved) = machine.write(pos)
        && world.compare_entity(pos, snapshot, &saved)
    {
        cache_machine_wake(
            world_id,
            pos,
            machine.wake_summary(snapshot.incarnation, saved),
        );
        if occupied != machine.villagers.iter().any(Option::is_some)
            || breeding_boundary(now, INTERVAL as i64)
            || (kind == Kind::Converter
                && ((previous_progress < 120 && machine.progress >= 120)
                    || crate::sound::converter_phase(previous_progress, settings.converting_time)
                        != crate::sound::converter_phase(
                            machine.progress,
                            settings.converting_time,
                        )))
        {
            crate::publish_station(world, pos, snapshot.state);
        } else {
            banks::refresh(world, pos, snapshot.state, snapshot.incarnation);
        }
        if kind == Kind::Converter {
            for cue in crate::sound::converter_cues(
                previous_progress,
                machine.progress,
                settings.converting_time,
            ) {
                crate::sound::play(world, pos, cue);
            }
        }
        if kind == Kind::Breeder && machine.output.iter().flatten().count() > previous_output {
            crate::sound::play(world, pos, crate::sound::CELEBRATE);
            for at in breeder_hearts(pos, now) {
                runtime
                    .effects
                    .particles(world, "minecraft:heart", at, [0.0; 3], 0.0, 1);
            }
        }
    }
}

pub fn placed(world: World<'_>, player: moddedmc_api::entities::Entity<'_>, pos: Pos, state: u32) {
    if from_state(state) != Some(Kind::Converter) {
        return;
    }
    let Some(runtime) = RUNTIME.get() else {
        return;
    };
    let Some(owner) = runtime.mobs.and_then(|mobs| mobs.uuid(player)) else {
        return;
    };
    let current = crate::loaded_station_state(world, pos);
    let read_snapshot = || world.entity_snapshot(pos);
    let planned = converter_placement_data(pos, state, owner, current, read_snapshot);
    if let Some((snapshot, saved)) = planned {
        let _ = world.compare_entity(pos, &snapshot, &saved);
    }
}

fn converter_placement_data(
    pos: Pos,
    state: u32,
    owner: [u8; 16],
    current: Option<u32>,
    read_snapshot: impl FnOnce() -> Option<EntitySnapshot>,
) -> Option<(EntitySnapshot, Vec<u8>)> {
    let snapshot = crate::matching_station_snapshot(state, current, read_snapshot)?;
    let mut machine = Machine::read(Kind::Converter, &snapshot.nbt)?;
    if machine.owner.is_some() {
        return None;
    }
    machine.owner = Some(owner);
    let saved = machine.write(pos)?;
    Some((snapshot, saved))
}

pub fn used(ctx: &mut UseBlock<'_>) -> BlockUseResult {
    let Some(kind) = from_state(ctx.state) else {
        return BlockUseResult::Pass;
    };
    if !ctx.main_hand {
        return BlockUseResult::Pass;
    }
    let Some(runtime) = RUNTIME.get() else {
        return BlockUseResult::Fail;
    };
    let Some(snapshot) = ctx.world.entity_snapshot(ctx.position) else {
        return BlockUseResult::Fail;
    };
    if snapshot.state != ctx.state {
        return BlockUseResult::Fail;
    }
    let Some(mut machine) = Machine::read(kind, &snapshot.nbt) else {
        return BlockUseResult::Fail;
    };
    if kind == Kind::InventoryViewer {
        if machine.villagers[0].is_some() {
            if ctx.sneaking {
                let Some(item) = machine.extract(true) else {
                    return BlockUseResult::Fail;
                };
                machine.invalidate_viewer();
                return give_extracted(
                    ctx,
                    &snapshot,
                    &machine,
                    &item,
                    Some(crate::sound::CELEBRATE),
                );
            }
            return open_viewer(ctx, &snapshot, &machine);
        }
        // An empty viewer accepts only a villager capsule. With a resident,
        // every held item opens the same editable menu, as in the release.
        let Some(saved) = ctx.stack.read() else {
            return BlockUseResult::Success;
        };
        if stack_id(&saved).as_deref() != Some(capsule::ITEM) {
            return BlockUseResult::Success;
        }
        if machine.install_single(&saved) != 1 {
            return BlockUseResult::Fail;
        }
        machine.invalidate_viewer();
        let Some(next) = machine.write(ctx.position) else {
            return BlockUseResult::Fail;
        };
        if !deposit_held(ctx, &snapshot, &saved, 1, &next) {
            return BlockUseResult::Fail;
        }
        crate::sound::play(ctx.world, ctx.position, crate::sound::CELEBRATE);
        return BlockUseResult::Success;
    }
    if kind == Kind::Trader
        && !ctx.sneaking
        && ctx.with_item
        && ctx.stack.read().as_deref().and_then(stack_id).as_deref() == Some("minecraft:book")
        && merchant::open(ctx, &snapshot, &machine)
    {
        return BlockUseResult::Success;
    }
    if let Some(result) = open_station_inventory(ctx, &snapshot) {
        return result;
    }
    // IronFarmBlock.java:65-81 removes an installed resident on sneak-use,
    // including when the player is holding another item.
    if machine.iron_resident_requested(ctx.sneaking) {
        let Some(item) = machine.extract(true) else {
            return BlockUseResult::Fail;
        };
        return give_extracted(
            ctx,
            &snapshot,
            &machine,
            &item,
            Some(crate::sound::CELEBRATE),
        );
    }
    // Placements via structures or early player callbacks can encounter a
    // block entity before its owner field exists. The first actual player
    // interaction supplies a durable owner UUID for cure reputation.
    let needs_owner = kind == Kind::Converter && machine.owner.is_none();
    if needs_owner {
        machine.owner = ctx
            .player
            .and_then(|player| runtime.mobs.and_then(|mobs| mobs.uuid(player)));
    }
    if ctx.with_item && ctx.stack.count() > 0 {
        let Some(saved) = ctx.stack.read() else {
            return BlockUseResult::Fail;
        };
        // Recovery compass stands in for the Java merchant screen's reroll
        // button; a normal clock still selects an existing offer.
        if kind == Kind::Trader && stack_id(&saved).as_deref() == Some("minecraft:recovery_compass")
        {
            if !crate::config::get().trade_cycling
                || machine.input.iter().any(Option::is_some)
                || machine.output.iter().any(Option::is_some)
            {
                ctx.action_bar("Trader: trade cycling disabled or inventory not empty");
                return BlockUseResult::Success;
            }
            let Some(updated) = machine.villagers[0].as_deref().and_then(|villager| {
                crate::trading::reroll_native_offers(ctx.world, ctx.position, villager)
            }) else {
                ctx.action_bar("Trader: only untraded adult merchants can reroll");
                return BlockUseResult::Success;
            };
            machine.villagers[0] = Some(updated);
            machine.selected = 0;
            let Some(next) = machine.write(ctx.position) else {
                return BlockUseResult::Fail;
            };
            if !ctx.world.compare_entity(ctx.position, &snapshot, &next) {
                return BlockUseResult::Fail;
            }
            ctx.action_bar("Trader: rerolled offers");
            return BlockUseResult::Success;
        }
        if kind == Kind::Trader && stack_id(&saved).as_deref() == Some("minecraft:clock") {
            let count = machine.offer_count();
            if count == 0 {
                ctx.action_bar("Trader has no available offers");
                return BlockUseResult::Success;
            }
            machine.selected = (machine.selected + 1) % count;
            let Some(next) = machine.write(ctx.position) else {
                return BlockUseResult::Fail;
            };
            if !ctx.world.compare_entity(ctx.position, &snapshot, &next) {
                return BlockUseResult::Fail;
            }
            let player = ctx
                .player
                .and_then(|player| runtime.mobs.and_then(|mobs| mobs.uuid(player)));
            let hero = ctx.player.and_then(|player| {
                runtime
                    .effects
                    .effect_instance(player, "minecraft:hero_of_the_village")
                    .map(|effect| effect.amplifier)
            });
            let feedback = machine.villagers[0].as_deref().and_then(|villager| {
                crate::trading::offer_feedback(villager, machine.selected, true, player, hero)
            });
            ctx.action_bar(
                feedback
                    .as_deref()
                    .unwrap_or("Trader has no available offer"),
            );
            return BlockUseResult::Success;
        }
        let maximum = runtime
            .stacks
            .and_then(|stacks| stacks.info(&saved))
            .map_or(0, |info| info.max_count);
        let residents = machine.villagers.iter().flatten().count();
        let had_seed = machine.seed.is_some();
        let had_workstation = machine.workstation.is_some();
        let now = if kind == Kind::IronFarm {
            ctx.world.game_time()
        } else {
            None
        };
        let accepted = machine.receive_at(&saved, maximum, now);
        if accepted == 0 {
            ctx.action_bar("This station cannot accept that item");
            return BlockUseResult::Success;
        }
        if kind == Kind::Trader
            && let Some(villager) = machine.villagers[0].as_mut()
        {
            crate::trading::ensure_native_offers(ctx.world, ctx.position, villager);
        }
        let Some(next) = machine.write(ctx.position) else {
            return BlockUseResult::Fail;
        };
        if !deposit_held(ctx, &snapshot, &saved, accepted, &next) {
            return BlockUseResult::Fail;
        }
        if machine.villagers.iter().flatten().count() > residents {
            match kind {
                Kind::Breeder | Kind::Farmer => {
                    crate::sound::play(ctx.world, ctx.position, crate::sound::YES)
                }
                Kind::IronFarm => crate::sound::play(ctx.world, ctx.position, crate::sound::NO),
                Kind::Trader => {
                    let profession = machine.villagers[0]
                        .as_deref()
                        .and_then(villager_profession);
                    crate::sound::trader_install(
                        ctx.world,
                        ctx.position,
                        machine.workstation.as_deref(),
                        profession.as_deref(),
                    );
                }
                _ => {}
            }
        } else if kind == Kind::Farmer && !had_seed && machine.seed.is_some() {
            if residents > 0 {
                crate::sound::play(ctx.world, ctx.position, crate::sound::FARMER);
            }
            crate::sound::play(ctx.world, ctx.position, "minecraft:item.crop.plant");
        } else if kind == Kind::Trader
            && !had_workstation
            && machine.workstation.is_some()
            && residents > 0
        {
            let profession = machine.villagers[0]
                .as_deref()
                .and_then(villager_profession);
            crate::sound::trader_install(
                ctx.world,
                ctx.position,
                machine.workstation.as_deref(),
                profession.as_deref(),
            );
        }
        return BlockUseResult::Success;
    }
    if !ctx.sneaking
        && !needs_owner
        && let Some(player) = ctx.player.and_then(|entity| entity.as_player())
        && open_station(
            &player,
            ctx.world,
            ctx.position,
            snapshot.incarnation,
            &machine,
        )
    {
        return BlockUseResult::Success;
    }
    // Stock Java clients have no Easy Villagers GUI. An empty-hand click
    // performs one selected manual trade if all four output slots are empty;
    // the next empty-hand click collects its result. The full merchant price
    // applies, unlike the Auto Trader's demand cap.
    if kind == Kind::Trader && !ctx.sneaking && machine.output.iter().all(Option::is_none) {
        let player_uuid = ctx
            .player
            .and_then(|player| runtime.mobs.and_then(|mobs| mobs.uuid(player)));
        let hero_amplifier = ctx.player.and_then(|player| {
            runtime
                .effects
                .effect_instance(player, "minecraft:hero_of_the_village")
                .map(|effect| effect.amplifier)
        });
        let trade = machine.trade_once(player_uuid, hero_amplifier, ctx.world, ctx.position);
        if let Ok(result) = trade {
            let Some(next) = machine.write(ctx.position) else {
                return BlockUseResult::Fail;
            };
            if !ctx.world.compare_entity(ctx.position, &snapshot, &next) {
                return BlockUseResult::Fail;
            }
            ctx.action_bar(&format!(
                "Trader: completed offer {} (use {})",
                result.index + 1,
                result.uses
            ));
            return BlockUseResult::Success;
        }
        if let Some(feedback) = machine.villagers[0].as_deref().and_then(|villager| {
            crate::trading::offer_feedback(
                villager,
                machine.selected,
                true,
                player_uuid,
                hero_amplifier,
            )
        }) {
            let reason = match trade {
                Err(crate::trading::TradeError::MissingInputs) => "Missing inputs",
                Err(crate::trading::TradeError::OutOfStock) => "Out of stock",
                Err(crate::trading::TradeError::FullOutputs) => "Output full",
                _ => "Trade unavailable",
            };
            ctx.action_bar(&format!("{reason}: {feedback}"));
            return BlockUseResult::Success;
        }
    }
    let residents = machine.villagers.iter().flatten().count();
    let had_seed = machine.seed.is_some();
    let Some(item) = machine.extract(ctx.sneaking) else {
        // A command-placed converter can be supplied entirely by hoppers.
        // Persist its first player's ownership even if this click has no item
        // to withdraw (including a finished cure awaiting an owner).
        if needs_owner && machine.owner.is_some() {
            let Some(next) = machine.write(ctx.position) else {
                return BlockUseResult::Fail;
            };
            if !ctx.world.compare_entity(ctx.position, &snapshot, &next) {
                return BlockUseResult::Fail;
            }
        }
        ctx.action_bar(match kind {
            Kind::Breeder => "Breeder: insert two villagers and enough food",
            Kind::Incubator => "Incubator: insert a baby villager",
            Kind::Converter => "Converter: insert a villager, golden apple and weakness potion",
            Kind::Farmer => "Farmer: insert a villager and plantable seed",
            Kind::IronFarm => "Iron Farm: insert a villager",
            Kind::Trader => "Trader: insert a villager and profession workstation",
            Kind::InventoryViewer => "Inventory Viewer: insert a villager and open its inventory",
        });
        return BlockUseResult::Success;
    };
    let cue = if kind == Kind::Farmer && had_seed && machine.seed.is_none() && residents > 0 {
        Some(crate::sound::NO)
    } else {
        (matches!(
            kind,
            Kind::Breeder | Kind::Farmer | Kind::IronFarm | Kind::Trader
        ) && machine.villagers.iter().flatten().count() < residents)
            .then_some(crate::sound::CELEBRATE)
    };
    give_extracted(ctx, &snapshot, &machine, &item, cue)
}

fn villager_profession(saved: &[u8]) -> Option<String> {
    let mob: Compound = fastnbt::from_bytes(saved).ok()?;
    let Value::Compound(data) = mob.get("VillagerData")? else {
        return None;
    };
    let Value::String(profession) = data.get("profession")? else {
        return None;
    };
    Some(profession.clone())
}

pub(crate) fn open_station_inventory(
    ctx: &UseBlock<'_>,
    snapshot: &EntitySnapshot,
) -> Option<BlockUseResult> {
    if ctx.sneaking
        || !ctx.with_item
        || stack_id(&ctx.stack.read()?).as_deref() != Some("minecraft:book")
    {
        return None;
    }
    banks::open(ctx, snapshot)
}

fn open_viewer(
    ctx: &mut UseBlock<'_>,
    snapshot: &content::EntitySnapshot,
    machine: &Machine,
) -> BlockUseResult {
    let (Some(runtime), Some(villager), Some(player), Some(&menu_kind)) = (
        RUNTIME.get(),
        machine.villagers[0].as_deref(),
        ctx.player.and_then(|entity| entity.as_player()),
        STATION_MENU.get(),
    ) else {
        return BlockUseResult::Fail;
    };
    let Some(contents) = viewer_preview(villager) else {
        return BlockUseResult::Fail;
    };
    let context = ViewerContext {
        position: ctx.position,
        incarnation: snapshot.incarnation,
        generation: machine.viewer_generation,
        farmer: farmer_profession(villager),
    };
    let view = (scramble(context.incarnation ^ scramble(context.generation)) & !3) | 1;
    let access = std::array::from_fn::<_, 18, _>(|slot| Access {
        take: slot < 12,
        insert: slot < 12,
    });
    let limits = std::array::from_fn::<_, 18, _>(|slot| u8::from((8..12).contains(&slot)));
    if runtime.menus.open_limited(
        &player,
        menu_kind,
        view,
        &moddedmc_api::inventory_menu::layout_title(
            "easy_villagers:inventory_viewer",
            "Villager Inventory",
        ),
        ManagedSlots {
            world: ctx.world,
            access: &access,
            controls: &[],
            context: &context.encode(),
        },
        &limits,
        || Some(contents),
    ) {
        let roles = [Role::Feet, Role::Legs, Role::Chest, Role::Head];
        let slots = std::array::from_fn::<_, 12, _>(|index| Slot {
            index: index as u8,
            role: if index < 8 {
                Role::Storage
            } else {
                roles[index - 8]
            },
            x: 52 + (if index < 8 { index % 4 } else { 11 - index }) as u16 * 18,
            y: [20, 38, 69][index / 4],
        });
        runtime.screens.show_textured(
            &player,
            menu_kind,
            view,
            Layout {
                width: 176,
                height: 182,
                inventory: [8, 100, 158],
                slots: &slots,
            },
            ScreenState {
                text: if context.farmer {
                    "Farmer inventory"
                } else {
                    ""
                },
                ..ScreenState::default()
            },
            Texture {
                resource: "easy_villagers:textures/gui/container/villager_inventory.png",
                width: 256,
                height: 256,
                status_y: 57,
                regions: &[TextureRegion {
                    x: 0,
                    y: 0,
                    u: 0,
                    v: 0,
                    width: 176,
                    height: 182,
                }],
            },
        );
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

fn give_extracted(
    ctx: &mut UseBlock<'_>,
    snapshot: &content::EntitySnapshot,
    machine: &Machine,
    item: &[u8],
    cue: Option<&str>,
) -> BlockUseResult {
    let Some(next) = machine.write(ctx.position) else {
        return BlockUseResult::Fail;
    };
    withdraw_to_player(ctx, snapshot, &next, item, cue)
}

/// The callback's hand stack is detached. Debit the physical slot together
/// with the station, and leave that detached copy untouched.
pub(crate) fn deposit_held(
    ctx: &UseBlock<'_>,
    snapshot: &content::EntitySnapshot,
    item: &[u8],
    amount: u32,
    next: &[u8],
) -> bool {
    let Some(runtime) = RUNTIME.get() else {
        return false;
    };
    let Some(player) = ctx.player else {
        return false;
    };
    let Some(slot) = player.player_selected_slot().filter(|slot| *slot < 9) else {
        return false;
    };
    let Some(before) = player.player_inventory_stack(slot) else {
        return false;
    };
    let Some((_, id, count)) = stack_info(&before) else {
        return false;
    };
    if !ctx.main_hand
        || !same_item(&before, item)
        || stack_count(item) != Some(count)
        || amount == 0
        || amount > count as u32
        || player.player_selected_slot() != Some(slot)
    {
        return false;
    }
    // Creative commodity deposits retain the held item; unique villager
    // capsules must still be consumed to avoid duplicating their identity.
    let after = if ctx.creative && id != capsule::ITEM {
        before.clone()
    } else if amount == count as u32 {
        Vec::new()
    } else {
        let Some(after) = with_count(&before, count - amount as i32) else {
            return false;
        };
        after
    };
    runtime.transactions.compare(
        ctx.world,
        player,
        &[SlotEdit {
            slot,
            expected: &before,
            replacement: &after,
        }],
        Some(BlockEntityEdit {
            position: ctx.position,
            expected: snapshot,
            replacement: next,
        }),
    )
}

struct ReceiveEdit {
    slot: u32,
    before: Vec<u8>,
    after: Vec<u8>,
}

fn plan_receive(
    inventory: &[Option<Vec<u8>>],
    item: &[u8],
    maximum: u32,
    preferred_empty_slot: Option<u32>,
) -> Option<Vec<ReceiveEdit>> {
    let maximum = i32::try_from(maximum)
        .ok()
        .filter(|n| (1..=99).contains(n))?;
    let mut left = stack_count(item)?;
    if let Some(slot) = preferred_empty_slot
        && inventory.get(slot as usize).is_some_and(Option::is_none)
        && left <= maximum
    {
        return Some(vec![ReceiveEdit {
            slot,
            before: Vec::new(),
            after: with_count(item, left)?,
        }]);
    }
    let mut edits = Vec::new();
    for (slot, before) in inventory.iter().enumerate() {
        let Some(before) = before else { continue };
        if !same_item(before, item) {
            continue;
        }
        let count = stack_count(before)?;
        let moved = (maximum - count).max(0).min(left);
        if moved == 0 {
            continue;
        }
        edits.push(ReceiveEdit {
            slot: slot as u32,
            before: before.clone(),
            after: with_count(before, count + moved)?,
        });
        left -= moved;
        if left == 0 {
            return Some(edits);
        }
    }
    for (slot, before) in inventory.iter().enumerate() {
        if before.is_some() {
            continue;
        }
        let moved = maximum.min(left);
        edits.push(ReceiveEdit {
            slot: slot as u32,
            before: Vec::new(),
            after: with_count(item, moved)?,
        });
        left -= moved;
        if left == 0 {
            return Some(edits);
        }
    }
    None
}

/// Withdraw a whole output. The Viewer can drop its resident as an atomic
/// cell-to-item transfer if the player has no room.
pub(crate) fn withdraw_to_player(
    ctx: &UseBlock<'_>,
    snapshot: &content::EntitySnapshot,
    next: &[u8],
    item: &[u8],
    cue: Option<&str>,
) -> BlockUseResult {
    let Some(runtime) = RUNTIME.get() else {
        return BlockUseResult::Fail;
    };
    let Some(player) = ctx.player else {
        return BlockUseResult::Fail;
    };
    let Some(maximum) = runtime
        .stacks
        .and_then(|stacks| stacks.info(item))
        .map(|info| info.max_count)
    else {
        return BlockUseResult::Fail;
    };
    let inventory: Vec<_> = (0..36)
        .map(|slot| player.player_inventory_stack(slot))
        .collect();
    // Source station sneak-removal returns the resident, crop or jobsite
    // directly to an empty hand, before considering other inventory slots.
    let preferred_empty_slot = if ctx.main_hand && ctx.sneaking {
        player.player_selected_slot().filter(|slot| *slot < 9)
    } else {
        None
    };
    let committed =
        if let Some(edits) = plan_receive(&inventory, item, maximum, preferred_empty_slot) {
            let slots: Vec<_> = edits
                .iter()
                .map(|edit| SlotEdit {
                    slot: edit.slot,
                    expected: &edit.before,
                    replacement: &edit.after,
                })
                .collect();
            runtime.transactions.compare(
                ctx.world,
                player,
                &slots,
                Some(BlockEntityEdit {
                    position: ctx.position,
                    expected: snapshot,
                    replacement: next,
                }),
            )
        } else if from_state(ctx.state) == Some(Kind::InventoryViewer) {
            runtime.block_output.item(
                ctx.world,
                moddedmc_api::block_output::CellEdit {
                    position: ctx.position,
                    state: snapshot.state,
                    incarnation: snapshot.incarnation,
                    expected: Some(&snapshot.nbt),
                    replacement_state: snapshot.state,
                    replacement: Some(next),
                },
                None,
                item,
            )
        } else {
            ctx.action_bar("Make room in your inventory before extracting");
            return BlockUseResult::Success;
        };
    if committed {
        if let Some(cue) = cue {
            crate::sound::play(ctx.world, ctx.position, cue);
        }
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

pub fn plan_hopper(
    position: Pos,
    state: u32,
    saved: &[u8],
    item: &[u8],
    output: Option<u32>,
) -> Option<Vec<u8>> {
    let mut machine = Machine::read(from_state(state)?, saved)?;
    if let Some(slot) = output {
        machine.take_automation(slot as usize, Some(item))?;
    } else {
        let maximum = RUNTIME.get()?.stacks?.info(item)?.max_count;
        if machine.receive_automation(item, maximum) != 1 {
            return None;
        }
    }
    machine.invalidate_viewer();
    machine.write(position)
}

pub fn receive(offer: Offer<'_>) -> u32 {
    let Some(kind) = from_state(offer.state) else {
        return 0;
    };
    let Some(runtime) = RUNTIME.get() else {
        return 0;
    };
    let Some(snapshot) = offer.world.entity_snapshot(offer.position) else {
        return 0;
    };
    if snapshot.state != offer.state {
        return 0;
    }
    let Some(mut machine) = Machine::read(kind, &snapshot.nbt) else {
        return 0;
    };
    let maximum = runtime
        .stacks
        .and_then(|stacks| stacks.info(offer.stack))
        .map_or(0, |info| info.max_count);
    let accepted = machine.receive_automation(offer.stack, maximum);
    if accepted == 0 {
        return 0;
    }
    machine.invalidate_viewer();
    let Some(next) = machine.write(offer.position) else {
        return 0;
    };
    if offer.simulate || offer.world.compare_entity(offer.position, &snapshot, &next) {
        if !offer.simulate {
            banks::refresh(
                offer.world,
                offer.position,
                offer.state,
                snapshot.incarnation,
            );
        }
        accepted
    } else {
        0
    }
}

pub fn take(take: Take<'_>) -> Option<Vec<u8>> {
    let kind = from_state(take.state)?;
    let snapshot = take.world.entity_snapshot(take.position)?;
    if snapshot.state != take.state {
        return None;
    }
    let mut machine = Machine::read(kind, &snapshot.nbt)?;
    let result = machine.take_automation(take.slot as usize, take.expected)?;
    if take.expected.is_some() {
        machine.invalidate_viewer();
        let next = machine.write(take.position)?;
        if !take.world.compare_entity(take.position, &snapshot, &next) {
            return None;
        }
        banks::refresh(take.world, take.position, take.state, snapshot.incarnation);
    }
    Some(result)
}

pub(crate) fn station_loot(
    stacks: moddedmc_api::stacks::ItemStacks,
    drop: &content::NativeBlockDrop<'_>,
) -> Option<Vec<Vec<u8>>> {
    let kind = from_state(drop.state)?;
    let machine = Machine::read(kind, drop.block_entity?)?;
    let portable = kind != Kind::InventoryViewer && machine.base.contains_key(RECORD);
    crate::portable_station_drop(stacks, drop, portable, || machine.drops())
}

#[cfg(test)]
mod converter_placement_tests {
    use super::*;

    const PLACED_STATE: u32 = 101;
    const POS: Pos = Pos { x: 2, y: 64, z: 3 };
    const OWNER: [u8; 16] = [1; 16];

    fn snapshot(state: u32, id: &str) -> EntitySnapshot {
        let fields = Compound::from([
            ("id".into(), Value::String(id.into())),
            ("x".into(), Value::Int(POS.x)),
            ("y".into(), Value::Int(POS.y)),
            ("z".into(), Value::Int(POS.z)),
            ("OtherData".into(), Value::Int(47)),
        ]);
        EntitySnapshot {
            state,
            incarnation: 12,
            nbt: fastnbt::to_bytes(&fields).unwrap(),
        }
    }

    #[test]
    fn refuses_unavailable_or_changed_loaded_state_without_a_snapshot() {
        for current in [None, Some(102), Some(content::UNLOADED_STATE)] {
            let read = || panic!("must not request a known mismatched entity");
            let planned = converter_placement_data(POS, PLACED_STATE, OWNER, current, read);
            assert!(planned.is_none());
        }
    }

    #[test]
    fn shared_snapshot_gate_refuses_known_and_raced_mismatches() {
        let matched = Some(PLACED_STATE);
        let forbidden = || panic!("must not request a known mismatched entity");
        assert!(crate::matching_station_snapshot(PLACED_STATE, Some(102), forbidden).is_none());
        let stale = || Some(snapshot(102, "test_fixture:unrelated_machine"));
        assert!(crate::matching_station_snapshot(PLACED_STATE, matched, stale).is_none());

        let valid = snapshot(PLACED_STATE, Kind::Converter.id());
        let original = valid.clone();
        let read = || Some(valid);
        let restored = crate::matching_station_snapshot(PLACED_STATE, matched, read).unwrap();
        assert_eq!(restored.state, original.state);
        assert_eq!(restored.incarnation, original.incarnation);
        assert_eq!(restored.nbt, original.nbt);
    }

    #[test]
    fn refuses_a_foreign_snapshot_even_if_the_record_is_absent() {
        let foreign = snapshot(102, "test_fixture:unrelated_machine");
        // The old converter decoder legitimately accepts an absent record.
        let previous = Machine::read(Kind::Converter, &foreign.nbt).unwrap();
        assert!(previous.owner.is_none());
        let matched = Some(PLACED_STATE);
        for other in [foreign, snapshot(103, Kind::Converter.id())] {
            let read = || Some(other);
            let planned = converter_placement_data(POS, PLACED_STATE, OWNER, matched, read);
            assert!(planned.is_none());
        }
    }

    #[test]
    fn initializes_the_matching_state_without_replacing_existing_owner_data() {
        let current = snapshot(PLACED_STATE, Kind::Converter.id());
        let original: Compound = fastnbt::from_bytes(&current.nbt).unwrap();
        let matched = Some(PLACED_STATE);
        let read = || Some(current);
        let planned = converter_placement_data(POS, PLACED_STATE, OWNER, matched, read);
        let (mut preimage, saved) = planned.unwrap();
        assert_eq!(preimage.state, PLACED_STATE);
        assert_eq!(preimage.incarnation, 12);
        assert_eq!(
            fastnbt::from_bytes::<Compound>(&preimage.nbt).unwrap(),
            original
        );
        let machine = Machine::read(Kind::Converter, &saved).unwrap();
        assert_eq!(machine.owner, Some(OWNER));
        for (key, value) in original {
            assert_eq!(machine.base.get(&key), Some(&value));
        }
        preimage.nbt = saved;
        let read = || Some(preimage);
        let planned = converter_placement_data(POS, PLACED_STATE, [2; 16], matched, read);
        assert!(planned.is_none());
    }
}
