//! Survival utility stations from Easy Villagers 1.1.49+26.3.
//!
//! The vanilla barrel carrier only exposes stock-client interactions. All
//! inventories, captured villagers and progress live in the same persisted
//! block-entity record, and each actor uses an incarnation-aware CAS update.
//! Rendering and bespoke Java GUIs need separate client capabilities.

use std::{
    collections::{HashMap, HashSet},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use fastnbt::{ByteArray, IntArray, Value};
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, BlockMaterial, Content, ContentEvent, EntitySnapshot, State, World},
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
#[cfg(test)]
const IRON_TIME: i64 = 4800;
#[cfg(test)]
const CONVERSION_TIME: i64 = 60 + 60 + 6000 + 60;
static NEWBORN_COUNTER: AtomicU64 = AtomicU64::new(1);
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

pub const BREEDER: &str = "easy_villagers:breeder";
pub const INCUBATOR: &str = "easy_villagers:incubator";
pub const CONVERTER: &str = "easy_villagers:converter";
pub const BLOCKS: [&str; 7] = [
    "easy_villagers:trader",
    BREEDER,
    INCUBATOR,
    CONVERTER,
    "easy_villagers:farmer",
    "easy_villagers:iron_farm",
    "easy_villagers:inventory_viewer",
];

impl Kind {
    fn ticks_after_simulation(self) -> bool {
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

pub(crate) fn has_presentation(state: u32) -> bool {
    from_state(state).is_some()
}

pub(crate) fn presentation(state: u32, saved: &[u8]) -> Option<String> {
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
    let content = RUNTIME.get()?.content;
    Kind::all()
        .into_iter()
        .find(|kind| content.state(kind.id()) == Some(state))
}

pub fn register(content: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for kind in Kind::all() {
        content.add_block(
            reg,
            &Block {
                id: kind.id(),
                display_name: kind.title(),
                entity: kind.id(),
                item_model: "minecraft:block/barrel",
                states: &[State {
                    properties: "",
                    physical: "minecraft:barrel",
                    model: "minecraft:block/barrel",
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    shape: &[],
                }],
            },
            None,
        )?;
        content.set_block_material(
            reg,
            kind.id(),
            &BlockMaterial {
                template: "minecraft:barrel",
                hardness: Some(2.5),
                map_color: None,
            },
        )?;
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
    // Pumpkin adds an empty components map when the peeked item is decoded
    // and reserialized for a hopper commit. It is identical to no patch.
    for fields in [&mut a, &mut b] {
        if matches!(fields.get("components"), Some(Value::Compound(components)) if components.is_empty())
        {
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

#[cfg(test)]
fn binding_curse(item: &[u8]) -> bool {
    let Ok(fields) = fastnbt::from_bytes::<Compound>(item) else {
        return true;
    };
    let Some(Value::Compound(components)) = fields.get("components") else {
        return false;
    };
    let Some(Value::Compound(enchantments)) = components.get("minecraft:enchantments") else {
        return false;
    };
    let levels = match enchantments.get("levels") {
        Some(Value::Compound(levels)) => levels,
        _ => enchantments,
    };
    levels.contains_key("minecraft:binding_curse") || levels.contains_key("binding_curse")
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

#[cfg(test)]
fn viewer_take(villager: &mut Vec<u8>, selected: usize, creative: bool) -> Option<Vec<u8>> {
    if selected >= 8 {
        let mut armor = viewer_armor(villager)?;
        let item = armor.get(selected - 8)?.as_ref()?;
        if !creative && binding_curse(item) {
            return None;
        }
        let result = armor[selected - 8].take()?;
        *villager = viewer_replace_armor(villager, &armor)?;
        return Some(result);
    }
    let mut slots = viewer_items(villager)?;
    let result = slots.get_mut(selected)?.take()?;
    let updated = viewer_replace(villager, &slots)?;
    *villager = updated;
    Some(result)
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

#[test]
fn station_control_position_round_trips() {
    for pos in [
        Pos {
            x: -29_999_999,
            y: -64,
            z: 29_999_999,
        },
        Pos {
            x: 123,
            y: 320,
            z: -456,
        },
    ] {
        assert_eq!(station_position(&station_context(pos)), Some(pos));
    }
    assert_eq!(station_position(&[]), None);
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
    // Fresh entropy and a process-local monotone nonce prevent repeat UUIDs
    // when multiple breeders complete in the same tick, including restarts.
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let salt = random_seed(pos, tick) ^ NEWBORN_COUNTER.fetch_add(1, Ordering::Relaxed);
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
    let infant = Compound::from([
        ("id".into(), Value::String(capsule::VILLAGER.into())),
        ("UUID".into(), Value::IntArray(IntArray::new(uuid))),
        ("Age".into(), Value::Int(-24000)),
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
    let saved = fastnbt::to_bytes(&infant).ok()?;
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
        let elapsed = if self.kind.ticks_after_simulation() {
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

type Sites = HashMap<String, HashMap<Pos, Kind>>;
static LOADED: OnceLock<Mutex<Sites>> = OnceLock::new();
fn queue() -> &'static Mutex<Sites> {
    LOADED.get_or_init(|| Mutex::new(HashMap::new()))
}

fn breeding_boundary(now: i64, period: i64) -> bool {
    now >= 0 && now.rem_euclid(period) == 0
}

pub fn on_tick(world: World<'_>, _tick: u64, events: &[ContentEvent]) {
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let now = world.game_time().unwrap_or(-1);
    let sites = {
        let Ok(mut guard) = queue().lock() else {
            return;
        };
        let sites = if let Some(existing) = guard.get_mut(dimension) {
            existing
        } else if events.is_empty() {
            return;
        } else {
            guard.entry(dimension.into()).or_default()
        };
        for event in events {
            if event.reason == content::UNLOADED || event.reason == content::MOVED_STATE_CHANGED {
                sites.remove(&event.position);
            } else if let Some(kind) = from_state(event.state)
                && !kind.ticks_after_simulation()
            {
                sites.insert(event.position, kind);
            } else {
                sites.remove(&event.position);
            }
        }
        if sites.is_empty() || !breeding_boundary(now, INTERVAL as i64) {
            return;
        }
        sites
            .iter()
            .map(|(pos, kind)| (*pos, *kind))
            .collect::<Vec<_>>()
    };
    for (pos, kind) in sites {
        let Some(snapshot) = world.entity_snapshot(pos) else {
            continue;
        };
        if from_state(snapshot.state) != Some(kind) {
            if let Ok(mut guard) = queue().lock()
                && let Some(sites) = guard.get_mut(dimension)
            {
                sites.remove(&pos);
            }
            continue;
        }
        let Some(mut machine) = Machine::read(kind, &snapshot.nbt) else {
            continue;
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
            continue;
        };
        let harvest = WorldHarvest { world, runtime };
        let initialized = kind == Kind::Trader
            && machine.villagers[0]
                .as_mut()
                .is_some_and(|villager| crate::trading::ensure_native_offers(world, pos, villager));
        if (machine.tick(pos, now, None, &harvest, |_| false) || initialized)
            && let Some(saved) = machine.write(pos)
            && if kind != Kind::InventoryViewer
                && (machine.input != previous_slots.0 || machine.output != previous_slots.1)
            {
                save_station_projection(world, pos, &snapshot, &machine, &saved)
            } else {
                world.compare_entity(pos, &snapshot, &saved)
            }
        {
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
}

pub fn tick_active(world: World<'_>, now: i64, pos: Pos, snapshot: &EntitySnapshot) {
    let Some(kind) = from_state(snapshot.state).filter(|kind| kind.ticks_after_simulation()) else {
        return;
    };
    let Some(runtime) = RUNTIME.get() else {
        return;
    };
    let Some(mut machine) = Machine::read(kind, &snapshot.nbt) else {
        return;
    };
    let settings = crate::config::get();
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
    if machine.tick(pos, now, biome.as_deref(), &harvest, |owner| {
        runtime
            .entities
            .with_entity_uuid(world, owner, |_, entity| entity.as_player().is_some())
            == Some(true)
    }) && let Some(saved) = machine.write(pos)
        && world.compare_entity(pos, snapshot, &saved)
    {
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
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return;
    };
    let Some(mut machine) = Machine::read(Kind::Converter, &snapshot.nbt) else {
        return;
    };
    if machine.owner.is_some() {
        return;
    }
    machine.owner = Some(owner);
    if let Some(saved) = machine.write(pos) {
        let _ = world.compare_entity(pos, &snapshot, &saved);
    }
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
mod tests {
    use super::*;

    struct TestHarvest;

    impl Harvest for TestHarvest {
        fn crop_max_age(&self, seed: &str) -> Option<i32> {
            match seed {
                "minecraft:wheat_seeds" => Some(7),
                "test:seed" => Some(12),
                _ => None,
            }
        }

        fn crop_drops(&self, seed: &str, age: i32, _: Pos, _: i64) -> Option<HarvestDrops> {
            assert_eq!(Some(age), self.crop_max_age(seed));
            let id = if seed == "test:seed" {
                "minecraft:diamond"
            } else {
                "minecraft:wheat"
            };
            Some(vec![(make_stack(id, 1)?, 64)])
        }

        fn golem_drops(&self, _: Pos, _: i64) -> Option<HarvestDrops> {
            Some(vec![(make_stack("minecraft:iron_ingot", 4)?, 64)])
        }
    }

    #[test]
    fn player_extraction_requires_space_for_entire_output() {
        let item = make_stack("minecraft:bread", 3).unwrap();
        let almost_full = make_stack("minecraft:bread", 63).unwrap();
        let stone = make_stack("minecraft:stone", 64).unwrap();
        let mut slots = vec![Some(stone); 36];
        slots[4] = Some(almost_full);
        assert!(plan_receive(&slots, &item, 64, None).is_none());
        slots[12] = None;
        let edits = plan_receive(&slots, &item, 64, None).unwrap();
        assert_eq!(edits.len(), 2);
        assert_eq!((edits[0].slot, stack_count(&edits[0].after)), (4, Some(64)));
        assert_eq!((edits[1].slot, stack_count(&edits[1].after)), (12, Some(2)));
        assert!(edits[1].before.is_empty());
        assert_eq!(stack_count(slots[4].as_ref().unwrap()), Some(63));
        assert!(slots[12].is_none());
    }

    #[test]
    fn viewer_withdrawal_prefers_empty_selected_hand() {
        let capsule = capsule::encode_item(&capsule::tests::sample()).unwrap();
        let mut slots = vec![None; 36];
        let edits = plan_receive(&slots, &capsule, 1, Some(5)).unwrap();
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].slot, 5);
        assert!(edits[0].before.is_empty());
        assert_same_nbt(&edits[0].after, &capsule);

        slots[5] = make_stack("minecraft:stone", 1);
        let edits = plan_receive(&slots, &capsule, 1, Some(5)).unwrap();
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].slot, 0);
        assert_same_nbt(&edits[0].after, &capsule);
    }

    const POS: Pos = Pos {
        x: 100,
        y: 64,
        z: -200,
    };

    fn saved(kind: Kind) -> Machine {
        let mut machine = Machine::empty(kind);
        machine.villagers[0] = Some(capsule::tests::sample());
        machine
    }

    // fastnbt serializes Compound values backed by HashMap, whose key order is
    // intentionally unspecified. Compare decoded NBT semantics rather than
    // byte order when asserting that an idle tick did not dirty a block entity.
    fn assert_same_nbt(left: &[u8], right: &[u8]) {
        let left: Compound = fastnbt::from_bytes(left).unwrap();
        let right: Compound = fastnbt::from_bytes(right).unwrap();
        assert_eq!(left, right);
    }

    fn offered_villager() -> Vec<u8> {
        let mut root: Compound = fastnbt::from_bytes(&capsule::tests::sample()).unwrap();
        root.insert("Age".into(), Value::Int(0));
        let offer = |purchase: &str, amount: i32, result: &str, count: i32, xp: i32| {
            Value::Compound(Compound::from([
                (
                    "buy".into(),
                    Value::Compound(
                        fastnbt::from_bytes(&make_stack(purchase, amount).unwrap()).unwrap(),
                    ),
                ),
                (
                    "sell".into(),
                    Value::Compound(
                        fastnbt::from_bytes(&make_stack(result, count).unwrap()).unwrap(),
                    ),
                ),
                ("uses".into(), Value::Int(0)),
                ("maxUses".into(), Value::Int(12)),
                ("xp".into(), Value::Int(xp)),
            ]))
        };
        root.insert(
            "Offers".into(),
            Value::Compound(Compound::from([(
                "Recipes".into(),
                Value::List(vec![
                    offer("minecraft:emerald", 4, "minecraft:bread", 3, 5),
                    offer("minecraft:diamond", 1, "minecraft:iron_ingot", 2, 7),
                ]),
            )])),
        );
        fastnbt::to_bytes(&root).unwrap()
    }

    #[test]
    fn breeder_hearts_match_source_volume() {
        let positions = breeder_hearts(POS, 1200);
        assert_eq!(positions.len(), 5);
        for (index, [x, y, z]) in positions.iter().copied().enumerate() {
            assert!((f64::from(POS.x)..f64::from(POS.x) + 1.0).contains(&x));
            assert!((f64::from(POS.y) + 1.0..f64::from(POS.y) + 2.0).contains(&y));
            assert!((f64::from(POS.z)..f64::from(POS.z) + 1.0).contains(&z));
            assert!(!positions[..index].contains(&[x, y, z]));
        }
    }

    #[test]
    fn all_machine_families_roundtrip_and_reject_foreign_versions() {
        for kind in Kind::all() {
            let mut machine = saved(kind);
            machine.input[0] = make_stack("minecraft:bread", 6);
            machine.output[1] = make_stack("minecraft:iron_ingot", 3);
            machine.last_tick = 1200;
            machine.selected = 1;
            machine.base.insert("Unrelated".into(), Value::Int(19));
            let bytes = machine.write(POS).unwrap();
            let loaded = Machine::read(kind, &bytes).unwrap();
            assert_eq!(loaded.villagers[0], machine.villagers[0]);
            assert_eq!(loaded.input[0], machine.input[0]);
            assert_eq!(loaded.output[1], machine.output[1]);
            assert_eq!(loaded.last_tick, 1200);
            assert_eq!(loaded.selected, 1);
            assert_eq!(loaded.base.get("Unrelated"), Some(&Value::Int(19)));
            let mut corrupt: Compound = fastnbt::from_bytes(&bytes).unwrap();
            if let Some(Value::Compound(record)) = corrupt.get_mut(RECORD) {
                record.insert("Version".into(), Value::Int(77));
            }
            assert!(Machine::read(kind, &fastnbt::to_bytes(&corrupt).unwrap()).is_none());
        }
    }

    #[test]
    fn idle_blocks_do_not_write_dirty_nbt_or_advance_adult_villagers() {
        for kind in Kind::all() {
            let mut empty = Machine::empty(kind);
            let before = empty.write(POS).unwrap();
            assert!(!empty.tick(POS, 1200, None, &TestHarvest, |_| false));
            assert_same_nbt(&before, &empty.write(POS).unwrap());
        }
        for kind in [Kind::Breeder, Kind::InventoryViewer] {
            let mut adult = Machine::empty(kind);
            let mut villager: Compound = fastnbt::from_bytes(&capsule::tests::sample()).unwrap();
            villager.insert("Age".into(), Value::Int(0));
            adult.villagers[0] = Some(fastnbt::to_bytes(&villager).unwrap());
            let before = adult.write(POS).unwrap();
            assert!(!adult.tick(POS, 6000, None, &TestHarvest, |_| false));
            assert_same_nbt(&before, &adult.write(POS).unwrap());
        }
    }

    #[test]
    fn active_machine_commits_cycle_progress_even_at_full_output() {
        let mut iron = Machine::empty(Kind::IronFarm);
        let mut villager: Compound = fastnbt::from_bytes(&capsule::tests::sample()).unwrap();
        villager.insert("Age".into(), Value::Int(0));
        iron.villagers[0] = Some(fastnbt::to_bytes(&villager).unwrap());
        iron.output = std::array::from_fn(|_| make_stack("minecraft:stone", 64));
        iron.progress = IRON_TIME - 20;
        assert!(iron.tick(POS, IRON_TIME, None, &TestHarvest, |_| false));
        assert_eq!(iron.progress, 0);
        let mut iron = Machine::read(Kind::IronFarm, &iron.write(POS).unwrap()).unwrap();
        assert!(iron.tick(POS, IRON_TIME + 20, None, &TestHarvest, |_| false));
        assert_eq!(iron.progress, 20);
        iron.output[0] = None;
        iron.output[1] = None;
        assert!(iron.tick(POS, IRON_TIME + 40, None, &TestHarvest, |_| false));
        assert_eq!(iron.progress, 40);
        assert!(iron.output[0].is_none());
        assert!(iron.output[1].is_none());
        let mut incubator = Machine::empty(Kind::Incubator);
        let mut baby: Compound = fastnbt::from_bytes(&capsule::tests::sample()).unwrap();
        baby.insert("Age".into(), Value::Int(-40));
        let item = capsule::encode_item(&fastnbt::to_bytes(&baby).unwrap()).unwrap();
        assert_eq!(incubator.receive(&item, 1), 1);
        assert!(incubator.tick(POS, 100, None, &TestHarvest, |_| false));
        assert_eq!(age(incubator.villagers[0].as_deref().unwrap()), Some(-38));
        for completed_tick in 101..=119 {
            assert!(incubator.tick(POS, completed_tick, None, &TestHarvest, |_| false));
        }
        assert_eq!(age(incubator.villagers[0].as_deref().unwrap()), Some(0));
        for completed_tick in 120..=139 {
            assert!(incubator.tick(POS, completed_tick, None, &TestHarvest, |_| false));
        }
        assert_eq!(age(incubator.villagers[0].as_deref().unwrap()), Some(20));
        assert!(incubator.tick(POS, 140, None, &TestHarvest, |_| false));
        assert!(incubator.villagers[0].is_none());
        assert_eq!(
            stack_id(incubator.output[0].as_deref().unwrap()).as_deref(),
            Some(capsule::ITEM)
        );
    }

    #[test]
    fn breeder_large_villager_payloads_preserve_every_byte_within_host_limit() {
        let mut first: Compound = fastnbt::from_bytes(&capsule::tests::sample()).unwrap();
        first.insert(
            "ResearchPayload".into(),
            Value::ByteArray(ByteArray::new(vec![37i8; 50 * 1024])),
        );
        let mut second = first.clone();
        second.insert(
            "UUID".into(),
            Value::IntArray(IntArray::new(vec![5, 6, 7, 8])),
        );
        let parent_a = fastnbt::to_bytes(&first).unwrap();
        let parent_b = fastnbt::to_bytes(&second).unwrap();
        let mut third = first.clone();
        third.insert(
            "UUID".into(),
            Value::IntArray(IntArray::new(vec![9, 10, 11, 12])),
        );
        let third = fastnbt::to_bytes(&third).unwrap();
        let mut breeder = Machine::empty(Kind::Breeder);
        breeder.villagers = [Some(parent_a.clone()), Some(parent_b.clone())];
        breeder.output[0] = Some(capsule::encode_item(&third).unwrap());
        let nbt = breeder
            .write(POS)
            .expect("machine must support multiple 50 KiB villagers");
        assert!(nbt.len() > 128 * 1024 && nbt.len() < MAX_STATE);
        let recovered = Machine::read(Kind::Breeder, &nbt).unwrap();
        assert_eq!(recovered.villagers[0], Some(parent_a));
        assert_eq!(recovered.villagers[1], Some(parent_b));
        assert_eq!(recovered.output, breeder.output);
        assert_eq!(
            capsule::decode_item(recovered.output[0].as_deref().unwrap()).unwrap(),
            third
        );
    }

    #[test]
    fn breeder_reads_scalar_and_compound_food_components_after_reload() {
        let mut machine = Machine::empty(Kind::Breeder);
        let custom_food = |value| {
            fastnbt::to_bytes(&Compound::from([
                ("id".into(), Value::String("minecraft:apple".into())),
                ("count".into(), Value::Int(2)),
                (
                    "components".into(),
                    Value::Compound(Compound::from([("minecraft:villager_food".into(), value)])),
                ),
            ]))
            .unwrap()
        };
        let scalar = custom_food(Value::Int(7));
        let compound = custom_food(Value::Compound(Compound::from([(
            "nutrition".into(),
            Value::Int(6),
        )])));
        assert_eq!(machine.receive(&scalar, 64), 2);
        assert_eq!(machine.receive_automation(&compound, 64), 2);
        let mut reloaded = Machine::read(Kind::Breeder, &machine.write(POS).unwrap()).unwrap();
        assert!(take_breeding_food(&mut reloaded.input));
        assert!(reloaded.input.iter().all(Option::is_none));
        assert!(!take_breeding_food(&mut reloaded.input));
    }

    #[test]
    fn breeder_rejects_food_with_removed_villager_food_component() {
        let bread = make_stack("minecraft:bread", 6).unwrap();
        let (mut fields, _, _) = stack_info(&bread).unwrap();
        fields.insert(
            "components".into(),
            Value::Compound(Compound::from([(
                "!minecraft:villager_food".into(),
                Value::Compound(Compound::new()),
            )])),
        );
        let removed = fastnbt::to_bytes(&fields).unwrap();
        let mut machine = Machine::empty(Kind::Breeder);
        assert_eq!(machine.receive(&removed, 64), 0);
        assert_eq!(machine.receive_automation(&removed, 64), 0);
        // A previously saved stack with the removal must not fund a birth.
        machine.input[0] = Some(removed);
        assert!(!take_breeding_food(&mut machine.input));
        assert_eq!(machine.receive(&bread, 64), 6);
        assert!(take_breeding_food(&mut machine.input));
        assert_eq!(machine.input[0].as_deref().and_then(stack_count), Some(6));
        assert!(machine.input[1].is_none());
    }

    #[test]
    fn breeding_boundary_uses_exact_world_time_even_with_unaligned_period() {
        assert!(!breeding_boundary(-1, 37));
        assert!(breeding_boundary(37, 37));
        assert!(!breeding_boundary(40, 37));
        assert!(breeding_boundary(74, 37));
        assert!(!breeding_boundary(75, 37));
    }

    #[test]
    fn breeder_advances_a_new_juvenile_by_one_tick_at_a_breeding_boundary() {
        let mut machine = saved(Kind::Breeder);
        let mut adult = capsule::tests::sample();
        assert!(set_age(&mut adult, 0));
        let mut juvenile: Compound = fastnbt::from_bytes(&adult).unwrap();
        juvenile.insert(
            "UUID".into(),
            Value::IntArray(IntArray::new(vec![7, 8, 9, 10])),
        );
        juvenile.insert("Age".into(), Value::Int(-2));
        machine.villagers = [Some(adult), Some(fastnbt::to_bytes(&juvenile).unwrap())];
        machine.last_tick = 1180;
        machine.input[0] = make_stack("minecraft:bread", 6);
        let food = machine.input.clone();

        assert!(machine.tick(POS, 1200, None, &TestHarvest, |_| false));
        assert_eq!(age(machine.villagers[1].as_deref().unwrap()), Some(-1));
        assert_eq!(machine.input, food);
        assert!(machine.output.iter().all(Option::is_none));
        assert!(!machine.tick(POS, 1200, None, &TestHarvest, |_| false));
    }

    #[test]
    fn two_adults_breed_one_distinct_baby_only_after_24_nutrition() {
        let mut machine = saved(Kind::Breeder);
        let mut second: Compound = fastnbt::from_bytes(&capsule::tests::sample()).unwrap();
        second.insert(
            "UUID".into(),
            Value::IntArray(IntArray::new(vec![7, 8, 9, 10])),
        );
        second.insert("Age".into(), Value::Int(0));
        machine.villagers[1] = Some(fastnbt::to_bytes(&second).unwrap());
        let mut first: Compound =
            fastnbt::from_bytes(machine.villagers[0].as_deref().unwrap()).unwrap();
        first.insert("Age".into(), Value::Int(0));
        machine.villagers[0] = Some(fastnbt::to_bytes(&first).unwrap());
        machine.input[0] = make_stack("minecraft:bread", 5);
        assert!(machine.tick(POS, 1200, None, &TestHarvest, |_| false));
        assert!(machine.output.iter().all(Option::is_none));
        machine.input[1] = make_stack("minecraft:carrot", 4);
        // A full output bank must not spend either parent's food, even
        // across a restart. The next eligible cycle can retry exactly once.
        machine.output = std::array::from_fn(|_| make_stack("minecraft:stone", 64));
        let food = machine.input.clone();
        let parents = machine.villagers.clone();
        let full = machine.output.clone();
        assert!(machine.tick(POS, 2400, None, &TestHarvest, |_| false));
        assert_eq!(machine.input, food);
        assert_eq!(machine.villagers, parents);
        assert_eq!(machine.output, full);
        let mut machine = Machine::read(Kind::Breeder, &machine.write(POS).unwrap()).unwrap();
        machine.output[0] = None;
        assert!(!machine.tick(POS, 2400, None, &TestHarvest, |_| false));
        assert!(!machine.tick(POS, 2401, None, &TestHarvest, |_| false));
        assert!(!machine.tick(POS, 2420, None, &TestHarvest, |_| false));
        assert_eq!(machine.input, food);
        assert!(machine.tick(POS, 3600, None, &TestHarvest, |_| false));
        let baby = capsule::decode_item(machine.output[0].as_deref().unwrap()).unwrap();
        assert_eq!(age(&baby), Some(-24000));
        assert_ne!(
            capsule::validate_mob(&baby),
            capsule::validate_mob(machine.villagers[0].as_deref().unwrap())
        );
        assert_ne!(
            capsule::validate_mob(&baby),
            capsule::validate_mob(machine.villagers[1].as_deref().unwrap())
        );
        assert_eq!(machine.input[0], None);
        assert_eq!(machine.input[1], None);
        assert_eq!(machine.output[1..], full[1..]);
        assert!(!machine.tick(POS, 4800, None, &TestHarvest, |_| false));
        let loaded = Machine::read(Kind::Breeder, &machine.write(POS).unwrap()).unwrap();
        assert_eq!(loaded.output, machine.output);
    }

    #[test]
    fn breeder_newborn_uses_location_biome_type_if_worldgen_is_available() {
        let parent = capsule::tests::sample();
        for (biome, expected) in [
            ("minecraft:desert", "minecraft:desert"),
            ("minecraft:snowy_taiga", "minecraft:snow"),
            ("minecraft:savanna_plateau", "minecraft:savanna"),
            ("minecraft:dark_forest", "minecraft:plains"),
            ("minecraft:mangrove_swamp", "minecraft:swamp"),
        ] {
            let child = newborn(&parent, POS, 1200, Some(biome)).unwrap();
            assert_eq!(age(&child), Some(-24000));
            let fields: Compound = fastnbt::from_bytes(&child).unwrap();
            let Some(Value::Compound(data)) = fields.get("VillagerData") else {
                panic!("newborn missing VillagerData")
            };
            assert_eq!(data.get("type"), Some(&Value::String(expected.into())));
            assert_ne!(
                capsule::validate_mob(&child).unwrap(),
                capsule::validate_mob(&parent).unwrap()
            );
        }
        let fallback = newborn(&parent, POS, 1200, None).unwrap();
        let fields: Compound = fastnbt::from_bytes(&fallback).unwrap();
        let Some(Value::Compound(data)) = fields.get("VillagerData") else {
            panic!("newborn missing fallback")
        };
        assert_eq!(
            data.get("type"),
            Some(&Value::String("minecraft:plains".into()))
        );
    }

    #[test]
    fn workstation_before_villager_assigns_novice_but_preserves_experienced_career() {
        let mut novice: Compound = fastnbt::from_bytes(&offered_villager()).unwrap();
        novice.insert("Xp".into(), Value::Int(0));
        if let Some(Value::Compound(data)) = novice.get_mut("VillagerData") {
            data.insert("profession".into(), Value::String("minecraft:none".into()));
        }
        let novice = fastnbt::to_bytes(&novice).unwrap();
        let mut trader = Machine::empty(Kind::Trader);
        assert_eq!(
            trader.receive(&make_stack("minecraft:composter", 1).unwrap(), 64),
            1
        );
        assert_eq!(
            trader.receive(&capsule::encode_item(&novice).unwrap(), 1),
            1
        );
        let saved = Machine::read(Kind::Trader, &trader.write(POS).unwrap()).unwrap();
        let fields: Compound = fastnbt::from_bytes(saved.villagers[0].as_deref().unwrap()).unwrap();
        let Some(Value::Compound(data)) = fields.get("VillagerData") else {
            panic!("missing villager data")
        };
        assert_eq!(
            data.get("profession"),
            Some(&Value::String("minecraft:farmer".into()))
        );
        assert!(!fields.contains_key("Offers"));
        let mut negative_xp_fields: Compound = fastnbt::from_bytes(&offered_villager()).unwrap();
        negative_xp_fields.insert("Xp".into(), Value::Int(-1));
        let mut negative_xp = fastnbt::to_bytes(&negative_xp_fields).unwrap();
        assert!(assign_workstation(&mut negative_xp, "minecraft:composter"));
        let reassigned: Compound = fastnbt::from_bytes(&negative_xp).unwrap();
        assert!(!reassigned.contains_key("Offers"));
        assert!(farmer_profession(&negative_xp));
        let mut experienced: Compound = fastnbt::from_bytes(&offered_villager()).unwrap();
        experienced.insert("Xp".into(), Value::Int(120));
        let mut experienced = fastnbt::to_bytes(&experienced).unwrap();
        assert!(!assign_workstation(&mut experienced, "minecraft:composter"));
        let fields: Compound = fastnbt::from_bytes(&experienced).unwrap();
        let Some(Value::Compound(data)) = fields.get("VillagerData") else {
            panic!("missing experienced career")
        };
        assert_eq!(
            data.get("profession"),
            Some(&Value::String("minecraft:librarian".into()))
        );
        assert!(fields.contains_key("Offers"));
    }

    #[test]
    fn incubator_preserves_villager_and_waits_for_output_space() {
        let mut machine = Machine::empty(Kind::Incubator);
        let mut baby: Compound = fastnbt::from_bytes(&capsule::tests::sample()).unwrap();
        baby.insert("Age".into(), Value::Int(-20));
        let item = capsule::encode_item(&fastnbt::to_bytes(&baby).unwrap()).unwrap();
        assert_eq!(machine.receive(&item, 1), 1);
        machine.incubate(10);
        assert!(machine.villagers[0].is_some());
        assert_eq!(age(machine.villagers[0].as_deref().unwrap()), Some(0));
        machine.incubate(20);
        assert!(machine.villagers[0].is_some());
        assert_eq!(age(machine.villagers[0].as_deref().unwrap()), Some(20));
        machine.incubate(1);
        assert!(machine.villagers[0].is_none());
        assert!(
            machine.output[0]
                .as_ref()
                .is_some_and(|item| capsule::decode_item(item).is_ok())
        );
        let snapshot = Machine::read(Kind::Incubator, &machine.write(POS).unwrap()).unwrap();
        assert_eq!(snapshot.output, machine.output);
    }

    #[test]
    fn incubator_counts_only_completed_ticks_and_exports_at_age_twenty_one() {
        let mut machine = Machine::empty(Kind::Incubator);
        let mut baby = capsule::tests::sample();
        assert!(set_age(&mut baby, -2));
        assert_eq!(machine.receive(&capsule::encode_item(&baby).unwrap(), 1), 1);

        assert!(machine.tick(POS, 19, None, &TestHarvest, |_| false));
        assert_eq!(age(machine.villagers[0].as_deref().unwrap()), Some(0));
        assert!(!machine.tick(POS, 19, None, &TestHarvest, |_| false));
        machine = Machine::read(Kind::Incubator, &machine.write(POS).unwrap()).unwrap();
        for tick in 500..520 {
            assert!(machine.tick(POS, tick, None, &TestHarvest, |_| false));
        }
        assert!(machine.output.iter().all(Option::is_none));
        assert_eq!(age(machine.villagers[0].as_deref().unwrap()), Some(20));
        assert!(machine.tick(POS, 520, None, &TestHarvest, |_| false));
        let adult = capsule::decode_item(machine.output[0].as_deref().unwrap()).unwrap();
        assert_eq!(age(&adult), Some(21));
    }

    #[test]
    fn incubator_retries_full_output_without_losing_the_adult() {
        let mut machine = saved(Kind::Incubator);
        assert!(set_age(machine.villagers[0].as_mut().unwrap(), 20));
        machine.output = std::array::from_fn(|_| make_stack("minecraft:stone", 64));
        machine.incubate(1);
        assert!(machine.villagers[0].is_some());
        assert_eq!(age(machine.villagers[0].as_deref().unwrap()), Some(21));
        assert!(
            machine.output.iter().all(
                |slot| stack_id(slot.as_deref().unwrap()).as_deref() == Some("minecraft:stone")
            )
        );
        machine.output[0] = None;
        machine.incubate(1);
        assert!(machine.villagers[0].is_none());
        assert_eq!(
            stack_id(machine.output[0].as_deref().unwrap()).as_deref(),
            Some(capsule::ITEM)
        );
        assert_eq!(
            machine.extract(false).and_then(|item| stack_id(&item)),
            Some(capsule::ITEM.into())
        );
        assert!(machine.extract(false).is_some());
    }

    #[test]
    fn incubator_ages_blocked_adults_and_exports_at_first_available_tick() {
        let mut machine = saved(Kind::Incubator);
        assert!(set_age(machine.villagers[0].as_mut().unwrap(), 20));
        machine.output = std::array::from_fn(|_| make_stack("minecraft:stone", 64));
        assert!(machine.incubate(20));
        assert_eq!(age(machine.villagers[0].as_deref().unwrap()), Some(40));
        machine = Machine::read(Kind::Incubator, &machine.write(POS).unwrap()).unwrap();
        assert!(machine.incubate(20));
        assert_eq!(age(machine.villagers[0].as_deref().unwrap()), Some(60));
        machine.output[0] = None;
        assert!(machine.incubate(20));
        assert!(machine.villagers[0].is_none());
        let adult = capsule::decode_item(machine.output[0].as_deref().unwrap()).unwrap();
        assert_eq!(age(&adult), Some(61));
    }

    #[test]
    fn converter_accepts_weakness_components_and_consumes_two_distinct_items() {
        let weakness = |id: &str, count: i32| {
            fastnbt::to_bytes(&Compound::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(count)),
                (
                    "components".into(),
                    Value::Compound(Compound::from([(
                        "minecraft:potion_contents".into(),
                        Value::Compound(Compound::from([(
                            "potion".into(),
                            Value::String("minecraft:long_weakness".into()),
                        )])),
                    )])),
                ),
            ]))
            .unwrap()
        };
        let mut converter = Machine::empty(Kind::Converter);
        let arrow = weakness("minecraft:tipped_arrow", 3);
        assert_eq!(converter.receive_automation(&arrow, 64), 3);
        assert_eq!(
            converter.receive_automation(&make_stack("minecraft:golden_apple", 1).unwrap(), 64),
            1
        );
        assert!(take_conversion_items(&mut converter.input));
        assert_eq!(stack_count(converter.input[0].as_deref().unwrap()), Some(2));
        assert!(converter.input[1].is_none());

        let single = weakness("minecraft:golden_apple", 1);
        let mut input = [Some(single), None, None, None];
        let before = input.clone();
        assert!(!take_conversion_items(&mut input));
        assert_eq!(input, before);
        input[0] = Some(weakness("minecraft:golden_apple", 2));
        assert!(take_conversion_items(&mut input));
        assert!(input.iter().all(Option::is_none));
    }

    #[test]
    fn converter_selects_last_matching_ingredient_resources() {
        let weakness = |id: &str| {
            let mut fields = stack_info(&make_stack(id, 1).unwrap()).unwrap().0;
            fields.insert(
                "components".into(),
                Value::Compound(Compound::from([(
                    "minecraft:potion_contents".into(),
                    Value::Compound(Compound::from([(
                        "potion".into(),
                        Value::String("minecraft:weakness".into()),
                    )])),
                )])),
            );
            fastnbt::to_bytes(&fields).unwrap()
        };
        let apple = make_stack("minecraft:golden_apple", 1).unwrap();
        let arrow = weakness("minecraft:tipped_arrow");
        let potion = weakness("minecraft:potion");
        let mut input = [Some(apple.clone()), Some(arrow.clone()), Some(potion), None];
        assert!(take_conversion_items(&mut input));
        assert_eq!(input, [None, Some(arrow.clone()), None, None]);

        // The last apple can also be the last weakness resource. Both
        // extractions must succeed before any ingredient is consumed.
        let dual = weakness("minecraft:golden_apple");
        let mut input = [Some(apple), Some(arrow), Some(dual), None];
        let before = input.clone();
        assert!(!take_conversion_items(&mut input));
        assert_eq!(input, before);
    }

    #[test]
    fn converter_ages_resident_on_admission_and_each_waiting_tick() {
        let mut machine = Machine::empty(Kind::Converter);
        let mut baby = capsule::tests::sample();
        assert!(set_age(&mut baby, -100));
        let potion = fastnbt::to_bytes(&Compound::from([
            ("id".into(), Value::String("minecraft:potion".into())),
            ("count".into(), Value::Int(1)),
            (
                "components".into(),
                Value::Compound(Compound::from([(
                    "minecraft:potion_contents".into(),
                    Value::Compound(Compound::from([(
                        "potion".into(),
                        Value::String("minecraft:weakness".into()),
                    )])),
                )])),
            ),
        ]))
        .unwrap();
        assert_eq!(
            machine.receive(&make_stack("minecraft:golden_apple", 1).unwrap(), 64),
            1
        );
        assert_eq!(machine.receive(&potion, 1), 1);
        assert_eq!(machine.receive(&capsule::encode_item(&baby).unwrap(), 1), 1);
        assert!(machine.tick(POS, 20, None, &TestHarvest, |_| false));
        assert_eq!(machine.progress, 1);
        assert_eq!(age(machine.villagers[0].as_deref().unwrap()), Some(-99));
        machine.progress = crate::config::get().converting_time + 180;
        assert!(machine.tick(POS, 40, None, &TestHarvest, |_| false));
        assert!(!machine.tick(POS, 40, None, &TestHarvest, |_| false));
        assert_eq!(age(machine.villagers[0].as_deref().unwrap()), Some(-98));
        let reloaded = Machine::read(Kind::Converter, &machine.write(POS).unwrap()).unwrap();
        assert_eq!(age(reloaded.villagers[0].as_deref().unwrap()), Some(-98));
    }

    #[test]
    fn converter_requires_real_weakness_potion_and_preserves_owner_reputation() {
        let mut machine = Machine::empty(Kind::Converter);
        let owner = [
            0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x10, 0x32, 0x54, 0x76, 0x98, 0xba,
            0xdc, 0xfe,
        ];
        machine.owner = Some(owner);
        assert_eq!(
            machine.receive(&make_stack("minecraft:golden_apple", 2).unwrap(), 64),
            2
        );
        let harmless = make_stack("minecraft:potion", 1).unwrap();
        assert_eq!(machine.receive(&harmless, 1), 0);
        let potion = fastnbt::to_bytes(&Compound::from([
            ("id".into(), Value::String("minecraft:splash_potion".into())),
            ("count".into(), Value::Int(1)),
            (
                "components".into(),
                Value::Compound(Compound::from([(
                    "minecraft:potion_contents".into(),
                    Value::Compound(Compound::from([(
                        "potion".into(),
                        Value::String("minecraft:weakness".into()),
                    )])),
                )])),
            ),
        ]))
        .unwrap();
        // Keep a distinct long-weakness arrow in reserve. The source selects
        // the last matching potion resource, so this stack must survive
        // admission, blocked completion, and both saved-state round trips.
        let mut arrow: Compound = fastnbt::from_bytes(&potion).unwrap();
        arrow.insert("id".into(), Value::String("minecraft:tipped_arrow".into()));
        let Some(Value::Compound(components)) = arrow.get_mut("components") else {
            panic!("missing potion components")
        };
        components.insert(
            "minecraft:potion_contents".into(),
            Value::Compound(Compound::from([(
                "potion".into(),
                Value::String("minecraft:long_weakness".into()),
            )])),
        );
        components.insert(
            "minecraft:custom_data".into(),
            Value::Compound(Compound::from([("reserve".into(), Value::Int(42))])),
        );
        let reserve = fastnbt::to_bytes(&arrow).unwrap();
        assert_eq!(machine.receive(&reserve, 64), 1);
        assert_same_nbt(machine.input[1].as_deref().unwrap(), &reserve);
        let reserve = machine.input[1].clone().unwrap();
        assert_eq!(machine.receive(&potion, 1), 1);
        let mut villager: Compound = fastnbt::from_bytes(&capsule::tests::sample()).unwrap();
        let unrelated = Value::Compound(Compound::from([
            (
                "Target".into(),
                Value::IntArray(IntArray::new(vec![9, 8, 7, 6])),
            ),
            ("Type".into(), Value::String("minor_positive".into())),
            ("Value".into(), Value::Int(9)),
        ]));
        villager.insert("Gossips".into(), Value::List(vec![unrelated.clone()]));
        let villager = capsule::encode_item(&fastnbt::to_bytes(&villager).unwrap()).unwrap();
        assert_eq!(machine.receive(&villager, 1), 1);
        machine.convert(20, |_| false);
        assert_eq!(machine.input[1], Some(reserve.clone()));
        assert_eq!(
            machine
                .input
                .iter()
                .flatten()
                .filter(|item| stack_id(item).as_deref() == Some("minecraft:golden_apple"))
                .count(),
            1
        );
        machine.convert(CONVERSION_TIME, |_| false);
        assert_eq!(machine.progress, CONVERSION_TIME);
        assert!(machine.villagers[0].is_some());
        assert!(machine.output.iter().all(Option::is_none));
        // A restart while the recorded owner is offline must not consume
        // ingredients twice or discard the pending cure.
        let mut machine = Machine::read(Kind::Converter, &machine.write(POS).unwrap()).unwrap();
        assert_eq!(machine.owner, Some(owner));
        // Even the online owner cannot finish a cure into a full output.
        machine.output = std::array::from_fn(|_| make_stack("minecraft:stone", 64));
        let before = machine.villagers[0].clone();
        let inputs = machine.input.clone();
        assert_eq!(inputs[1], Some(reserve));
        machine.convert(20, |candidate| candidate == owner);
        assert_eq!(machine.progress, CONVERSION_TIME);
        assert_eq!(machine.villagers[0], before);
        assert_eq!(machine.input, inputs);
        let mut machine = Machine::read(Kind::Converter, &machine.write(POS).unwrap()).unwrap();
        machine.output[0] = None;
        machine.convert(20, |candidate| candidate == owner);
        assert!(machine.villagers[0].is_none());
        assert_eq!(machine.input, inputs);
        let cured = capsule::decode_item(machine.output[0].as_deref().unwrap()).unwrap();
        let data: Compound = fastnbt::from_bytes(&cured).unwrap();
        assert_eq!(data.get("Xp"), Some(&Value::Int(144)));
        assert_eq!(capsule::validate_mob(&cured).unwrap(), [1, 2, 3, 4]);
        let Some(Value::List(gossips)) = data.get("Gossips") else {
            panic!("missing cured gossip")
        };
        assert_eq!(gossips.len(), 3);
        assert!(gossips.contains(&unrelated));
        let target = Value::IntArray(IntArray::new(vec![
            0x01234567,
            0x89abcdefu32 as i32,
            0x10325476,
            0x98badcfeu32 as i32,
        ]));
        for (kind, amount) in [("major_positive", 20), ("minor_positive", 25)] {
            assert!(gossips.contains(&Value::Compound(Compound::from([
                ("Target".into(), target.clone()),
                ("Type".into(), Value::String(kind.into())),
                ("Value".into(), Value::Int(amount)),
            ]))));
        }
    }

    #[test]
    fn seed_only_farmer_grows_but_cannot_harvest() {
        let mut farmer = saved(Kind::Farmer);
        farmer.villagers = std::array::from_fn(|_| None);
        farmer.seed = Some("minecraft:wheat_seeds".into());
        farmer.crop_age = 0;
        farmer.last_tick = 0;
        let now = (1..1000)
            .find(|now| random_seed(POS, *now).is_multiple_of(10))
            .unwrap();
        assert!(farmer.tick(POS, now, None, &TestHarvest, |_| false));
        assert_eq!(farmer.crop_age, 1);
        farmer.crop_age = 7;
        farmer.last_tick = 0;
        assert!(!farmer.tick(POS, now, None, &TestHarvest, |_| false));
        assert!(farmer.output.iter().all(Option::is_none));
    }

    #[test]
    fn farmer_ages_resident_past_adulthood_even_without_seed() {
        let mut farmer = saved(Kind::Farmer);
        assert!(set_age(farmer.villagers[0].as_mut().unwrap(), -5));
        assert!(farmer.seed.is_none());
        assert!(farmer.tick(POS, 100, None, &TestHarvest, |_| false));
        assert_eq!(age(farmer.villagers[0].as_deref().unwrap()), Some(15));
        let mut farmer = Machine::read(Kind::Farmer, &farmer.write(POS).unwrap()).unwrap();
        assert!(farmer.tick(POS, 120, None, &TestHarvest, |_| false));
        let resident = capsule::decode_item(&farmer.extract(true).unwrap()).unwrap();
        assert_eq!(age(&resident), Some(35));
    }

    #[test]
    fn farmer_removes_seed_before_resident_and_keeps_harvest() {
        let mut farmer = saved(Kind::Farmer);
        let resident = farmer.villagers[0].clone();
        farmer.seed = Some("minecraft:wheat_seeds".into());
        farmer.crop_age = 7;
        farmer.output[0] = make_stack("minecraft:wheat", 3);
        let output = farmer.output.clone();

        let seed = farmer.extract(true).unwrap();
        assert_eq!(stack_id(&seed).as_deref(), Some("minecraft:wheat_seeds"));
        assert_eq!(stack_count(&seed), Some(1));
        assert_eq!(farmer.villagers[0], resident);
        assert!(farmer.seed.is_none());
        assert_eq!(farmer.crop_age, 0);
        assert_eq!(farmer.output, output);

        let capsule_item = farmer.extract(true).unwrap();
        assert_same_nbt(
            &capsule::decode_item(&capsule_item).unwrap(),
            resident.as_deref().unwrap(),
        );
        assert!(farmer.villagers[0].is_none());
        assert_eq!(farmer.output, output);
    }

    #[test]
    fn farmer_assigns_profession_for_nonpositive_xp_except_nitwits() {
        for (xp, profession, expected, keeps_offers) in [
            (-1, "minecraft:librarian", "minecraft:farmer", false),
            (0, "minecraft:librarian", "minecraft:farmer", false),
            (1, "minecraft:librarian", "minecraft:librarian", true),
            (-1, "minecraft:nitwit", "minecraft:nitwit", true),
            (0, "minecraft:farmer", "minecraft:farmer", true),
        ] {
            let mut villager: Compound = fastnbt::from_bytes(&offered_villager()).unwrap();
            villager.insert("Xp".into(), Value::Int(xp));
            let Some(Value::Compound(data)) = villager.get_mut("VillagerData") else {
                panic!("missing villager data");
            };
            data.insert("profession".into(), Value::String(profession.into()));
            let item = capsule::encode_item(&fastnbt::to_bytes(&villager).unwrap()).unwrap();
            let mut farmer = Machine::empty(Kind::Farmer);
            assert_eq!(farmer.receive(&item, 1), 1);
            let fields: Compound =
                fastnbt::from_bytes(farmer.villagers[0].as_deref().unwrap()).unwrap();
            let Some(Value::Compound(data)) = fields.get("VillagerData") else {
                panic!("missing villager data");
            };
            assert_eq!(
                data.get("profession"),
                Some(&Value::String(expected.into()))
            );
            assert_eq!(fields.contains_key("Offers"), keeps_offers);
        }
    }

    #[test]
    fn custom_seed_age_and_loot_survive_station_save() {
        let mut farmer = Machine::empty(Kind::Farmer);
        let mut villager: Compound = fastnbt::from_bytes(&capsule::tests::sample()).unwrap();
        villager.insert("Age".into(), Value::Int(0));
        villager.insert("Xp".into(), Value::Int(0));
        let mut villager = fastnbt::to_bytes(&villager).unwrap();
        convert_farmer(&mut villager);
        assert!(farmer_profession(&villager));
        farmer.villagers[0] = Some(villager);
        let seed = make_stack("test:seed", 1).unwrap();
        let settings = crate::config::Settings {
            crop_blacklist: vec!["test:blocked".into(), "#test:invalid".into()],
            ..Default::default()
        };
        let allowed_crop = |id: &str| {
            valid_crop(
                id,
                &settings,
                |tag, item| match tag {
                    "minecraft:villager_plantable_seeds" => item != "test:untagged",
                    "test:invalid" => item == "test:tagged_blocked",
                    _ => false,
                },
                |item| item != "test:not_a_block",
            )
        };
        let before = farmer.write(POS).unwrap();
        for rejected in [
            "test:blocked",
            "test:tagged_blocked",
            "test:untagged",
            "test:not_a_block",
        ] {
            assert_eq!(
                farmer.receive_with_seed(&make_stack(rejected, 1).unwrap(), 64, allowed_crop, None),
                0
            );
            assert_same_nbt(&farmer.write(POS).unwrap(), &before);
        }
        assert_eq!(farmer.receive_with_seed(&seed, 64, allowed_crop, None), 1);
        farmer.crop_age = 12;
        let mut farmer = Machine::read(Kind::Farmer, &farmer.write(POS).unwrap()).unwrap();
        let now = (1..1000)
            .find(|now| random_seed(POS, *now).is_multiple_of(10))
            .unwrap();
        farmer.farm(POS, now, &TestHarvest);
        assert_eq!(farmer.crop_age, 0);
        assert_eq!(
            stack_id(farmer.output[0].as_deref().unwrap()).as_deref(),
            Some("minecraft:diamond")
        );
    }

    #[test]
    fn iron_farm_sneak_use_prioritizes_resident_over_held_item() {
        let mut iron = saved(Kind::IronFarm);
        iron.progress = 100;
        iron.output[0] = make_stack("minecraft:iron_ingot", 4);
        assert!(!iron.iron_resident_requested(false));
        assert!(iron.iron_resident_requested(true));
        let resident = iron.extract(true).unwrap();
        assert_eq!(stack_id(&resident).as_deref(), Some(capsule::ITEM));
        assert_eq!(iron.progress, 100);
        assert_eq!(stack_count(iron.output[0].as_deref().unwrap()), Some(4));
        assert!(!iron.iron_resident_requested(true));
    }

    #[test]
    fn iron_farm_preserves_age_after_crossing_adulthood_and_reload() {
        let mut iron = saved(Kind::IronFarm);
        assert!(set_age(iron.villagers[0].as_mut().unwrap(), -5));
        assert!(iron.tick(POS, 100, None, &TestHarvest, |_| false));
        assert_eq!(age(iron.villagers[0].as_deref().unwrap()), Some(15));
        let mut iron = Machine::read(Kind::IronFarm, &iron.write(POS).unwrap()).unwrap();
        assert!(iron.tick(POS, 120, None, &TestHarvest, |_| false));
        let resident = capsule::decode_item(&iron.extract(true).unwrap()).unwrap();
        assert_eq!(age(&resident), Some(35));
    }

    #[test]
    fn iron_farm_pauses_cycle_without_a_resident_and_resumes_after_reload() {
        let mut iron = saved(Kind::IronFarm);
        iron.progress = IRON_TIME - 20;
        let resident = iron.extract(true).unwrap();
        assert_eq!(iron.progress, IRON_TIME - 20);
        assert!(!iron.tick(POS, 10_000, None, &TestHarvest, |_| false));
        let mut iron = Machine::read(Kind::IronFarm, &iron.write(POS).unwrap()).unwrap();
        assert_eq!(iron.receive_at(&resident, 1, Some(10_000)), 1);
        assert_eq!(iron.progress, IRON_TIME - 20);
        assert!(iron.tick(POS, 10_020, None, &TestHarvest, |_| false));
        assert_eq!(iron.progress, 0);
        assert!(
            iron.output
                .iter()
                .flatten()
                .any(|item| { stack_id(item).as_deref() == Some("minecraft:iron_ingot") })
        );
    }

    #[test]
    fn iron_farm_reinsertion_excludes_vacant_ticks_from_cycle_and_age() {
        let mut iron = saved(Kind::IronFarm);
        iron.progress = IRON_TIME - 10;
        iron.last_tick = 100;
        iron.output[0] = make_stack("minecraft:iron_ingot", 4);
        let mut iron = Machine::read(Kind::IronFarm, &iron.write(POS).unwrap()).unwrap();
        let resident = iron.extract(true).unwrap();
        let resident_age = age(&capsule::decode_item(&resident).unwrap()).unwrap();
        assert!(!iron.tick(POS, 120, None, &TestHarvest, |_| false));
        let mut iron = Machine::read(Kind::IronFarm, &iron.write(POS).unwrap()).unwrap();

        // Admission is one tick before the next scheduled callback.
        assert_eq!(iron.receive_at(&resident, 1, Some(139)), 1);
        assert_eq!(iron.progress, IRON_TIME - 10);
        assert_eq!(iron.receive_at(&resident, 1, Some(140)), 0);
        let mut iron = Machine::read(Kind::IronFarm, &iron.write(POS).unwrap()).unwrap();
        assert!(iron.tick(POS, 140, None, &TestHarvest, |_| false));
        assert_eq!(iron.progress, IRON_TIME - 9);
        assert_eq!(
            age(iron.villagers[0].as_deref().unwrap()),
            Some(resident_age + 1)
        );
        assert_eq!(stack_count(iron.output[0].as_deref().unwrap()), Some(4));

        assert!(iron.tick(POS, 160, None, &TestHarvest, |_| false));
        assert_eq!(iron.progress, 11);
        assert_eq!(
            age(iron.villagers[0].as_deref().unwrap()),
            Some(resident_age + 21)
        );
        assert_eq!(stack_count(iron.output[0].as_deref().unwrap()), Some(8));
    }

    #[test]
    fn iron_farm_keeps_ticks_after_an_unaligned_completion_across_reload() {
        let mut iron = saved(Kind::IronFarm);
        iron.progress = IRON_TIME - 10;
        iron.output = std::array::from_fn(|_| make_stack("minecraft:stone", 64));
        iron.output[0] = make_stack("minecraft:iron_ingot", 63);
        let mut iron = Machine::read(Kind::IronFarm, &iron.write(POS).unwrap()).unwrap();
        iron.iron(POS, 4799, 9, &TestHarvest);
        assert_eq!(iron.progress, IRON_TIME - 1);
        assert_eq!(stack_count(iron.output[0].as_deref().unwrap()), Some(63));

        // Only one ingot fits; the remainder is lost, as in the Java farm.
        iron.iron(POS, 4810, 11, &TestHarvest);
        assert_eq!(iron.progress, 10);
        assert_eq!(stack_count(iron.output[0].as_deref().unwrap()), Some(64));
        let mut iron = Machine::read(Kind::IronFarm, &iron.write(POS).unwrap()).unwrap();
        iron.output[0] = None;
        iron.iron(POS, 4830, 20, &TestHarvest);
        assert_eq!(iron.progress, 30);
        assert!(iron.output[0].is_none());
    }

    #[test]
    fn iron_farm_and_farmer_discard_overflow_and_reset_cycles() {
        let mut iron = saved(Kind::IronFarm);
        if let Some(villager) = iron.villagers[0].as_mut() {
            let _ = advance_age(villager, 2400);
        }
        iron.progress = IRON_TIME - 20;
        iron.output = std::array::from_fn(|_| make_stack("minecraft:stone", 64));
        iron.iron(POS, 4800, 20, &TestHarvest);
        assert_eq!(iron.progress, 0);
        assert!(
            iron.output
                .iter()
                .flatten()
                .all(|item| stack_count(item) == Some(64))
        );
        iron.output[0] = None;
        iron.output[1] = None;
        iron.iron(POS, 4820, 20, &TestHarvest);
        assert_eq!(iron.progress, 20);
        assert!(iron.output[0].is_none());
        iron.progress = IRON_TIME - 20;
        iron.iron(POS, 4840, 20, &TestHarvest);
        assert_eq!(iron.progress, 0);
        assert!(
            iron.output
                .iter()
                .flatten()
                .any(|item| stack_id(item).as_deref() == Some("minecraft:iron_ingot"))
        );
        let mut farmer = saved(Kind::Farmer);
        let mut root: Compound =
            fastnbt::from_bytes(farmer.villagers[0].as_deref().unwrap()).unwrap();
        root.insert("Xp".into(), Value::Int(0));
        root.insert("Age".into(), Value::Int(0));
        if let Some(Value::Compound(data)) = root.get_mut("VillagerData") {
            data.insert("profession".into(), Value::String("minecraft:none".into()));
        }
        let mut villager = fastnbt::to_bytes(&root).unwrap();
        convert_farmer(&mut villager);
        assert!(farmer_profession(&villager));
        farmer.villagers[0] = Some(villager);
        farmer.seed = Some("minecraft:wheat_seeds".into());
        farmer.crop_age = 7;
        farmer.output = std::array::from_fn(|_| make_stack("minecraft:stone", 64));
        let now = (0..1000)
            .find(|now| random_seed(POS, *now).is_multiple_of(10))
            .unwrap();
        farmer.farm(POS, now, &TestHarvest);
        assert_eq!(farmer.crop_age, 0);
        assert!(
            farmer.output.iter().all(
                |slot| stack_id(slot.as_deref().unwrap()).as_deref() == Some("minecraft:stone")
            )
        );
        let mut farmer = Machine::read(Kind::Farmer, &farmer.write(POS).unwrap()).unwrap();
        farmer.output[0] = make_stack("minecraft:wheat", 63);
        farmer.farm(POS, now, &TestHarvest);
        assert_eq!(farmer.crop_age, 1);
        assert_eq!(stack_count(farmer.output[0].as_deref().unwrap()), Some(63));
        farmer.crop_age = 7;
        farmer.farm(POS, now, &TestHarvest);
        assert_eq!(farmer.crop_age, 0);
        assert_eq!(
            stack_id(farmer.output[0].as_deref().unwrap()).as_deref(),
            Some("minecraft:wheat")
        );
        assert_eq!(stack_count(farmer.output[0].as_deref().unwrap()), Some(64));
        assert_eq!(
            stack_id(farmer.output[1].as_deref().unwrap()).as_deref(),
            Some("minecraft:stone")
        );
    }

    #[test]
    fn manual_trader_restocks_only_after_the_saved_deadline() {
        let mut trader = Machine::empty(Kind::Trader);
        trader.villagers[0] = Some(offered_villager());
        trader.workstation = Some("minecraft:lectern".into());
        trader.progress = 1200;
        let payment = make_stack("minecraft:emerald", 8).unwrap();
        assert_eq!(trader.receive(&payment, 64), 8);
        assert_eq!(
            trader
                .trade_once_with_limits(|_| Some(64), None, None, None)
                .unwrap()
                .uses,
            1
        );
        let mut trader = Machine::read(Kind::Trader, &trader.write(POS).unwrap()).unwrap();
        let before = trader.write(POS).unwrap();
        assert!(!trader.tick(POS, 1200, None, &TestHarvest, |_| false));
        assert_same_nbt(&before, &trader.write(POS).unwrap());
        assert!(trader.tick(POS, 1220, None, &TestHarvest, |_| false));
        assert!(trader.progress > 1220);
        assert_eq!(
            trader
                .trade_once_with_limits(|_| Some(64), None, None, None)
                .unwrap()
                .uses,
            1
        );
    }

    #[test]
    fn trader_selected_offer_survives_restart_and_outputs_are_one_shot() {
        let mut trader = Machine::empty(Kind::Trader);
        let capsule = capsule::encode_item(&offered_villager()).unwrap();
        assert_eq!(trader.receive(&capsule, 1), 1);
        assert_eq!(trader.offer_count(), 2);
        assert_eq!(
            trader.receive(&make_stack("minecraft:lectern", 1).unwrap(), 64),
            1
        );
        trader.selected = 1;
        assert_eq!(
            trader.receive(&make_stack("minecraft:diamond", 1).unwrap(), 64),
            1
        );
        let original = trader.write(POS).unwrap();
        let mut reloaded = Machine::read(Kind::Trader, &original).unwrap();
        let trade = reloaded
            .trade_once_with_limits(|_| Some(64), None, None, None)
            .unwrap();
        assert_eq!(trade.index, 1);
        assert_eq!(trade.xp, 7);
        assert!(reloaded.input.iter().all(Option::is_none));
        let after = Machine::read(Kind::Trader, &reloaded.write(POS).unwrap()).unwrap();
        let result = after.output[0].as_deref().unwrap();
        assert_eq!(stack_id(result).as_deref(), Some("minecraft:iron_ingot"));
        assert_eq!(stack_count(result), Some(2));
        let nbt: Compound = fastnbt::from_bytes(after.villagers[0].as_deref().unwrap()).unwrap();
        assert_eq!(nbt.get("Xp"), Some(&Value::Int(151)));
        let mut single_use = after.clone();
        let result = single_use.extract(false).unwrap();
        assert_eq!(stack_count(&result), Some(2));
        assert!(single_use.extract(false).is_none());
        assert!(
            !single_use
                .drops()
                .iter()
                .any(|item| stack_id(item).as_deref() == Some("minecraft:iron_ingot"))
        );
    }

    #[test]
    fn traders_return_workstation_before_stored_trade_items() {
        let mut manual = saved(Kind::Trader);
        let mut automatic =
            crate::station::Station::read(&fastnbt::to_bytes(&Compound::new()).unwrap()).unwrap();
        automatic.machine.villager = capsule::tests::sample();
        let cost = make_stack("minecraft:emerald", 4).unwrap();
        let result = make_stack("minecraft:bread", 2).unwrap();
        manual.workstation = Some("minecraft:lectern".into());
        automatic.workstation = manual.workstation.clone();
        manual.input[0] = Some(cost.clone());
        automatic.machine.input[0] = Some(cost.clone());
        manual.output[0] = Some(result.clone());
        automatic.machine.output[0] = Some(result.clone());

        for item in [manual.extract(true), automatic.extract(true)] {
            assert!(capsule::decode_item(&item.unwrap()).is_ok());
        }
        for item in [manual.extract(true), automatic.extract(true)] {
            assert_eq!(
                stack_id(&item.unwrap()).as_deref(),
                Some("minecraft:lectern")
            );
        }
        assert!(manual.workstation.is_none());
        assert!(automatic.workstation.is_none());
        assert_eq!(manual.input[0].as_ref(), Some(&cost));
        assert_eq!(automatic.machine.input[0].as_ref(), Some(&cost));
        assert_eq!(manual.output[0].as_ref(), Some(&result));
        assert_eq!(automatic.machine.output[0].as_ref(), Some(&result));
        for item in [manual.extract(true), automatic.extract(true)] {
            assert_eq!(item, Some(cost.clone()));
        }
        for item in [manual.extract(false), automatic.extract(false)] {
            assert_eq!(item, Some(result.clone()));
        }
    }

    #[test]
    fn breeder_extracts_second_parent_before_first() {
        let first = capsule::tests::sample();
        let mut second: Compound = fastnbt::from_bytes(&first).unwrap();
        second.insert(
            "UUID".into(),
            Value::IntArray(IntArray::new(vec![9, 8, 7, 6])),
        );
        let second = fastnbt::to_bytes(&second).unwrap();
        let mut machine = Machine::empty(Kind::Breeder);
        assert_eq!(
            machine.receive(&capsule::encode_item(&first).unwrap(), 1),
            1
        );
        assert_eq!(
            machine.receive(&capsule::encode_item(&second).unwrap(), 1),
            1
        );

        let removed = capsule::decode_item(&machine.extract(true).unwrap()).unwrap();
        assert_eq!(
            capsule::validate_mob(&removed).unwrap(),
            capsule::validate_mob(&second).unwrap()
        );
        assert!(machine.villagers[0].is_some());
        assert!(machine.villagers[1].is_none());
        let removed = capsule::decode_item(&machine.extract(true).unwrap()).unwrap();
        assert_eq!(
            capsule::validate_mob(&removed).unwrap(),
            capsule::validate_mob(&first).unwrap()
        );
        assert!(machine.villagers.iter().all(Option::is_none));
    }

    #[test]
    fn duplicate_villager_uuid_cannot_be_queued_or_installed_twice() {
        let original = capsule::encode_item(&capsule::tests::sample()).unwrap();

        let mut breeder = Machine::empty(Kind::Breeder);
        assert_eq!(breeder.receive(&original, 1), 1);
        assert_eq!(breeder.receive(&original, 1), 0);
        assert_eq!(breeder.villagers.iter().flatten().count(), 1);

        let mut incubator = Machine::empty(Kind::Incubator);
        assert_eq!(incubator.receive(&original, 1), 1);
        assert_eq!(incubator.receive(&original, 1), 0);
        assert_eq!(incubator.input.iter().flatten().count(), 1);

        let mut different: Compound = fastnbt::from_bytes(&capsule::tests::sample()).unwrap();
        different.insert(
            "UUID".into(),
            Value::IntArray(IntArray::new(vec![9, 8, 7, 6])),
        );
        let different = capsule::encode_item(&fastnbt::to_bytes(&different).unwrap()).unwrap();
        assert_eq!(incubator.receive(&different, 1), 1);
        assert_eq!(incubator.input.iter().flatten().count(), 2);

        // A malformed persisted record must not reopen two copies of one
        // UUID via the resident, input, or output paths after a restart.
        incubator.output[0] = Some(original.clone());
        assert!(Machine::read(Kind::Incubator, &incubator.write(POS).unwrap()).is_none());
        incubator.output[0] = None;
        incubator.villagers[0] = Some(capsule::tests::sample());
        assert!(Machine::read(Kind::Incubator, &incubator.write(POS).unwrap()).is_none());
    }

    #[test]
    fn incoming_item_count_must_respect_the_registry_stack_limit() {
        let mut viewer = Machine::empty(Kind::InventoryViewer);
        viewer.villagers[0] = Some(capsule::tests::sample());
        let overstacked_sword = make_stack("minecraft:diamond_sword", 2).unwrap();
        let before = viewer.clone();
        assert_eq!(viewer.receive(&overstacked_sword, 1), 0);
        assert_eq!(viewer.input, before.input);
        assert_eq!(viewer.villagers, before.villagers);
    }

    #[test]
    fn full_commodity_input_rechecks_capacity_after_a_player_deposit() {
        for (kind, id) in [
            (Kind::Breeder, "minecraft:bread"),
            (Kind::Converter, "minecraft:golden_apple"),
            (Kind::Trader, "minecraft:emerald"),
        ] {
            let mut machine = Machine::empty(kind);
            let full = make_stack(id, 64).unwrap();
            let nearly_full = make_stack(id, 63).unwrap();
            let offered = make_stack(id, 3).unwrap();
            for _ in 0..3 {
                assert_eq!(machine.receive(&full, 64), 64);
            }
            assert_eq!(machine.receive(&nearly_full, 64), 63);
            let mut simulated = machine.clone();
            assert_eq!(simulated.receive(&offered, 64), 1);
            assert_eq!(machine.receive(&offered, 64), 1);
            let mut machine = Machine::read(kind, &machine.write(POS).unwrap()).unwrap();
            let before = machine.input.clone();
            assert_eq!(machine.receive(&offered, 64), 0);
            assert_eq!(machine.receive_automation(&offered, 64), 0);
            assert_eq!(machine.input, before);
            assert_same_nbt(&machine.extract(true).unwrap(), &full);
            if kind == Kind::Trader {
                assert_eq!(machine.receive(&offered, 64), 3);
            } else {
                assert_eq!(machine.receive_automation(&offered, 64), 3);
            }
            assert_same_nbt(machine.input[0].as_deref().unwrap(), &offered);
            for slot in &machine.input[1..] {
                assert_same_nbt(slot.as_deref().unwrap(), &full);
            }
        }
    }

    #[test]
    fn automation_obeys_source_input_roles_and_viewer_excludes_armor() {
        let capsule = capsule::encode_item(&capsule::tests::sample()).unwrap();
        let bread = make_stack("minecraft:bread", 1).unwrap();
        let helmet = make_stack("minecraft:iron_helmet", 1).unwrap();
        for kind in [Kind::Trader, Kind::Farmer, Kind::IronFarm] {
            let mut machine = Machine::empty(kind);
            assert_eq!(machine.receive_automation(&capsule, 1), 0);
            assert_eq!(machine.receive_automation(&bread, 64), 0);
        }
        let mut farmer = Machine::empty(Kind::Farmer);
        let seed = make_stack("minecraft:wheat_seeds", 1).unwrap();
        assert_eq!(farmer.receive_automation(&seed, 64), 0);
        assert_eq!(
            farmer.receive_with_seed(&seed, 64, |id| id == "minecraft:wheat_seeds", None),
            1
        );

        let mut breeder = Machine::empty(Kind::Breeder);
        assert_eq!(breeder.receive_automation(&capsule, 1), 0);
        assert_eq!(breeder.receive_automation(&bread, 64), 1);
        for kind in [Kind::Incubator, Kind::Converter] {
            let mut machine = Machine::empty(kind);
            assert_eq!(machine.receive_automation(&capsule, 1), 1);
            assert_eq!(machine.receive_automation(&bread, 64), 0);
        }

        let mut viewer = Machine::empty(Kind::InventoryViewer);
        assert_eq!(viewer.receive_automation(&capsule, 1), 0);
        assert_eq!(viewer.receive(&capsule, 1), 1);
        assert_eq!(viewer.receive_automation(&helmet, 1), 1);
        let screen = viewer_preview(viewer.villagers[0].as_deref().unwrap()).unwrap();
        assert_eq!(
            stack_id(screen[0].as_deref().unwrap()).as_deref(),
            Some("minecraft:iron_helmet")
        );
        assert!(screen[11].is_none());
        let peek = viewer.take_automation(0, None).unwrap();
        assert!(viewer.take_automation(8, None).is_none());
        assert!(viewer.take_automation(0, Some(&peek)).is_some());
        assert!(viewer.take_automation(0, None).is_none());
    }

    #[test]
    fn hopper_peek_is_read_only_commit_matches_semantic_stack_and_withdraws_one() {
        let mut farmer = Machine::empty(Kind::Farmer);
        farmer.output[0] = make_stack("minecraft:wheat", 3);
        let before = farmer.output.clone();
        let peek = farmer.take_automation(0, None).unwrap();
        assert_eq!(stack_count(&peek), Some(1));
        assert_eq!(farmer.output, before);
        let mut expected: Compound = fastnbt::from_bytes(&peek).unwrap();
        // Native host re-encodes a bare generated stack with this empty map.
        expected.insert("components".into(), Value::Compound(Compound::new()));
        let expected = fastnbt::to_bytes(&expected).unwrap();
        assert!(
            farmer
                .take_automation(0, Some(&make_stack("minecraft:carrot", 1).unwrap()))
                .is_none()
        );
        assert!(
            farmer
                .take_automation(0, Some(&make_stack("minecraft:wheat", 2).unwrap()))
                .is_none()
        );
        assert_eq!(farmer.output, before);
        assert!(farmer.take_automation(0, Some(&expected)).is_some());
        let mut farmer = Machine::read(Kind::Farmer, &farmer.write(POS).unwrap()).unwrap();
        assert_eq!(stack_count(farmer.output[0].as_deref().unwrap()), Some(2));
        assert!(farmer.take_automation(0, Some(&expected)).is_some());
        assert!(farmer.take_automation(0, Some(&expected)).is_some());
        assert!(farmer.take_automation(0, Some(&expected)).is_none());

        let mut incubator = Machine::empty(Kind::Incubator);
        let villager = capsule::tests::sample();
        incubator.output[0] = Some(capsule::encode_item(&villager).unwrap());
        let peek = incubator.take_automation(0, None).unwrap();
        let taken = incubator.take_automation(0, Some(&peek)).unwrap();
        assert_eq!(capsule::decode_item(&taken).unwrap(), villager);
        assert!(incubator.take_automation(0, Some(&peek)).is_none());
    }

    #[test]
    fn producer_hopper_stale_peek_cannot_take_a_replacement_output() {
        let first_mob = capsule::tests::sample();
        let mut second_mob: Compound = fastnbt::from_bytes(&first_mob).unwrap();
        second_mob.insert(
            "UUID".into(),
            Value::IntArray(IntArray::new(vec![5, 6, 7, 8])),
        );
        let second_mob = fastnbt::to_bytes(&second_mob).unwrap();
        let marked = |id, marker| {
            let mut item: Compound = fastnbt::from_bytes(&make_stack(id, 3).unwrap()).unwrap();
            item.insert(
                "components".into(),
                Value::Compound(Compound::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(Compound::from([("Marker".into(), Value::Int(marker))])),
                )])),
            );
            fastnbt::to_bytes(&item).unwrap()
        };
        for kind in [
            Kind::Breeder,
            Kind::Incubator,
            Kind::Converter,
            Kind::Farmer,
            Kind::IronFarm,
        ] {
            let (first, second, count) = match kind {
                Kind::Farmer => (
                    marked("minecraft:wheat", 1),
                    marked("minecraft:wheat", 2),
                    3,
                ),
                Kind::IronFarm => (
                    marked("minecraft:iron_ingot", 1),
                    marked("minecraft:iron_ingot", 2),
                    3,
                ),
                _ => (
                    capsule::encode_item(&first_mob).unwrap(),
                    capsule::encode_item(&second_mob).unwrap(),
                    1,
                ),
            };
            let mut machine = Machine::empty(kind);
            machine.output[0] = Some(first.clone());
            let stale = machine.take_automation(0, None).unwrap();
            assert_same_nbt(&machine.extract(false).unwrap(), &first);
            assert!(machine.take_automation(0, Some(&stale)).is_none());
            // A newly produced result occupies the now-free slot. The old
            // hopper observation must not consume its different components.
            machine.output[0] = Some(second.clone());
            let mut machine = Machine::read(kind, &machine.write(POS).unwrap()).unwrap();
            assert!(machine.take_automation(0, Some(&stale)).is_none());
            assert_same_nbt(machine.output[0].as_deref().unwrap(), &second);
            let next = machine.take_automation(0, None).unwrap();
            let moved = machine.take_automation(0, Some(&next)).unwrap();
            assert_same_nbt(&moved, &with_count(&second, 1).unwrap());
            let dropped = machine.drops();
            if count == 1 {
                assert!(dropped.is_empty());
                assert_eq!(
                    capsule::validate_mob(&capsule::decode_item(&moved).unwrap()).unwrap(),
                    [5, 6, 7, 8]
                );
            } else {
                assert_eq!(dropped.len(), 1);
                assert_same_nbt(&dropped[0], &with_count(&second, count - 1).unwrap());
            }
        }
    }

    #[test]
    fn inventory_viewer_accepts_registry_confirmed_ninety_nine_stacks() {
        let mut viewer = Machine::empty(Kind::InventoryViewer);
        viewer.villagers[0] = Some(capsule::tests::sample());
        let stack = make_stack("modded:bulk_ingot", 99).unwrap();
        assert_eq!(viewer.receive(&stack, 99), 99);
        let villager =
            fastnbt::from_bytes::<Compound>(viewer.villagers[0].as_deref().unwrap()).unwrap();
        let Value::List(inventory) = villager.get("Inventory").unwrap() else {
            return;
        };
        assert!(inventory.iter().any(|entry| {
            matches!(entry, Value::Compound(fields)
                if fields.get("id") == Some(&Value::String("modded:bulk_ingot".into()))
                    && fields.get("count") == Some(&Value::Int(99)))
        }));
    }

    #[test]
    fn inventory_viewer_previews_captured_equipment_before_any_transfer() {
        let mut villager: Compound = fastnbt::from_bytes(&capsule::tests::sample()).unwrap();
        let helmet = make_stack("minecraft:iron_helmet", 1).unwrap();
        let legacy_helmet = make_stack("minecraft:diamond_helmet", 1).unwrap();
        villager.insert(
            "equipment".into(),
            Value::Compound(Compound::from([(
                "head".into(),
                Value::Compound(fastnbt::from_bytes(&helmet).unwrap()),
            )])),
        );
        villager.insert(
            "ArmorItems".into(),
            Value::List(vec![
                Value::Compound(Compound::new()),
                Value::Compound(Compound::new()),
                Value::Compound(Compound::new()),
                Value::Compound(fastnbt::from_bytes(&legacy_helmet).unwrap()),
            ]),
        );
        let snapshot = fastnbt::to_bytes(&villager).unwrap();
        let mut viewer = Machine::empty(Kind::InventoryViewer);
        assert_eq!(
            viewer.receive(&capsule::encode_item(&snapshot).unwrap(), 1),
            1
        );
        let checkpoint = viewer.write(POS).unwrap();
        let restored = Machine::read(Kind::InventoryViewer, &checkpoint).unwrap();
        let screen = viewer_preview(restored.villagers[0].as_deref().unwrap()).unwrap();
        assert_eq!(
            stack_id(screen[11].as_deref().unwrap()).as_deref(),
            Some("minecraft:iron_helmet")
        );
        assert_eq!(stack_count(screen[11].as_deref().unwrap()), Some(1));
    }

    #[test]
    fn inventory_viewer_preserves_villager_inventory_armor_and_uuid_after_restart() {
        let mut villager: Compound = fastnbt::from_bytes(&capsule::tests::sample()).unwrap();
        villager.insert(
            "Inventory".into(),
            Value::List(vec![
                Value::Compound(
                    fastnbt::from_bytes(&make_stack("minecraft:diamond", 7).unwrap()).unwrap(),
                ),
                Value::Compound(
                    fastnbt::from_bytes(&make_stack("minecraft:carrot", 2).unwrap()).unwrap(),
                ),
            ]),
        );
        let held_item = Value::Compound(
            fastnbt::from_bytes(&make_stack("minecraft:stick", 1).unwrap()).unwrap(),
        );
        villager.insert(
            "equipment".into(),
            Value::Compound(Compound::from([("mainhand".into(), held_item.clone())])),
        );
        let original = fastnbt::to_bytes(&villager).unwrap();
        let mut viewer = Machine::empty(Kind::InventoryViewer);
        assert_eq!(
            viewer.receive(&capsule::encode_item(&original).unwrap(), 1),
            1
        );
        assert_eq!(
            viewer.receive(&make_stack("minecraft:bread", 3).unwrap(), 64),
            3
        );
        assert_eq!(
            viewer.receive(&make_stack("minecraft:diamond_helmet", 1).unwrap(), 1),
            1
        );
        let stored = viewer.villagers[0].as_deref().unwrap();
        let screen = viewer_preview(stored).unwrap();
        assert_eq!(screen.len(), 18);
        assert_eq!(
            stack_id(screen[0].as_deref().unwrap()).as_deref(),
            Some("minecraft:diamond")
        );
        assert_eq!(stack_count(screen[1].as_deref().unwrap()), Some(2));
        assert_eq!(
            stack_id(screen[2].as_deref().unwrap()).as_deref(),
            Some("minecraft:bread")
        );
        assert_eq!(
            stack_id(screen[11].as_deref().unwrap()).as_deref(),
            Some("minecraft:diamond_helmet")
        );
        let checkpoint = viewer.write(POS).unwrap();
        let mut loaded = Machine::read(Kind::InventoryViewer, &checkpoint).unwrap();
        let bread = viewer_take(loaded.villagers[0].as_mut().unwrap(), 2, false).unwrap();
        assert_eq!(stack_count(&bread), Some(3));
        assert!(viewer_take(loaded.villagers[0].as_mut().unwrap(), 7, false).is_none());
        let helmet = viewer_take(loaded.villagers[0].as_mut().unwrap(), 11, false).unwrap();
        assert_eq!(
            stack_id(&helmet).as_deref(),
            Some("minecraft:diamond_helmet")
        );
        let restored = capsule::decode_item(&loaded.extract(true).unwrap()).unwrap();
        assert_eq!(
            capsule::validate_mob(&original),
            capsule::validate_mob(&restored)
        );
        let restored_slots = viewer_preview(&restored).unwrap();
        assert_eq!(stack_count(restored_slots[0].as_deref().unwrap()), Some(7));
        assert_eq!(stack_count(restored_slots[1].as_deref().unwrap()), Some(2));
        assert!(restored_slots[2].is_none());
        assert!(restored_slots[11].is_none());
        let data: Compound = fastnbt::from_bytes(&restored).unwrap();
        assert_eq!(
            data.get("equipment"),
            Some(&Value::Compound(Compound::from([(
                "mainhand".into(),
                held_item,
            )])))
        );
    }

    #[test]
    fn inventory_viewer_rejects_invalid_slot_or_cursed_armor_extraction() {
        let mut villager: Compound = fastnbt::from_bytes(&capsule::tests::sample()).unwrap();
        let mut cursed: Compound =
            fastnbt::from_bytes(&make_stack("minecraft:diamond_helmet", 1).unwrap()).unwrap();
        cursed.insert(
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:enchantments".into(),
                Value::Compound(Compound::from([(
                    "levels".into(),
                    Value::Compound(Compound::from([(
                        "minecraft:binding_curse".into(),
                        Value::Int(1),
                    )])),
                )])),
            )])),
        );
        let cursed_bytes = fastnbt::to_bytes(&cursed).unwrap();
        assert!(binding_curse(&cursed_bytes));
        // Pumpkin serializes the enchantment levels directly in 26.3.
        cursed.insert(
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:enchantments".into(),
                Value::Compound(Compound::from([(
                    "minecraft:binding_curse".into(),
                    Value::Int(1),
                )])),
            )])),
        );
        let cursed_bytes = fastnbt::to_bytes(&cursed).unwrap();
        villager.insert(
            "ArmorItems".into(),
            Value::List(vec![
                Value::Compound(Compound::new()),
                Value::Compound(Compound::new()),
                Value::Compound(Compound::new()),
                Value::Compound(cursed),
            ]),
        );
        let mut mob = fastnbt::to_bytes(&villager).unwrap();
        let before = mob.clone();
        assert!(viewer_take(&mut mob, 11, false).is_none());
        assert_eq!(mob, before);
        assert!(binding_curse(&cursed_bytes));
        let mut creative = mob.clone();
        assert!(viewer_take(&mut creative, 11, true).is_some());
        assert!(viewer_preview(&creative).unwrap()[11].is_none());
        villager.insert(
            "Inventory".into(),
            Value::List(vec![Value::Compound(Compound::from([
                ("Slot".into(), Value::Byte(18)),
                ("id".into(), Value::String("minecraft:stone".into())),
                ("count".into(), Value::Int(1)),
            ]))]),
        );
        let invalid = fastnbt::to_bytes(&villager).unwrap();
        assert!(viewer_preview(&invalid).is_none());
        assert_eq!(
            viewer_put(&mut mob, &make_stack("minecraft:carrot", 1).unwrap(), 64),
            1
        );
        assert_eq!(
            stack_count(viewer_items(&mob).unwrap()[0].as_deref().unwrap()),
            Some(1)
        );
    }

    #[test]
    fn viewer_hopper_peek_and_player_withdrawal_keep_fixed_slot_identity() {
        let mut viewer = saved(Kind::InventoryViewer);
        let marked = |marker| {
            let mut item: Compound =
                fastnbt::from_bytes(&make_stack("minecraft:bread", 3).unwrap()).unwrap();
            item.insert(
                "components".into(),
                Value::Compound(Compound::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(Compound::from([("Marker".into(), Value::Int(marker))])),
                )])),
            );
            fastnbt::to_bytes(&item).unwrap()
        };
        let first = marked(1);
        let second = marked(2);
        assert_eq!(viewer.receive(&first, 64), 3);
        assert_eq!(viewer.receive_automation(&second, 64), 3);
        let stale = viewer.take_automation(0, None).unwrap();
        let removed = viewer_take(viewer.villagers[0].as_mut().unwrap(), 0, false).unwrap();
        assert_same_nbt(&removed, &first);
        let mut viewer = Machine::read(Kind::InventoryViewer, &viewer.write(POS).unwrap()).unwrap();
        assert!(viewer.take_automation(0, Some(&stale)).is_none());
        let slots = viewer_items(viewer.villagers[0].as_deref().unwrap()).unwrap();
        assert!(slots[0].is_none());
        assert_same_nbt(slots[1].as_deref().unwrap(), &second);
        let peek = viewer.take_automation(1, None).unwrap();
        assert!(viewer.take_automation(1, Some(&stale)).is_none());
        assert!(viewer.take_automation(1, Some(&peek)).is_some());
        let drops = viewer.drops();
        assert_eq!(drops.len(), 1);
        let resident = capsule::decode_item(&drops[0]).unwrap();
        assert_eq!(capsule::validate_mob(&resident).unwrap(), [1, 2, 3, 4]);
        let slots = viewer_items(&resident).unwrap();
        assert!(slots[0].is_none());
        assert_same_nbt(
            slots[1].as_deref().unwrap(),
            &with_count(&second, 2).unwrap(),
        );
    }

    #[test]
    fn inventory_viewer_preserves_explicit_slot_tags_during_concurrent_storage() {
        let mut fields: Compound = fastnbt::from_bytes(&capsule::tests::sample()).unwrap();
        fields.insert(
            "Inventory".into(),
            Value::List(vec![Value::Compound(Compound::from([
                ("Slot".into(), Value::Byte(7)),
                ("id".into(), Value::String("minecraft:diamond".into())),
                ("count".into(), Value::Int(2)),
            ]))]),
        );
        let mut villager = fastnbt::to_bytes(&fields).unwrap();
        assert_eq!(
            viewer_items(&villager)
                .unwrap()
                .iter()
                .filter(|slot| slot.is_some())
                .count(),
            1
        );
        assert_eq!(
            viewer_put(
                &mut villager,
                &make_stack("minecraft:bread", 3).unwrap(),
                64
            ),
            3
        );
        let saved: Compound = fastnbt::from_bytes(&villager).unwrap();
        let Some(Value::List(items)) = saved.get("Inventory") else {
            panic!("missing inventory");
        };
        assert!(
            items
                .iter()
                .any(|item| matches!(item, Value::Compound(stack)
            if stack.get("Slot") == Some(&Value::Byte(7))
            && stack.get("id") == Some(&Value::String("minecraft:diamond".into()))))
        );
        let slots = viewer_items(&villager).unwrap();
        assert_eq!(stack_count(slots[0].as_deref().unwrap()), Some(3));
        assert_eq!(stack_count(slots[7].as_deref().unwrap()), Some(2));
    }

    #[test]
    fn viewer_slot_holes_and_external_generation_survive_reload() {
        let original = capsule::tests::sample();
        let mut slots = vec![None; 8];
        slots[5] = make_stack("minecraft:carrot", 3);
        let updated = viewer_replace(&original, &slots).unwrap();
        let restored = viewer_items(&updated).unwrap();
        assert!(restored[..5].iter().all(Option::is_none));
        assert!(same_viewer_stack(
            restored[5].as_deref(),
            slots[5].as_deref()
        ));
        let mut machine = Machine::empty(Kind::InventoryViewer);
        machine.villagers[0] = Some(updated);
        machine.invalidate_viewer();
        let machine = Machine::read(Kind::InventoryViewer, &machine.write(POS).unwrap()).unwrap();
        assert_eq!(machine.viewer_generation, 1);
        let context = ViewerContext {
            position: POS,
            incarnation: 42,
            generation: 1,
            farmer: true,
        };
        let decoded = ViewerContext::decode(&context.encode()).unwrap();
        assert_eq!(decoded.position, POS);
        assert_eq!(decoded.incarnation, 42);
        assert_eq!(decoded.generation, machine.viewer_generation);
        assert!(decoded.farmer);
        assert!(ViewerContext::decode(&context.encode()[..28]).is_none());
    }
}
