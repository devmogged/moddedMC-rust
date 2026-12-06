//! Ancient Guardian sleep and awakening from Legendary Monsters 2.2.4.

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    entities::{ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER, Entity, EntityChange, SET_MOTION},
    mob_ai::{Goal, GoalControl, goal_control, goal_phase, native_target_predicate},
    tags::Tags,
};

use crate::{EFFECTS, ENTITIES, MOB_AI, MOBS};

pub const ID: &str = "legendary_monsters:ancient_guardian";
const SLEEPING: &[u8] = b"LMG\x01";
const AWAKE: &[u8] = b"LMG\x00";
const WAKE: u64 = 0x4c4d_9000;
const SLEEP_IDLE: u64 = 0x4c4d_9001;
const WAKE_RANGE: f64 = 15.0;
const WAKE_TICKS: u8 = 20;
const FOLLOW_RANGE: f64 = 30.0;
const WAKE_CACHE_LIFETIME: u64 = 20 * 60;
const WAKE_FLAGS: u32 = goal_control::MOVE | goal_control::LOOK | goal_control::JUMP;

static TAGS: OnceLock<Tags> = OnceLock::new();
static TARGET_RULES: OnceLock<GoalControl> = OnceLock::new();
struct Wake {
    ticks: u8,
    last_tick: u64,
}

static WAKING: Mutex<Option<HashMap<[u8; 16], Wake>>> = Mutex::new(None);

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = TAGS.set(moddedmc_api::tags::require()?);
    let _ = TARGET_RULES.set(moddedmc_api::mob_ai::require_goal_control()?);
    moddedmc_api::effects::require()?.require_effect_veto()
}

fn sleeping(mob: Entity<'_>) -> bool {
    MOBS.get().and_then(|mobs| mobs.state(mob)).as_deref() == Some(SLEEPING)
}

pub fn spawned_from_structure(mob: Entity<'_>, nbt: &[u8]) {
    if let Some(mobs) = MOBS.get()
        && fastnbt::from_bytes::<HashMap<String, Value>>(nbt)
            .is_ok_and(|fields| fields.get("is_Sleep") == Some(&Value::Byte(1)))
    {
        mobs.set_state(mob, SLEEPING);
    }
}

pub fn damage_allowed(damage: &str, mob: Entity<'_>) -> bool {
    damage != "minecraft:fall"
        && (!sleeping(mob)
            || TAGS.get().is_some_and(|tags| {
                tags.contains("damage_type", "minecraft:bypasses_invulnerability", damage)
            }))
}

fn effect_allowed(_: World<'_>, mob: Entity<'_>, _: &str, _: i32, _: u8) -> bool {
    !sleeping(mob)
}

fn nearby_target(world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(entities), Some(mobs), Some(rules), Some(own)) =
        (ENTITIES.get(), MOBS.get(), TARGET_RULES.get(), mob.view())
    else {
        return false;
    };
    let mut closest: Option<(u8, f64)> = None;
    let min = own.position.map(|axis| axis - FOLLOW_RANGE);
    let max = own.position.map(|axis| axis + FOLLOW_RANGE);
    for id in entities.entities_matching(world, min, max, mob.id(), 0) {
        let candidate = entities
            .with_entity(world, id, |actor| {
                let view = actor.view()?;
                if actor.flags() & ENTITY_ALIVE == 0 || view.kind & ENTITY_LIVING == 0 {
                    return None;
                }
                let priority = if view.kind & ENTITY_PLAYER != 0 {
                    2
                } else {
                    match (mobs.kind(actor), crate::vanilla_type_path(actor.type_id())) {
                        (None, "iron_golem") => 3,
                        (None, "snow_golem") | (Some("legendary_monsters:cloud_golem"), _) => 4,
                        _ => return None,
                    }
                };
                let distance = own
                    .position
                    .into_iter()
                    .zip(view.position)
                    .map(|(a, b)| (a - b).powi(2))
                    .sum::<f64>();
                if distance >= FOLLOW_RANGE * FOLLOW_RANGE {
                    return None;
                }
                let flags = rules.target_predicates(mob, id);
                let required =
                    native_target_predicate::CAN_ATTACK | native_target_predicate::LINE_OF_SIGHT;
                (flags & required == required).then_some((priority, distance))
            })
            .flatten();
        if let Some(candidate) = candidate
            && closest.is_none_or(|previous| candidate < previous)
        {
            closest = Some(candidate);
        }
    }
    closest.is_some_and(|(_, distance)| distance < WAKE_RANGE * WAKE_RANGE)
}

pub const fn owns_goal(key: u64) -> bool {
    matches!(key, WAKE | SLEEP_IDLE)
}

fn hold_position(mob: Entity<'_>) {
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
    }
    if let Some(view) = mob.view() {
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion: [0.0, view.motion[1], 0.0],
            ..EntityChange::default()
        });
    }
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    if key == SLEEP_IDLE {
        if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
            return sleeping(mob);
        }
        if matches!(phase, goal_phase::START | goal_phase::TICK) {
            hold_position(mob);
        }
        return false;
    }
    if phase == goal_phase::CAN_START {
        return sleeping(mob) && nearby_target(world, mob);
    }
    let Some(uuid) = MOBS.get().and_then(|mobs| mobs.uuid(mob)) else {
        return false;
    };
    let now = moddedmc_api::tick_count();
    // The release saves is_Sleep during the animation, then wakes from the start after reload.
    let mut waking = WAKING.lock().unwrap_or_else(PoisonError::into_inner);
    let timers = waking.get_or_insert_default();
    match phase {
        goal_phase::CONTINUE => timers
            .get(&uuid)
            .is_some_and(|wake| wake.ticks < WAKE_TICKS),
        goal_phase::START => {
            timers.retain(|_, wake| now.saturating_sub(wake.last_tick) <= WAKE_CACHE_LIFETIME);
            timers.insert(
                uuid,
                Wake {
                    ticks: 0,
                    last_tick: now,
                },
            );
            false
        }
        goal_phase::TICK => {
            if let Some(wake) = timers.get_mut(&uuid) {
                wake.ticks = wake.ticks.saturating_add(1);
                wake.last_tick = now;
            }
            false
        }
        goal_phase::STOP => {
            let finished = timers
                .remove(&uuid)
                .is_some_and(|wake| wake.ticks >= WAKE_TICKS);
            drop(waking);
            if finished && let Some(mobs) = MOBS.get() {
                mobs.set_state(mob, AWAKE);
            }
            false
        }
        _ => false,
    }
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let ai = MOB_AI.get().ok_or(missing)?;
    for (key, priority) in [(WAKE, 0), (SLEEP_IDLE, 1)] {
        ai.add_goal(
            registry,
            &Goal {
                kind: ID,
                key,
                priority,
                controls: WAKE_FLAGS,
            },
        )?;
    }
    let structures = moddedmc_api::mobs::require_structure_mobs().map_err(|_| missing)?;
    structures.on_load(registry, ID, crate::encounters::structure_init)?;
    EFFECTS
        .get()
        .ok_or(missing)?
        .on_effect(registry, ID, effect_allowed)
}
