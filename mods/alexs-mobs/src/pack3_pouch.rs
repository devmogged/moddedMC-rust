//! Persistent managed inventories for kangaroos and elephants.
use crate::{MobNbt, pack3};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::MENU_ROUTE_PLAYER_FALLBACK,
    content::World,
    entities::{self, EntitiesExtension, Entity},
    equipment::{self, Slot},
    interaction::{UseMob, UseResult},
    inventory_menu::{self, Access, Action, ManagedChange, ManagedSlots, MenuKind, Validity},
    mobs, stacks, tags,
};
use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

const KIND: &str = "alexsmobs:kangaroo";
const KEY: &str = "alexsmobs:kangaroo_pouch";
const EAT_COOLDOWN: &str = "alexsmobs:kangaroo_eat_cooldown";
const EQUIPMENT_MODIFIERS: &str = "alexsmobs:kangaroo_pouch_modifiers";
const POUCH_TICK: &str = "alexsmobs:kangaroo_pouch_tick";
const SLOTS: usize = 9;
const ELEPHANT: &str = "alexsmobs:elephant";
const CHEST: &str = "alexsmobs:elephant_chest";
const CHEST_SLOTS: usize = 54;
static MENU: OnceLock<MenuKind> = OnceLock::new();
static LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Default)]
struct Candidate {
    damage: f64,
    head: bool,
    helmet: f64,
    chest: f64,
}

/// Highest positive damage/protection wins, with first-slot ties and
/// a wearable-head fallback even when the head item has no protection.
fn select_equipment(candidates: &[Candidate], baby: bool) -> [Option<usize>; 3] {
    let mut slots = [None; 3];
    let mut best = [0.; 3];
    for (i, candidate) in candidates.iter().enumerate() {
        if candidate.damage > best[0] {
            best[0] = candidate.damage;
            slots[0] = Some(i);
        }
        if baby {
            continue;
        }
        if candidate.head && slots[1].is_none() {
            slots[1] = Some(i);
        }
        if candidate.helmet > best[1] {
            best[1] = candidate.helmet;
            slots[1] = Some(i);
        }
        if candidate.chest > best[2] {
            best[2] = candidate.chest;
            slots[2] = Some(i);
        }
    }
    slots
}

type ModifierKey = (String, String);
type ModifierMap = BTreeMap<ModifierKey, (f64, mobs::AttributeOperation)>;

fn slot_matches(value: Option<&Value>, slot: &str) -> bool {
    match value {
        None => true,
        Some(Value::String(s)) => {
            s == slot
                || s == "any"
                || (s == "armor" && slot != "mainhand")
                || (s == "hand" && slot == "mainhand")
        }
        _ => false,
    }
}

fn modifiers_for_slot(value: &Value, slot: &str) -> ModifierMap {
    let Value::List(modifiers) = value else {
        return ModifierMap::new();
    };
    modifiers
        .iter()
        .filter_map(|entry| {
            let Value::Compound(m) = entry else {
                return None;
            };
            if !slot_matches(m.get("slot"), slot) {
                return None;
            }
            let (
                Some(Value::String(attribute)),
                Some(Value::String(id)),
                Some(Value::String(operation)),
            ) = (m.get("type"), m.get("id"), m.get("operation"))
            else {
                return None;
            };
            let amount = match m.get("amount") {
                Some(Value::Double(n)) if n.is_finite() => *n,
                Some(Value::Float(n)) if n.is_finite() => f64::from(*n),
                _ => return None,
            };
            let operation = match operation.as_str() {
                "add_value" => mobs::AttributeOperation::AddValue,
                "add_multiplied_base" => mobs::AttributeOperation::AddMultipliedBase,
                "add_multiplied_total" => mobs::AttributeOperation::AddMultipliedTotal,
                _ => return None,
            };
            // Isolate pouch modifiers from native equipment and other mod effects.
            let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
            let id = format!("alexsmobs:kangaroo_pouch/{namespace}/{path}");
            let attribute = if attribute.contains(':') {
                attribute.clone()
            } else {
                format!("minecraft:{attribute}")
            };
            Some(((attribute, id), (amount, operation)))
        })
        .collect()
}

