//! Ancient Guardian lifecycle and goals from Legendary Monsters 2.2.4.

pub(crate) mod combat;

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    entities::{
        DimensionTravel, ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER, EntitiesExtension, Entity,
        EntityChange, SET_MOTION,
    },
    mob_ai::{
        Goal, GoalControl, MobAiExtension, goal_control, goal_phase, native_target_predicate,
    },
    mobs::MobHealth,
    tags::Tags,
};

use crate::{EFFECTS, ENTITIES, MOB_AI, MOBS};

pub const ID: &str = "legendary_monsters:ancient_guardian";
const SLEEPING: &[u8] = b"LMG\x01";
const AWAKE: &[u8] = b"LMG\x00";
const WAKE: u64 = 0x4c4d_9000;
const SLEEP_IDLE: u64 = 0x4c4d_9001;
const TARGET: u64 = 0x4c4d_9002;
const CHASE: u64 = 0x4c4d_9003;
const LIFECYCLE: u64 = 0x4c4d_9004;
const WAKE_RANGE: f64 = 15.0;
const WAKE_TICKS: u8 = 20;
const FOLLOW_RANGE: f64 = 30.0;
const HOME: &str = "legendary_monsters:guardian_home";
const DAMAGE_CAP: f32 = 21.0;
const CHEESE_HEIGHT: f64 = 4.0;
const INACTIVE_TICKS: u16 = 260;
const RETURN_TICKS: u8 = 100;
const HEAL_DELAY: u8 = 60;
const HEAL_INTERVAL: u32 = 15;
const HEAL_AMOUNT: f32 = 20.0;
const ACTIVATED_SPEED: f64 = 0.1;
const CHASE_SPEED: f64 = 3.0;
const CACHE_LIFETIME: u64 = 20 * 60 * 5;
const WAKE_FLAGS: u32 = goal_control::MOVE | goal_control::LOOK | goal_control::JUMP;

static TAGS: OnceLock<Tags> = OnceLock::new();
static TARGET_RULES: OnceLock<GoalControl> = OnceLock::new();
static HEALTH: OnceLock<MobHealth> = OnceLock::new();
static TRAVEL: OnceLock<DimensionTravel> = OnceLock::new();
struct Wake {
    ticks: u8,
    last_tick: u64,
}

static WAKING: Mutex<Option<HashMap<[u8; 16], Wake>>> = Mutex::new(None);

struct Lifecycle {
    id: i32,
    home: [f64; 3],
    last_tick: u64,
    age: u32,
    inactivity: u16,
    return_delay: u8,
    heal_delay: u8,
    chasing: bool,
    repath: u64,
    retaliation: Option<i32>,
    target_priority: u8,
    unseen: u8,
    combat: combat::Combat,
}

#[derive(Default)]
struct Lifecycles {
    entries: HashMap<[u8; 16], Lifecycle>,
    clean_after: u64,
}

static LIFECYCLES: Mutex<Option<Lifecycles>> = Mutex::new(None);

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = TAGS.set(moddedmc_api::tags::require()?);
    let _ = TARGET_RULES.set(moddedmc_api::mob_ai::require_goal_control()?);
    moddedmc_api::entities::require()?.require_extension(EntitiesExtension::Data)?;
    moddedmc_api::mob_ai::require()?.require_extension(MobAiExtension::DamageSource)?;
    let health = moddedmc_api::mobs::require_health()?;
    health.require_attributes()?;
    let _ = HEALTH.set(health);
    let _ = TRAVEL.set(moddedmc_api::entities::require_dimension_travel()?);
    combat::require()?;
    moddedmc_api::effects::require()?.require_effect_veto()
}

