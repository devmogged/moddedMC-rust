//! Feed nearby players from installed upgrades using the journaled placed
//! consumable interface. Never mutate a food slot separately from its effects.
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::{self, ContentEvent, World},
    entities::{self, Entity},
    interaction, mobs, stacks,
};

use crate::{
    blocks::storage,
    compression,
    double_chests::Container,
    filters,
    inventory::{Compound, decode_stack},
    stack_upgrades,
};

pub(crate) const BASIC: &str = "sophisticatedstorage:feeding_upgrade";
pub(crate) const ADVANCED: &str = "sophisticatedstorage:advanced_feeding_upgrade";
pub(crate) const LEVEL: &str = "hunger_level";
pub(crate) const HURT: &str = "feed_immediately_when_hurt";
const COOLDOWN: u64 = 100;
const STILL_HUNGRY: u64 = 10;
type Schedule = HashMap<usize, HashMap<Pos, Vec<Option<u64>>>>;
static SCHEDULE: LazyLock<Mutex<Schedule>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_SCHEDULE: AtomicBool = AtomicBool::new(false);
static DEFAULTS: LazyLock<Compound> = LazyLock::new(Compound::new);

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    interaction::require_placed_consumable_cells()?;
    interaction::require_durable_consumable()?;
    stacks::require_inspection()?;
    mobs::require()?;
    entities::require()?.require_extension(entities::EntitiesExtension::Movement)?;
    Ok(())
}

pub(crate) fn label(id: &str) -> Option<&'static str> {
    match id {
        BASIC => Some("Feeding Upgrade"),
        ADVANCED => Some("Advanced Feeding Upgrade"),
        _ => None,
    }
}

pub(crate) fn level(settings: &Compound) -> &'static str {
    match filters::string(settings, LEVEL, "half") {
        "any" => "any",
        "full" => "full",
        _ => "half",
    }
}

pub(crate) fn immediately_when_hurt(settings: &Compound) -> bool {
    settings.get(HURT) != Some(&Value::Byte(0))
}

pub(crate) fn edible(stack: &[u8]) -> bool {
    stacks::require_inspection()
        .ok()
        .and_then(|inspection| inspection.food(stack))
        .is_some_and(|food| food.nutrition >= 1)
}

fn admits(settings: &Compound, id: &str, nutrition: i32, food: u8, health: f32, max: f32) -> bool {
    let missing = i32::from(20u8.saturating_sub(food));
    if missing == 0 || nutrition < 1 || health <= 0.0 || !health.is_finite() || !max.is_finite() {
        return false;
    }
    let threshold = match level(settings) {
        "any" => 0,
        "full" => nutrition,
        _ => nutrition / 2,
    };
    (id != "minecraft:ominous_bottle" && missing >= threshold)
        || (immediately_when_hurt(settings) && health < max - 0.1)
}

fn is_feeding(upgrade: &Compound) -> bool {
    filters::item_id(upgrade).is_some_and(|id| label(id).is_some())
}

pub(crate) fn changed(world: World<'_>, pos: Pos) {
    let container = Container::load(world, pos).filter(Container::is_tick_owner);
    let Some(mut all) = SCHEDULE.lock().ok() else {
        return;
    };
    let schedule = all.entry(world.id()).or_default();
    if let Some(container) = container {
        let owner = container.position;
        if owner != pos {
            schedule.remove(&pos);
        }
        let slots = fastnbt::from_bytes(container.data())
            .ok()
            .and_then(|data| {
                stack_upgrades::read_slots(
                    &data,
                    crate::upgrade_slots::count(container.storage, &data),
                )
            })
            .unwrap_or_default();
        if !slots.iter().flatten().any(is_feeding) {
            schedule.remove(&owner);
        } else {
            let due = schedule.entry(owner).or_default();
            due.resize(slots.len(), None);
            for (next, upgrade) in due.iter_mut().zip(&slots) {
                *next = upgrade
                    .as_ref()
                    .filter(|upgrade| is_feeding(upgrade))
                    .map(|_| next.unwrap_or(0));
            }
        }
    } else {
        schedule.remove(&pos);
    }
    HAS_SCHEDULE.store(
        all.values().any(|positions| !positions.is_empty()),
        Ordering::Release,
    );
}