fn modifier_amount(value: &Value, attribute: &str, slot: &str) -> f64 {
    modifiers_for_slot(value, slot)
        .into_iter()
        .filter(|((name, _), _)| name.trim_start_matches("minecraft:") == attribute)
        .map(|(_, (amount, _))| amount)
        .sum()
}

fn stack_attributes(stack: &[u8]) -> Value {
    stacks::require()
        .ok()
        .and_then(|stacks| stacks.component(stack, "minecraft:attribute_modifiers"))
        .and_then(|bytes| fastnbt::from_bytes::<MobNbt>(&bytes).ok())
        .and_then(|mut root| root.remove("value"))
        .unwrap_or(Value::List(vec![]))
}

fn equipment_candidates(slots: &[MobNbt]) -> Vec<Candidate> {
    let Ok(equipment) = equipment::require() else {
        return vec![Candidate::default(); slots.len()];
    };
    slots
        .iter()
        .map(|stack| {
            let Ok(bytes) = fastnbt::to_bytes(stack) else {
                return Candidate::default();
            };
            let slot = equipment.stack_slot(&bytes);
            let attributes = stack_attributes(&bytes);
            Candidate {
                damage: modifier_amount(&attributes, "attack_damage", "mainhand"),
                head: slot == Some(Slot::Head),
                helmet: if slot == Some(Slot::Head) {
                    modifier_amount(&attributes, "armor", "head")
                } else {
                    0.
                },
                chest: if slot == Some(Slot::Chest) {
                    modifier_amount(&attributes, "armor", "chest")
                } else {
                    0.
                },
            }
        })
        .collect()
}

fn selected(mob: Entity<'_>, slots: &[MobNbt]) -> ([Option<usize>; 3], Vec<Candidate>) {
    let candidates = equipment_candidates(slots);
    let baby = mobs::require()
        .ok()
        .and_then(|m| m.age(mob))
        .is_none_or(|age| age < 0);
    (select_equipment(&candidates, baby), candidates)
}

pub(super) fn has_weapon(mob: Entity<'_>) -> bool {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    load(mob, false).is_some_and(|slots| selected(mob, &slots).0[0].is_some())
}

/// Apply all selected pouch item attribute operations without copying
/// stacks into a second inventory.
pub(super) fn refresh_equipment(mob: Entity<'_>) {
    let Ok(modifiers) = mobs::require_attribute_modifiers() else {
        return;
    };
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(slots) = load(mob, false) else {
        return;
    };
    let (selected, _) = selected(mob, &slots);
    if let Ok(equipment) = equipment::require() {
        for (index, slot) in selected
            .into_iter()
            .zip([Slot::MainHand, Slot::Head, Slot::Chest])
        {
            let bytes = index
                .and_then(|index| fastnbt::to_bytes(&slots[index]).ok())
                .unwrap_or_default();
            equipment.set_visual_equipment(mob, slot, &bytes);
        }
    }
    let mut desired = ModifierMap::new();
    for (index, slot) in selected.into_iter().zip(["mainhand", "head", "chest"]) {
        if let Some(index) = index
            && let Ok(bytes) = fastnbt::to_bytes(&slots[index])
        {
            desired.extend(modifiers_for_slot(&stack_attributes(&bytes), slot));
        }
    }
    let old: Vec<ModifierKey> = mob
        .data(EQUIPMENT_MODIFIERS)
        .and_then(|bytes| fastnbt::from_bytes::<MobNbt>(&bytes).ok())
        .and_then(|mut root| root.remove("Keys"))
        .and_then(|value| match value {
            Value::List(keys) => Some(
                keys.into_iter()
                    .filter_map(|key| {
                        let Value::String(key) = key else { return None };
                        let (attribute, id) = key.split_once(' ')?;
                        id.starts_with("alexsmobs:kangaroo_pouch/")
                            .then(|| (attribute.into(), id.into()))
                    })
                    .collect(),
            ),
            _ => None,
        })
        .unwrap_or_default();
    let keys = desired
        .keys()
        .map(|(attribute, id)| Value::String(format!("{attribute} {id}")))
        .collect();
    let Ok(bytes) = fastnbt::to_bytes(&MobNbt::from([("Keys".into(), Value::List(keys))])) else {
        return;
    };
    // Record the desired keys first so future refreshes can remove stale modifiers.
    if !mob.set_data(EQUIPMENT_MODIFIERS, &bytes) {
        return;
    }
    modifiers.remove(
        mob,
        "minecraft:attack_damage",
        "alexsmobs:kangaroo_pouch_weapon",
    );
    modifiers.remove(mob, "minecraft:armor", "alexsmobs:kangaroo_pouch_armor");
    for (attribute, id) in old {
        if !desired.contains_key(&(attribute.clone(), id.clone())) {
            modifiers.remove(mob, &attribute, &id);
        }
    }
    for ((attribute, id), (amount, operation)) in desired {
        modifiers.set(mob, &attribute, &id, amount, operation, false);
    }
}

