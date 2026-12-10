//! Feed nearby players from installed upgrades using the journaled placed
//! consumable interface. Never mutate a food slot separately from its effects.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::{self, ContentEvent, World},
    entities::{self, Entity},
    interaction, mobs,
    multi_entity_cas::Participant,
    stacks,
};

use crate::{
    API,
    blocks::storage,
    double_chests::Container,
    filters,
    inventory::{Compound, Inventory, decode_stack, stack_limit},
    pages, stack_upgrades,
};

pub(crate) const BASIC: &str = "sophisticatedstorage:feeding_upgrade";
pub(crate) const ADVANCED: &str = "sophisticatedstorage:advanced_feeding_upgrade";
pub(crate) const LEVEL: &str = "hunger_level";
pub(crate) const HURT: &str = "feed_immediately_when_hurt";
const RANGE: f64 = 3.0;
const COOLDOWN: u64 = 100;
const STILL_HUNGRY: u64 = 10;
type Schedule = HashMap<usize, HashMap<Pos, Vec<Option<u64>>>>;
static SCHEDULE: LazyLock<Mutex<Schedule>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static DEFAULTS: LazyLock<Compound> = LazyLock::new(Compound::new);

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    interaction::require_placed_consumable()?;
    interaction::require_durable_consumable()?;
    stacks::require_inspection()?;
    mobs::require()?;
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
    let container = Container::load(world, pos);
    let Some(mut schedule) = SCHEDULE.lock().ok() else {
        return;
    };
    let schedule = schedule.entry(world.id()).or_default();
    if let Some(container) = container {
        let owner = container.position;
        if owner != pos {
            schedule.remove(&pos);
        }
        // The v1 placed transaction can guard one source cell. The primary
        // contains both the upgrade and its own food; do not debit its partner.
        let slots = fastnbt::from_bytes(&container.snapshot.nbt)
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
            return;
        }
        let due = schedule.entry(owner).or_default();
        due.resize(slots.len(), None);
        for (next, upgrade) in due.iter_mut().zip(&slots) {
            *next = upgrade
                .as_ref()
                .filter(|upgrade| is_feeding(upgrade))
                .map(|_| next.unwrap_or(0));
        }
    } else {
        schedule.remove(&pos);
    }
}

pub(crate) fn tick(world: World<'_>, now: u64, events: &[ContentEvent]) {
    for event in events {
        if event.reason == content::UNLOADED {
            if let Ok(mut schedule) = SCHEDULE.lock()
                && let Some(positions) = schedule.get_mut(&world.id())
            {
                positions.remove(&event.position);
            }
        } else if storage(event.state).is_some() || storage(event.previous).is_some() {
            changed(world, event.position);
        }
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
    let player = entity.as_player()?;
    let loc = player.position();
    if ![loc.x, loc.y, loc.z]
        .into_iter()
        .zip([pos.x, pos.y, pos.z])
        .all(|(p, b)| p >= f64::from(b) - RANGE && p < f64::from(b) + 1.0 + RANGE)
    {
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
    if container.position != pos {
        return Some(false);
    }
    let inventory = Inventory::read_storage(&container.snapshot.nbt, container.storage)?;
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
    let native = interaction::require_durable_consumable().ok()?;
    let transaction = interaction::require_placed_consumable().ok()?;
    for index in inventory.occupied().map(|slot| slot as usize) {
        let Some((_, bytes)) = inventory.preview(index) else {
            continue;
        };
        let Some(stack) = decode_stack(&bytes) else {
            continue;
        };
        let Some(id) = filters::item_id(&stack) else {
            continue;
        };
        let Some(food) = inspection.food(&bytes) else {
            continue;
        };
        if !admits(settings, id, food.nutrition, hunger, health, max)
            || !filters::matches_filter(slots, settings, &inventory, &stack, id)
        {
            continue;
        }
        let Some(use_info) = native.describe(&bytes) else {
            continue;
        };
        let mut updated = inventory.clone();
        if updated.take_one(index, Some(&bytes)).is_none() {
            continue;
        }
        if !use_info.remainder.is_empty() {
            let Some(info) = API.get()?.stacks.info(&use_info.remainder) else {
                continue;
            };
            let limit = stack_limit(
                stack_upgrades::base_limit(container.storage, updated.entity_data()),
                &use_info.remainder,
                info.max_count,
            );
            // Until the host can settle a remainder in a second cell or the
            // player's inventory/drop journal, leave unreturnable food intact.
            if !crate::shulkers::accepts(container.storage, &use_info.remainder)
                || updated.insert(&use_info.remainder, limit).is_none()
            {
                continue;
            }
        }
        let replacement = updated.encode()?;
        if transaction.finish(
            world,
            entity,
            &bytes,
            Participant {
                position: pos,
                expected: &container.snapshot,
                replacement: &replacement,
            },
        ) {
            container.update_comparators(world);
            pages::schedule_refresh(world, pos);
            if container.storage.is_limited() {
                crate::limited_visual::changed(world, pos);
            }
            return Some(
                inspection
                    .hunger(entity)
                    .is_some_and(|after| after.food < 20),
            );
        }
    }
    Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_thresholds_and_hurt_override() {
        let mut settings = Compound::new();
        assert!(!admits(&settings, "minecraft:bread", 5, 19, 20.0, 20.0));
        assert!(admits(&settings, "minecraft:bread", 5, 18, 20.0, 20.0));
        assert!(admits(&settings, "minecraft:bread", 5, 19, 18.0, 20.0));
        assert!(!admits(&settings, "minecraft:bread", 5, 20, 18.0, 20.0));
        settings.insert(HURT.into(), Value::Byte(0));
        settings.insert(LEVEL.into(), Value::String("full".into()));
        assert!(!admits(&settings, "minecraft:bread", 5, 16, 18.0, 20.0));
        assert!(admits(&settings, "minecraft:bread", 5, 15, 20.0, 20.0));
        settings.insert(LEVEL.into(), Value::String("any".into()));
        assert!(admits(&settings, "minecraft:bread", 5, 19, 20.0, 20.0));
        assert!(!admits(
            &settings,
            "minecraft:ominous_bottle",
            1,
            19,
            20.0,
            20.0
        ));
    }
}