pub(crate) fn tick(world: World<'_>, now: u64, events: &[ContentEvent]) {
    for event in events {
        if event.reason == content::UNLOADED {
            if HAS_SCHEDULE.load(Ordering::Acquire)
                && let Ok(mut schedule) = SCHEDULE.lock()
            {
                if let Some(positions) = schedule.get_mut(&world.id()) {
                    positions.remove(&event.position);
                }
                HAS_SCHEDULE.store(
                    schedule.values().any(|positions| !positions.is_empty()),
                    Ordering::Release,
                );
            }
        } else if storage(event.state).is_some() || storage(event.previous).is_some() {
            changed(world, event.position);
        }
    }
    if !HAS_SCHEDULE.load(Ordering::Acquire) {
        return;
    }
    let due = SCHEDULE
        .lock()
        .ok()
        .and_then(|mut schedule| {
            let positions = schedule.get_mut(&world.id())?;
            let mut due = Vec::new();
            for (&pos, slots) in positions {
                for (slot, next) in slots.iter_mut().enumerate() {
                    if let Some(next) = next
                        && *next <= now
                    {
                        *next = now.saturating_add(COOLDOWN);
                        due.push((pos, slot));
                    }
                }
            }
            Some(due)
        })
        .unwrap_or_default();
    if due.is_empty() {
        return;
    }
    let Ok(entities) = entities::require() else {
        return;
    };
    let players = entities.players(world);
    for (pos, slot) in due {
        for &id in &players {
            let still_hungry = entities
                .with_entity(world, id, |entity| feed(world, pos, slot, entity))
                .flatten()
                .unwrap_or(false);
            if still_hungry {
                if let Ok(mut schedule) = SCHEDULE.lock()
                    && let Some(positions) = schedule.get_mut(&world.id())
                    && let Some(slots) = positions.get_mut(&pos)
                    && let Some(Some(next)) = slots.get_mut(slot)
                {
                    *next = now.saturating_add(STILL_HUNGRY);
                }
                break;
            }
        }
    }
}

fn feed(world: World<'_>, pos: Pos, upgrade_slot: usize, entity: Entity<'_>) -> Option<bool> {
    entity.as_player()?;
    if !entity.body().is_some_and(|body| {
        sophisticated_consumable_data::placed_feeding_in_range(body, [pos.x, pos.y, pos.z])
    }) {
        return Some(false);
    }
    let mobs = mobs::require().ok()?;
    if !matches!(mobs.game_mode(entity)?, 0 | 2) {
        return Some(false);
    }
    let inspection = stacks::require_inspection().ok()?;
    let hunger = inspection.hunger(entity)?.food;
    if hunger >= 20 {
        return Some(false);
    }
    let (health, max) = mobs.health(entity)?;
    let container = Container::load(world, pos)?;
    if container.position != pos || !container.is_tick_owner() {
        return Some(false);
    }
    let inventory = container.inventory()?;
    let upgrades = stack_upgrades::read_slots(
        inventory.entity_data(),
        crate::upgrade_slots::count(container.storage, inventory.entity_data()),
    )?;
    let upgrade = upgrades.get(upgrade_slot)?.as_ref()?;
    if !is_feeding(upgrade) {
        return Some(false);
    }
    let settings = filters::settings(upgrade).unwrap_or(&DEFAULTS);
    if settings.get("enabled") == Some(&Value::Byte(0)) {
        return Some(false);
    }
    let slots = filters::item_slots(filters::slot_count(filters::item_id(upgrade)?)?, settings);
    let attempt = |index, bytes: &[u8]| {
        let stack = decode_stack(bytes)?;
        let id = filters::item_id(&stack)?;
        let food = inspection.food(bytes)?;
        if !admits(settings, id, food.nutrition, hunger, health, max)
            || !filters::FilterKind::Items
                .resolve(settings)
                .matches_filter(slots, settings, &inventory, &stack, id)
        {
            return None;
        }
        crate::consumable::settle(
            world,
            &container,
            &inventory,
            index,
            entity,
            bytes,
            crate::consumable::Remainder::FoodPlayerFallback,
        )?;
        Some(
            inspection
                .hunger(entity)
                .is_some_and(|after| after.food < 20),
        )
    };
    if compression::has_mode(inventory.entity_data()) {
        if !compression::admits_ordinary_feeding(&container, &inventory) {
            return Some(false);
        }
        let base = stack_upgrades::base_limit(container.storage, inventory.entity_data());
        for (index, stack) in compression::projection(
            world,
            &inventory,
            base,
            0..inventory.capacity(),
            false,
        )?.into_iter().enumerate() {
            // The released processing wrapper visits projected denominations
            // in slot order. A quote is not a separate physical stack.
            let Some(bytes) = stack.and_then(|stack| crate::limited::remainder(&stack, 1)) else {
                continue;
            };
            if let Some(still_hungry) = attempt(index, &bytes) {
                return Some(still_hungry);
            }
        }
    } else {
        // Keep the ordinary physical source traversal and all filters intact.
        for index in inventory.occupied().map(|slot| slot as usize) {
            let Some((_, bytes)) = inventory.preview(index) else {
                continue;
            };
            if let Some(still_hungry) = attempt(index, &bytes) {
                return Some(still_hungry);
            }
        }
    }
    Some(false)
}