#[cfg(test)]
#[test]
fn kangaroo_modifiers_preserve_operations_and_slot_groups() {
    let entry = |attribute: &str, id: &str, slot: &str, operation: &str, amount: f64| {
        Value::Compound(MobNbt::from([
            ("type".into(), Value::String(attribute.into())),
            ("id".into(), Value::String(id.into())),
            ("slot".into(), Value::String(slot.into())),
            ("operation".into(), Value::String(operation.into())),
            ("amount".into(), Value::Double(amount)),
        ]))
    };
    let value = Value::List(vec![
        entry("attack_damage", "test:weapon", "hand", "add_value", 6.),
        entry(
            "armor_toughness",
            "test:toughness",
            "armor",
            "add_multiplied_base",
            0.5,
        ),
        entry(
            "movement_speed",
            "test:speed",
            "head",
            "add_multiplied_total",
            -0.2,
        ),
    ]);
    let weapon = modifiers_for_slot(&value, "mainhand");
    assert_eq!(weapon.len(), 1);
    assert_eq!(modifier_amount(&value, "attack_damage", "mainhand"), 6.);
    let head = modifiers_for_slot(&value, "head");
    assert_eq!(head.len(), 2);
    assert_eq!(
        head[&(
            "minecraft:armor_toughness".into(),
            "alexsmobs:kangaroo_pouch/test/toughness".into()
        )],
        (0.5, mobs::AttributeOperation::AddMultipliedBase)
    );
    assert_eq!(
        head[&(
            "minecraft:movement_speed".into(),
            "alexsmobs:kangaroo_pouch/test/speed".into()
        )],
        (-0.2, mobs::AttributeOperation::AddMultipliedTotal)
    );
}

// EntityKangaroo.damageItem shrinks the stack when its resulting damage
// value is zero, including a non-damageable item or a fully negated wear roll.
fn shrink_one(stack: &mut MobNbt) {
    match stack.get("count") {
        Some(Value::Int(count)) if *count > 1 => {
            stack.insert("count".into(), Value::Int(count - 1));
        }
        _ => stack.clear(),
    }
}

// FoodProperties.isMeat was removed from modern native food components.
// Preserve the legacy vanilla and Alex's Mobs flags by logical item ID.
fn legacy_meat(id: &str) -> bool {
    matches!(
        id,
        "minecraft:beef"
            | "minecraft:cooked_beef"
            | "minecraft:porkchop"
            | "minecraft:cooked_porkchop"
            | "minecraft:chicken"
            | "minecraft:cooked_chicken"
            | "minecraft:mutton"
            | "minecraft:cooked_mutton"
            | "minecraft:rabbit"
            | "minecraft:cooked_rabbit"
            | "minecraft:rotten_flesh"
            | "alexsmobs:lobster_tail"
            | "alexsmobs:cooked_lobster_tail"
            | "alexsmobs:sopa_de_macaco"
            | "alexsmobs:moose_ribs"
            | "alexsmobs:cooked_moose_ribs"
            | "alexsmobs:blobfish"
            | "alexsmobs:boiled_emu_egg"
            | "alexsmobs:kangaroo_meat"
            | "alexsmobs:cooked_kangaroo_meat"
            | "alexsmobs:kangaroo_burger"
            | "alexsmobs:raw_catfish"
            | "alexsmobs:cooked_catfish"
            | "alexsmobs:flying_fish"
    )
}