pub(crate) fn sleeping(mob: Entity<'_>) -> bool {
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

pub fn damage_allowed(world: World<'_>, mob: Entity<'_>, damage: &str, amount: f32) -> bool {
    let bypass = TAGS.get().is_some_and(|tags| {
        tags.contains("damage_type", "minecraft:bypasses_invulnerability", damage)
    });
    if matches!(damage, "minecraft:fall" | "minecraft:in_wall")
        || sleeping(mob) && !bypass
        || target(world, mob).is_some_and(|(_, target)| {
            mob.view()
                .is_some_and(|own| (target[1] - own.position[1]).abs() >= CHEESE_HEIGHT)
        })
    {
        return false;
    }
    if let (Some(entities), Some((attacker, direct))) = (
        ENTITIES.get(),
        MOB_AI.get().and_then(|ai| ai.damage_source()),
    ) {
        let immune = entities.with_entity(world, direct, |source| {
            matches!(
                crate::vanilla_type_path(source.type_id()),
                "arrow"
                    | "spectral_arrow"
                    | "trident"
                    | "potion"
                    | "splash_potion"
                    | "lingering_potion"
                    | "area_effect_cloud"
            )
        });
        if immune == Some(true) {
            return false;
        }
        if attacker >= 0 && world.random_int(2) == Some(0) {
            entities.with_entity(world, attacker, |source| {
                source.hurt("minecraft:cactus", 6.0)
            });
        }
    }
    bypass || amount <= DAMAGE_CAP || mob.set_incoming_damage(DAMAGE_CAP) == Some(true)
}

fn closest_target(
    world: World<'_>,
    mob: Entity<'_>,
    eligible: impl Fn(u8) -> bool,
) -> Option<(u8, f64, i32)> {
    let (Some(entities), Some(mobs), Some(rules), Some(own)) =
        (ENTITIES.get(), MOBS.get(), TARGET_RULES.get(), mob.view())
    else {
        return None;
    };
    let mut closest = None;
    let mut min = own.position.map(|axis| axis - FOLLOW_RANGE);
    let mut max = own.position.map(|axis| axis + FOLLOW_RANGE);
    min[1] = own.position[1] - 4.0;
    max[1] = own.position[1] + 4.0;
    for id in entities.entities_matching(
        world,
        min,
        max,
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING
            | moddedmc_api::entities::ENTITY_PUSH_IGNORED
            | moddedmc_api::abi::ENTITY_NON_LIVING,
    ) {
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
                        (None, "snow_golem") => 4,
                        (Some("legendary_monsters:cloud_golem"), _) => 5,
                        _ => return None,
                    }
                };
                if !eligible(priority) {
                    return None;
                }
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
                (flags & required == required).then_some((priority, distance, id))
            })
            .flatten();
        if let Some(candidate) = candidate
            && closest.is_none_or(|previous| candidate < previous)
        {
            closest = Some(candidate);
        }
    }
    closest
}

fn first_home(mob: Entity<'_>, position: [f64; 3]) -> [f64; 3] {
    let block = mob
        .data(HOME)
        .and_then(|bytes| fastnbt::from_bytes::<HashMap<String, [i32; 3]>>(&bytes).ok())
        .and_then(|fields| fields.get("pos").copied())
        .unwrap_or_else(|| {
            let block = position.map(|axis| axis.floor() as i32);
            if let Ok(bytes) = fastnbt::to_bytes(&HashMap::from([("pos", block)])) {
                mob.set_data(HOME, &bytes);
            }
            block
        });
    let [x, y, z] = block.map(f64::from);
    [x + 0.5, y, z + 0.5]
}

fn with_lifecycle<T>(mob: Entity<'_>, action: impl FnOnce(&mut Lifecycle) -> T) -> Option<T> {
    let uuid = MOBS.get()?.uuid(mob)?;
    let now = moddedmc_api::tick_count();
    let id = mob.id();
    let mut all = LIFECYCLES.lock().unwrap_or_else(PoisonError::into_inner);
    let cache = all.get_or_insert_default();
    if now >= cache.clean_after {
        cache
            .entries
            .retain(|_, state| now.saturating_sub(state.last_tick) <= CACHE_LIFETIME);
        cache.clean_after = now.saturating_add(CACHE_LIFETIME);
    }
    if let Some(state) = cache.entries.get_mut(&uuid)
        && state.id == id
    {
        state.last_tick = now;
        return Some(action(state));
    }
    drop(all);
    let home = first_home(mob, mob.view()?.position);
    let combat = combat::Combat::load(mob);
    let mut all = LIFECYCLES.lock().unwrap_or_else(PoisonError::into_inner);
    let cache = all.get_or_insert_default();
    let state = cache
        .entries
        .entry(uuid)
        .insert_entry(Lifecycle {
            id,
            home,
            last_tick: now,
            age: 0,
            inactivity: INACTIVE_TICKS,
            return_delay: RETURN_TICKS,
            heal_delay: HEAL_DELAY,
            chasing: false,
            repath: 0,
            retaliation: None,
            target_priority: u8::MAX,
            unseen: 0,
            combat,
        })
        .into_mut();
    Some(action(state))
}

