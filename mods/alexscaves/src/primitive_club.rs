//! The Primitive Club's Swiftwood, Dazing Sweep and Bonking from Alex's Caves 2.0.2.

use std::{
    collections::HashSet,
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use moddedmc_api::{
    RegistrationError, Registry,
    abi::{ENTITY_ALIVE, ENTITY_NON_LIVING, ENTITY_PUSH_IGNORED},
    content::World,
    entities::{self, Entity},
    equipment,
    living_death::{self, ChargedCreeperPayout, Death},
    mobs::{self, AttributeOperation},
};
use serde::Deserialize;

use crate::tremorsaurus_taming::{CLUB, STUNNED};

const SWIFTWOOD: &str = "alexscaves:swiftwood";
const ATTACK_SPEED: &str = "minecraft:attack_speed";

#[derive(Default, Deserialize)]
struct ClubEnchantments {
    #[serde(rename = "alexscaves:swiftwood", default)]
    swiftwood: i32,
    #[serde(rename = "alexscaves:dazing_sweep", default)]
    dazing: i32,
    #[serde(rename = "alexscaves:bonking", default)]
    bonking: i32,
}

#[derive(Deserialize)]
struct ClubComponents {
    #[serde(rename = "minecraft:enchantments", default)]
    enchantments: ClubEnchantments,
}

#[derive(Deserialize)]
struct ClubStack {
    id: String,
    components: Option<ClubComponents>,
}

fn held_enchantments(equipment: equipment::Equipment, entity: Entity<'_>) -> ClubEnchantments {
    if equipment.living_held_item(entity, true).as_deref() != Some(CLUB) {
        return ClubEnchantments::default();
    }
    equipment
        .living_held_stack(entity, true)
        .map_or_else(ClubEnchantments::default, |stack| {
            stack_enchantments(&stack)
        })
}

fn stack_enchantments(stack: &[u8]) -> ClubEnchantments {
    fastnbt::from_bytes::<ClubStack>(stack)
        .ok()
        .filter(|stack| stack.id == CLUB)
        .and_then(|stack| stack.components)
        .map(|components| components.enchantments)
        .unwrap_or_default()
}

pub(crate) fn held_dazing(attacker: Entity<'_>) -> i32 {
    equipment::require().map_or(0, |gear| held_enchantments(gear, attacker).dazing)
}

pub(crate) fn surviving_dazing(stack: &[u8]) -> i32 {
    stack_enchantments(stack).dazing
}

pub(crate) fn register_death_observer(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if let Ok(hooks) = living_death::require() {
        hooks.subscribe(reg, extra_death_drops)?;
    }
    Ok(())
}

fn extra_death_drops(death: Death<'_>) -> Vec<Vec<u8>> {
    let mut drops = crate::brainiac::extra_death_drops(&death);
    if let (Some(attacker), Ok(gear)) = (death.causing.or(death.direct), equipment::require())
        && held_enchantments(gear, attacker).bonking > 0
        && let Some(payout) = death.charged_creeper_payout()
        && death.world.random_float().is_some_and(|roll| roll < 0.33)
        && let ChargedCreeperPayout::Head(stack) = payout
    {
        drops.push(stack);
    }
    drops
}

fn swiftwood_bonus(level: i32) -> f64 {
    // The original precomputes these in float, then widens the modifier.
    f64::from((-3.75 + 0.15 * level.clamp(0, 3) as f32).min(0.0)) + 3.75
}

static ACTIVE_SWIFTWOOD: LazyLock<Mutex<HashSet<i32>>> = LazyLock::new(Mutex::default);
static HAS_SWIFTWOOD: AtomicBool = AtomicBool::new(false);

pub(crate) fn tick(world: World<'_>) {
    let (Ok(entities), Ok(equipment), Ok(modifiers)) = (
        entities::require(),
        equipment::require(),
        mobs::require_attribute_modifiers(),
    ) else {
        return;
    };
    for id in entities.players(world) {
        entities.with_entity(world, id, |player| {
            let bonus = swiftwood_bonus(held_enchantments(equipment, player).swiftwood);
            if bonus > 0.0 {
                modifiers.set(
                    player,
                    ATTACK_SPEED,
                    SWIFTWOOD,
                    bonus,
                    AttributeOperation::AddValue,
                    false,
                );
                let mut active = ACTIVE_SWIFTWOOD
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                active.insert(id);
                HAS_SWIFTWOOD.store(true, Ordering::Release);
            } else if HAS_SWIFTWOOD.load(Ordering::Acquire) {
                let mut active = ACTIVE_SWIFTWOOD
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                let removed = active.remove(&id);
                if active.is_empty() {
                    HAS_SWIFTWOOD.store(false, Ordering::Release);
                }
                drop(active);
                if removed {
                    modifiers.remove(player, ATTACK_SPEED, SWIFTWOOD);
                }
            }
        });
    }
}

pub(crate) fn sweep(world: World<'_>, attacker: Entity<'_>, primary: Entity<'_>, level: i32) {
    let (Ok(entities), Ok(mobs), Some(centre)) = (
        entities::require(),
        mobs::require(),
        primary.view().map(|view| view.position),
    ) else {
        return;
    };
    if level <= 0 {
        return;
    }
    let reach = level as f32 + 1.2;
    // AABB.ofSize takes full lengths; eligibility also checks the distance
    // from the primary after that native bounding box query.
    let half = f64::from(reach) * 0.5;
    let candidates = entities.entities_matching(
        world,
        centre.map(|component| component - half),
        centre.map(|component| component + half),
        attacker.id(),
        ENTITY_NON_LIVING | ENTITY_PUSH_IGNORED,
    );
    for id in candidates.into_iter().filter(|&id| id != primary.id()) {
        entities.with_entity(world, id, |candidate| {
            let Some(view) = candidate.view() else {
                return;
            };
            if candidate.flags() & ENTITY_ALIVE == 0
                || mobs.game_mode(candidate) == Some(3)
                || mobs.allied(candidate, attacker)
                || distance(view.position, centre) > reach
            {
                return;
            }
            if let Some(roll) = primary.combat_random_int(80) {
                candidate.hurt_by(attacker.id(), "minecraft:mob_attack", 1.0);
                // The original still tries the effect when damage is refused.
                candidate.add_effect(STUNNED, 80 + roll, 0, false, false);
            }
        });
    }
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f32 {
    a.into_iter()
        .zip(b)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        .sqrt() as f32
}