pub(super) fn food_nutrition(bytes: &[u8]) -> Option<i32> {
    let stack: MobNbt = fastnbt::from_bytes(bytes).ok()?;
    let Value::String(id) = stack.get("id")? else {
        return None;
    };
    if legacy_meat(id)
        || tags::require()
            .ok()
            .is_some_and(|tags| tags.contains("item", "alexsmobs:kangaroo_meat_foods", id))
    {
        return None;
    }
    let food = stacks::require_inspection().ok()?.food(bytes)?;
    (food.nutrition > 0).then_some(food.nutrition)
}

pub(super) fn feed_sound(world: World<'_>, mob: Entity<'_>, sound: &str) {
    if let (Ok(effects), Some(view)) = (moddedmc_api::effects::require(), mob.view()) {
        effects.emit_game_event(world, "minecraft:eat", view.position, Some(mob.id()));
        effects.play_sound(
            world,
            view.position,
            sound,
            moddedmc_api::effects::SOUND_NEUTRAL,
            1.,
            1.,
        );
    }
}

fn last_food<T>(slots: &[T], nutrition: impl Fn(&T) -> Option<i32>) -> Option<(usize, i32)> {
    slots
        .iter()
        .enumerate()
        .rev()
        .find_map(|(i, slot)| nutrition(slot).map(|n| (i, n)))
}

pub(super) fn feed_tick(world: World<'_>, mob: Entity<'_>) {
    let Ok(mobs) = mobs::require() else { return };
    let cooldown = match mob.data(EAT_COOLDOWN).as_deref() {
        Some([n @ 1..=59]) => n - 1,
        _ => 0,
    };
    if cooldown > 0 {
        mob.set_data(EAT_COOLDOWN, &[cooldown]);
        return;
    }
    if pack3::owner(mob).is_none() || !mobs.health(mob).is_some_and(|(hp, max)| hp < max) {
        if mob
            .data(EAT_COOLDOWN)
            .is_some_and(|bytes| !bytes.is_empty())
        {
            mob.set_data(EAT_COOLDOWN, &[]);
        }
        return;
    }
    if !mob.set_data(EAT_COOLDOWN, &[20 + super::random(40) as u8]) {
        return;
    }
    let nutrition = {
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Some(mut slots) = load(mob, false) else {
            return;
        };
        let Some((index, nutrition)) = last_food(&slots, |stack| {
            food_nutrition(&fastnbt::to_bytes(stack).ok()?)
        }) else {
            return;
        };
        shrink_one(&mut slots[index]);
        if !encode(&slots, SLOTS).is_some_and(|bytes| mob.set_data(KEY, &bytes)) {
            return;
        }
        nutrition
    };
    mobs.heal(mob, nutrition as f32 * 2.);
    feed_sound(world, mob, "minecraft:entity.generic.eat");
    refresh_equipment(mob);
}

#[cfg(test)]
#[test]
fn kangaroo_food_uses_legacy_meat_flags_and_last_eligible_slot() {
    assert!(legacy_meat("alexsmobs:sopa_de_macaco"));
    assert!(legacy_meat("minecraft:rotten_flesh"));
    assert!(!legacy_meat("alexsmobs:banana"));
    assert!(!legacy_meat("minecraft:carrot"));
    assert_eq!(
        last_food(&[Some(4), None, Some(2), None], |n| *n),
        Some((2, 2))
    );
    assert_eq!(last_food(&[None], |n| *n), None);
}

fn wear_stack(stack: &mut MobNbt) -> Option<()> {
    let stacks = stacks::require().ok()?;
    let bytes = fastnbt::to_bytes(stack).ok()?;
    let result = stacks.damage(&bytes, 1)?;
    if result.is_empty() {
        stack.clear();
        return Some(());
    }
    let mut worn: MobNbt = fastnbt::from_bytes(&result).ok()?;
    let damage = stacks
        .component(&result, "minecraft:damage")
        .and_then(|bytes| fastnbt::from_bytes::<MobNbt>(&bytes).ok())
        .and_then(|mut root| root.remove("value"));
    if !matches!(damage, Some(Value::Int(n)) if n > 0) {
        shrink_one(&mut worn);
    }
    *stack = worn;
    Some(())
}