fn target(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    let id = MOB_AI.get()?.target(mob)?;
    ENTITIES
        .get()?
        .with_entity(world, id, |actor| {
            (actor.flags() & ENTITY_ALIVE != 0).then_some((id, actor.view()?.position))
        })
        .flatten()
}

fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

fn select_target(world: World<'_>, mob: Entity<'_>) {
    let (Some(ai), Some(rules)) = (MOB_AI.get(), TARGET_RULES.get()) else {
        return;
    };
    if sleeping(mob) {
        return;
    }
    let Some(own) = mob.view() else { return };
    if let Some((id, timestamp)) = ai.last_hurt_by(mob)
        && rules.target_predicates(mob, id) & native_target_predicate::CAN_ATTACK != 0
        && with_lifecycle(mob, |state| state.retaliation != Some(timestamp)) == Some(true)
        && ai.set_target(world, mob, Some(id))
    {
        with_lifecycle(mob, |state| {
            state.retaliation = Some(timestamp);
            state.target_priority = 1;
            state.unseen = 0;
        });
        return;
    }
    let current = target(world, mob).filter(|(id, at)| {
        let flags = rules.target_predicates(mob, *id);
        if flags & native_target_predicate::CAN_ATTACK == 0
            || distance_squared(own.position, *at) > FOLLOW_RANGE * FOLLOW_RANGE
        {
            return false;
        }
        with_lifecycle(mob, |state| {
            if flags & native_target_predicate::LINE_OF_SIGHT != 0 {
                state.unseen = 0;
            } else {
                state.unseen = state.unseen.saturating_add(1);
            }
            state.unseen <= 60
        }) == Some(true)
    });
    let priority = if current.is_some() {
        with_lifecycle(mob, |state| state.target_priority).unwrap_or(u8::MAX)
    } else {
        if ai.target(mob).is_some() {
            ai.set_target(world, mob, None);
        }
        u8::MAX
    };
    let searches =
        [2, 3, 4, 5].map(|candidate| candidate < priority && world.random_int(10) == Some(0));
    if searches.into_iter().any(|search| search)
        && let Some((next, _, id)) =
            closest_target(world, mob, |candidate| searches[usize::from(candidate - 2)])
        && ai.set_target(world, mob, Some(id))
    {
        with_lifecycle(mob, |state| {
            state.target_priority = next;
            state.unseen = 0;
        });
    }
}

fn chase(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    match phase {
        goal_phase::CAN_START => !sleeping(mob) && target(world, mob).is_some(),
        goal_phase::CONTINUE => target(world, mob).is_some() && ai.navigating(mob),
        goal_phase::START => ai.set_aggressive(mob, true),
        goal_phase::STOP => {
            ai.stop(mob);
            ai.set_aggressive(mob, false);
            false
        }
        goal_phase::TICK => {
            if let Some((_, at)) = target(world, mob) {
                ai.look_at(mob, at);
                let now = moddedmc_api::tick_count();
                if with_lifecycle(mob, |state| now >= state.repath) == Some(true) {
                    let delay = 4 + world.random_int(7).unwrap_or_default() as u64;
                    let far = mob.view().is_some_and(|own| {
                        distance_squared(own.position, at) > FOLLOW_RANGE * FOLLOW_RANGE
                    });
                    let additional = if far {
                        if !ai.navigating(mob) && !ai.walk_to(mob, at, 1.0) {
                            5
                        } else {
                            0
                        }
                    } else {
                        ai.walk_to(mob, at, CHASE_SPEED);
                        0
                    };
                    with_lifecycle(mob, |state| {
                        state.repath = now.saturating_add(delay + additional)
                    });
                }
            }
            false
        }
        _ => false,
    }
}