pub(super) fn wear_equipment(mob: Entity<'_>, weapon: bool) {
    {
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Some(mut slots) = load(mob, false) else {
            return;
        };
        let (indices, _) = selected(mob, &slots);
        let indices = if weapon { &indices[..1] } else { &indices[1..] };
        let mut changed = false;
        for &index in indices.iter().flatten() {
            if !slots[index].is_empty() && wear_stack(&mut slots[index]).is_some() {
                changed = true;
            }
        }
        if !changed || !encode(&slots, SLOTS).is_some_and(|bytes| mob.set_data(KEY, &bytes)) {
            return;
        }
    }
    refresh_equipment(mob);
}

#[cfg(test)]
#[test]
fn kangaroo_zero_damage_wear_consumes_one_item() {
    let mut stack = MobNbt::from([
        (
            "id".into(),
            Value::String("minecraft:carved_pumpkin".into()),
        ),
        ("count".into(), Value::Int(2)),
    ]);
    shrink_one(&mut stack);
    assert_eq!(stack.get("count"), Some(&Value::Int(1)));
    shrink_one(&mut stack);
    assert!(stack.is_empty());
}

#[cfg(test)]
#[test]
fn kangaroo_prefers_strongest_equipment_and_first_ties() {
    let candidates = [
        Candidate {
            head: true,
            ..Default::default()
        },
        Candidate {
            damage: 3.,
            helmet: 2.,
            head: true,
            ..Default::default()
        },
        Candidate {
            damage: 5.,
            chest: 4.,
            ..Default::default()
        },
        Candidate {
            damage: 5.,
            chest: 4.,
            helmet: 1.,
            head: true,
        },
    ];
    assert_eq!(
        select_equipment(&candidates, false),
        [Some(2), Some(1), Some(2)]
    );
    assert_eq!(select_equipment(&candidates, true), [Some(2), None, None]);
    assert_eq!(
        select_equipment(&candidates[..1], false),
        [None, Some(0), None]
    );
}

fn encode(slots: &[MobNbt], size: usize) -> Option<Vec<u8>> {
    if slots.len() != size {
        return None;
    }
    fastnbt::to_bytes(&MobNbt::from([(
        "Items".into(),
        Value::List(slots.iter().cloned().map(Value::Compound).collect()),
    )]))
    .ok()
}

fn decode(bytes: &[u8], size: usize) -> Option<Vec<MobNbt>> {
    let mut state: MobNbt = fastnbt::from_bytes(bytes).ok()?;
    let Value::List(slots) = state.remove("Items")? else {
        return None;
    };
    if slots.len() != size {
        return None;
    }
    slots
        .into_iter()
        .map(|slot| match slot {
            Value::Compound(stack) => Some(stack),
            _ => None,
        })
        .collect()
}

fn load(mob: Entity<'_>, chest: bool) -> Option<Vec<MobNbt>> {
    if chest {
        decode(&mob.data(CHEST)?, CHEST_SLOTS)
    } else {
        match mob.data(KEY) {
            Some(bytes) => decode(&bytes, SLOTS),
            None => Some(vec![MobNbt::new(); SLOTS]),
        }
    }
}

fn menu_slots(slots: &[MobNbt]) -> Option<Vec<Option<Vec<u8>>>> {
    slots
        .iter()
        .map(|stack| {
            if stack.is_empty() {
                Some(None)
            } else {
                fastnbt::to_bytes(stack).ok().map(Some)
            }
        })
        .collect()
}

fn decode_slots<'a>(
    slots: impl ExactSizeIterator<Item = Option<&'a [u8]>>,
    size: usize,
) -> Option<Vec<MobNbt>> {
    if slots.len() != size {
        return None;
    }
    slots
        .map(|slot| {
            slot.map_or_else(
                || Some(MobNbt::new()),
                |bytes| fastnbt::from_bytes(bytes).ok(),
            )
        })
        .collect()
}

fn inventory(mob: Entity<'_>) -> u64 {
    u64::from(mob.id() as u32)
}

fn pouch_timer(mob: Entity<'_>) -> i8 {
    match mob.data(POUCH_TICK).as_deref() {
        Some([255]) => -1,
        Some([n @ 0..=10]) => *n as i8,
        _ => 0,
    }
}

fn next_pouch_timer(previous: i8, viewing: bool, carrying: bool) -> i8 {
    if viewing {
        -1
    } else if carrying || previous == -1 {
        10
    } else {
        previous.saturating_sub(1).max(0)
    }
}

pub(super) fn pouch_open(mob: Entity<'_>) -> bool {
    pouch_timer(mob) != 0
}

/// The stock menu does not expose a close callback. Query the actual current
/// managed view instead of extending the opening by an arbitrary duration.
pub(super) fn pouch_tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(mobs), Ok(entities), Ok(cursor), Some(menu)) = (
        mobs::require(),
        entities::require(),
        inventory_menu::require_cursor(),
        MENU.get(),
    ) else {
        return;
    };
    let previous = pouch_timer(mob);
    let viewing = previous == -1
        && pack3::owner(mob)
            .and_then(|owner| mobs.by_uuid(world, &owner))
            .is_some_and(|id| {
                entities.with_entity(world, id, |player| {
                    player
                        .as_player()
                        .is_some_and(|player| cursor.get(&player, *menu, inventory(mob)).is_some())
                }) == Some(true)
            });
    let next = next_pouch_timer(previous, viewing, !mobs.passengers(mob).is_empty());
    if next != previous && mob.set_data(POUCH_TICK, &[next as u8]) && previous == -1 && !viewing {
        refresh_equipment(mob);
    }
}

#[cfg(test)]
#[test]
fn pouch_open_tracks_view_and_ten_tick_close_delay() {
    assert_eq!(next_pouch_timer(0, true, false), -1);
    assert_eq!(next_pouch_timer(-1, true, false), -1);
    assert_eq!(next_pouch_timer(-1, false, false), 10);
    assert_eq!(next_pouch_timer(1, false, false), 0);
    assert_eq!(next_pouch_timer(0, false, false), 0);
    assert_eq!(next_pouch_timer(0, false, true), 10);
    assert_eq!(next_pouch_timer(10, false, false), 9);
}

fn accessible(mob: Entity<'_>, player: Entity<'_>, uuid: [u8; 16], chest: bool) -> bool {
    let (Ok(mobs), Ok(lifecycle)) = (mobs::require(), mobs::require_lifecycle()) else {
        return false;
    };
    mobs.kind(mob) == Some(if chest { ELEPHANT } else { KIND })
        && mobs.uuid(mob) == Some(uuid)
        && mobs.health(mob).is_some_and(|(hp, _)| hp > 0.)
        && (if chest {
            mob.data(CHEST).is_some_and(|b| !b.is_empty())
                && !mobs.passengers(mob).contains(&player.id())
        } else {
            lifecycle.age(mob).is_some_and(|age| age >= 0)
                && pack3::owner(mob).is_some_and(|owner| mobs.uuid(player) == Some(owner))
        })
        && player.view().zip(mob.view()).is_some_and(|(p, m)| {
            p.position
                .into_iter()
                .zip(m.position)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f64>()
                < 64.
        })
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    inventory_menu::require_managed()?;
    inventory_menu::require_cursor()?;
    inventory_menu::require_before_slots()?;
    entities::require()?.require_extension(EntitiesExtension::Player)?;
    entities::require()?.require_extension(EntitiesExtension::Carriers)?;
    equipment::require()?.require_stack_slot()?;
    equipment::require()?.require_visual_equipment()?;
    stacks::require()?.require_extension(stacks::StacksExtension::Component)?;
    mobs::require_attribute_modifiers()?;
    stacks::require_inspection()?;
    Ok(())
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let menus =
        inventory_menu::require_managed().map_err(|_| RegistrationError::InvalidDefinition)?;
    let menu = menus.register(reg, changed, action, valid, accepts, route)?;
    MENU.set(menu).map_err(|_| RegistrationError::DuplicateId)?;
    let mobs = mobs::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    mobs.on_death(reg, KIND, drop_contents)?;
    mobs.on_death(reg, ELEPHANT, drop_chest)
}