fn lifecycle(world: World<'_>, mob: Entity<'_>) {
    let (Some(mobs), Some(attributes), Some(view)) = (MOBS.get(), HEALTH.get(), mob.view()) else {
        return;
    };
    let engaged = target(world, mob).is_some();
    let asleep = sleeping(mob);
    let Some((heal, return_home, speed, stun_changed)) = with_lifecycle(mob, |state| {
        state.age = state.age.wrapping_add(1);
        let stun_changed = state.combat.advance_cooldowns();
        if engaged {
            state.inactivity = INACTIVE_TICKS;
            state.heal_delay = HEAL_DELAY;
        } else if !asleep && state.combat.is_idle() {
            state.heal_delay = state.heal_delay.saturating_sub(1);
        }
        state.inactivity = state.inactivity.saturating_sub(1);
        let center = [state.home[0], state.home[1] + 0.5, state.home[2]];
        let outside = distance_squared(center, view.position) >= WAKE_RANGE * WAKE_RANGE;
        if state.inactivity == 0 && outside {
            state.return_delay = state.return_delay.saturating_sub(1);
        }
        if !engaged {
            state.inactivity = state.inactivity.saturating_sub(1);
        }
        let home = if outside && state.inactivity == 0 && state.return_delay == 0 {
            state.return_delay = RETURN_TICKS;
            Some(state.home)
        } else {
            None
        };
        let heal = !engaged && state.heal_delay == 0 && state.age.is_multiple_of(HEAL_INTERVAL);
        let speed =
            (state.chasing != engaged).then_some(if engaged { ACTIVATED_SPEED } else { 0.0 });
        state.chasing = engaged;
        (heal, home, speed, stun_changed)
    }) else {
        return;
    };
    if let Some(stun) = stun_changed {
        combat::save_stun(mob, stun);
    }
    if let Some(speed) = speed {
        attributes.set_attribute(mob, "minecraft:movement_speed", speed);
    }
    if let Some((health, max)) = mobs.health(mob) {
        if health < max * 0.5 && mob.attribute_value("minecraft:armor") == Some(13.0) {
            attributes.set_attribute(mob, "minecraft:armor", 20.0);
        }
        if heal && health < max {
            mobs.heal(mob, HEAL_AMOUNT);
        }
    }
    if let (Some(home), Some(travel), Some(dimension)) =
        (return_home, TRAVEL.get(), world.dimension_id())
    {
        // The home can be outside this entity island and in an unloaded chunk.
        travel.teleport(mob, dimension, home, view.yaw, view.pitch, |_| {});
    }
}

pub const fn owns_goal(key: u64) -> bool {
    matches!(
        key,
        WAKE | SLEEP_IDLE | TARGET | CHASE | LIFECYCLE | combat::ATTACK
    )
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
    match key {
        LIFECYCLE | TARGET => {
            if phase == goal_phase::TICK {
                if key == LIFECYCLE {
                    lifecycle(world, mob);
                } else {
                    select_target(world, mob);
                }
            }
            return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
        }
        CHASE => return chase(phase, world, mob),
        combat::ATTACK => return combat::goal(phase, world, mob),
        _ => {}
    }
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
        return sleeping(mob)
            && closest_target(world, mob, |_| true)
                .is_some_and(|(_, distance, _)| distance < WAKE_RANGE * WAKE_RANGE);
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
            timers.retain(|_, wake| now.saturating_sub(wake.last_tick) <= CACHE_LIFETIME);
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
    for (key, priority, controls) in [
        (WAKE, 0, WAKE_FLAGS),
        (SLEEP_IDLE, 1, WAKE_FLAGS),
        (TARGET, 1, goal_control::TARGET),
        (CHASE, 2, goal_control::MOVE | goal_control::LOOK),
        (LIFECYCLE, 0, 0),
        (combat::ATTACK, 1, WAKE_FLAGS),
    ] {
        ai.add_goal(
            registry,
            &Goal {
                kind: ID,
                key,
                priority,
                controls,
            },
        )?;
    }
    let structures = moddedmc_api::mobs::require_structure_mobs().map_err(|_| missing)?;
    structures.on_load(registry, ID, crate::encounters::structure_init)?;
    combat::register(registry)?;
    EFFECTS
        .get()
        .ok_or(missing)?
        .on_effect(registry, ID, crate::encounters::effect_allowed)
}