fn action(_: Action<'_>) {}

fn context_kind(context: &[u8]) -> Option<([u8; 16], bool, usize)> {
    match context {
        [uuid @ .., 1] if uuid.len() == 16 => Some((uuid.try_into().ok()?, true, CHEST_SLOTS)),
        uuid if uuid.len() == 16 => Some((uuid.try_into().ok()?, false, SLOTS)),
        _ => None,
    }
}

fn accepts(context: &[u8], slot: u8, _: &[u8]) -> bool {
    context_kind(context).is_some_and(|(_, _, size)| usize::from(slot) < size)
}

fn route(context: &[u8], _: &[u8]) -> u64 {
    if let Some((_, _, size)) = context_kind(context) {
        ((1 << size) - 1) | MENU_ROUTE_PLAYER_FALLBACK
    } else {
        MENU_ROUTE_PLAYER_FALLBACK
    }
}

fn valid(view: Validity<'_>) -> bool {
    let (Ok(entities), Some((uuid, chest, _))) = (entities::require(), context_kind(view.context))
    else {
        return false;
    };
    view.player
        .with_entity_context(|world, player| {
            world.id() == view.world.id()
                && entities.with_entity(world, view.inventory as i32, |mob| {
                    inventory(mob) == view.inventory && accessible(mob, player, uuid, chest)
                }) == Some(true)
        })
        .unwrap_or(false)
}

fn changed(mut event: ManagedChange<'_>) {
    let Some((uuid, chest, size)) = context_kind(event.context) else {
        return;
    };
    let (Ok(entities), Ok(mobs), Some(before), Some(proposed)) = (
        entities::require(),
        mobs::require(),
        event
            .change
            .before_slots()
            .and_then(|slots| decode_slots(slots, size)),
        decode_slots(event.change.slots(), size),
    ) else {
        return;
    };
    if event.change.overflow().len() != 0 {
        return;
    }
    let world = event.change.world;
    let Some(player_id) = mobs.by_uuid(world, &event.change.player_uuid) else {
        return;
    };
    let Some(bytes) = encode(&proposed, size) else {
        return;
    };
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    entities.with_entity(world, event.change.inventory as i32, |mob| {
        if inventory(mob) != event.change.inventory
            || entities.with_entity(world, player_id, |player| {
                accessible(mob, player, uuid, chest)
            }) != Some(true)
            || load(mob, chest).as_ref() != Some(&before)
        {
            return;
        }
        event.commit_external(|| mob.set_data(if chest { CHEST } else { KEY }, &bytes));
    });
}

pub(super) fn open(world: World<'_>, mob: Entity<'_>, player: Entity<'_>) -> bool {
    let (Ok(menus), Ok(mobs), Ok(entities), Some(menu), Some(player_ref)) = (
        inventory_menu::require_managed(),
        mobs::require(),
        entities::require(),
        MENU.get(),
        player.as_player(),
    ) else {
        return false;
    };
    let Some(uuid) = mobs.uuid(mob) else {
        return false;
    };
    let chest = mobs.kind(mob) == Some(ELEPHANT);
    let size = if chest { CHEST_SLOTS } else { SLOTS };
    if !accessible(mob, player, uuid, chest) {
        return false;
    }
    let mut context = uuid.to_vec();
    if chest {
        context.push(1);
    }
    let opened = menus.open(
        &player_ref,
        *menu,
        inventory(mob),
        if chest {
            "Elephant Chest"
        } else {
            "Kangaroo Pouch"
        },
        ManagedSlots {
            world,
            access: &vec![
                Access {
                    take: true,
                    insert: true,
                };
                size
            ],
            controls: &[],
            context: &context,
        },
        || menu_slots(&load(mob, chest)?),
    );
    if opened && !chest {
        mob.set_data(POUCH_TICK, &[255]);
        for passenger in mobs.passengers(mob) {
            entities.with_entity(world, passenger, |rider| rider.stop_riding());
        }
    }
    opened
}

fn drop_contents(world: World<'_>, mob: Entity<'_>) {
    drop_inventory(world, mob, false);
}

fn drop_chest(world: World<'_>, mob: Entity<'_>) {
    drop_inventory(world, mob, true);
}

fn drop_inventory(world: World<'_>, mob: Entity<'_>, chest: bool) -> bool {
    let (Ok(stacks), Some(view)) = (stacks::require(), mob.view()) else {
        return false;
    };
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut slots) = load(mob, chest).and_then(|slots| menu_slots(&slots)) else {
        return false;
    };
    if chest {
        let stack = MobNbt::from([
            ("id".into(), Value::String("minecraft:chest".into())),
            ("count".into(), Value::Int(1)),
        ]);
        let Ok(bytes) = fastnbt::to_bytes(&stack) else {
            return false;
        };
        slots.push(Some(bytes));
    }
    if mob.set_data(if chest { CHEST } else { KEY }, &[]) {
        for stack in slots.into_iter().flatten() {
            stacks.spawn(world, view.position, [0., 0.1, 0.], &stack);
        }
        true
    } else {
        false
    }
}

pub(super) fn elephant_use(click: &mut UseMob<'_>, item: &str) -> UseResult {
    let (Some(mob), Some(player), Ok(mobs), Ok(tags)) =
        (click.mob, click.player, mobs::require(), tags::require())
    else {
        return UseResult::Pass;
    };
    let chested = mob.data(CHEST).is_some_and(|b| !b.is_empty());
    if chested && click.sneaking {
        return if open(click.world, mob, player) {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    }
    if pack3::owner(mob).is_none_or(|uuid| mobs.uuid(player) != Some(uuid)) {
        return UseResult::Pass;
    }
    if !chested && (item == "minecraft:chest" || tags.contains("item", "c:chests/wooden", item)) {
        if click.stack.count() == 0 {
            return UseResult::Fail;
        }
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if mob.data(CHEST).is_some_and(|b| !b.is_empty()) {
            return UseResult::Fail;
        }
        let Some(bytes) = encode(&vec![MobNbt::new(); CHEST_SLOTS], CHEST_SLOTS) else {
            return UseResult::Fail;
        };
        if !mob.set_data(CHEST, &bytes) {
            return UseResult::Fail;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        return UseResult::Success;
    }
    if chested && item == "minecraft:shears" {
        return if drop_inventory(click.world, mob, true) {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    }
    UseResult::Pass
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pouch_preserves_slot_order_and_components_and_rejects_wrong_size() {
        let mut slots = vec![MobNbt::new(); SLOTS];
        slots[8] = MobNbt::from([
            ("id".into(), Value::String("minecraft:carrot".into())),
            ("count".into(), Value::Int(12)),
            (
                "components".into(),
                Value::Compound(MobNbt::from([("minecraft:damage".into(), Value::Int(1))])),
            ),
        ]);
        assert_eq!(
            decode(&encode(&slots, SLOTS).unwrap(), SLOTS),
            Some(slots.clone())
        );
        let menu = menu_slots(&slots).unwrap();
        assert_eq!(
            decode_slots(menu.iter().map(|s| s.as_deref()), SLOTS),
            Some(slots)
        );
        assert!(encode(&[MobNbt::new()], SLOTS).is_none());
        assert!(decode_slots(menu[..8].iter().map(|s| s.as_deref()), SLOTS).is_none());
        assert!(accepts(&[0; 16], 8, &[]));
        assert!(!accepts(&[0; 16], 9, &[]));
    }

    #[test]
    fn elephant_chest_preserves_all_fifty_four_slots_and_routes_last_slot() {
        let mut slots = vec![MobNbt::new(); CHEST_SLOTS];
        slots[53].insert("id".into(), Value::String("minecraft:diamond".into()));
        let bytes = encode(&slots, CHEST_SLOTS).unwrap();
        assert_eq!(decode(&bytes, CHEST_SLOTS), Some(slots));
        assert!(decode(&bytes, SLOTS).is_none());
        let mut context = vec![0; 16];
        context.push(1);
        assert!(accepts(&context, 53, &[]));
        assert!(!accepts(&context, 54, &[]));
        assert_eq!(
            route(&context, &[]),
            ((1u64 << 54) - 1) | MENU_ROUTE_PLAYER_FALLBACK
        );
    }
}
