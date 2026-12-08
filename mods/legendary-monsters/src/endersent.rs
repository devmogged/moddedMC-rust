//! Chorusent goals, defense and teleport attacks from Legendary Monsters 2.2.4.

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{BLOCK_STEP_SOUND, UNLOADED_STATE},
    content::World,
    entities::{ENTITY_ALIVE, ENTITY_BLOCKING, ENTITY_LIVING, ENTITY_PLAYER, Entity},
    mob_ai::{Goal, GoalControl, goal_control, goal_phase, native_target_predicate},
    tags::Tags,
};

use crate::{
    CONTENT, EFFECTS, ENTITIES, MOB_AI, MOBS, ancient_guardian::combat, haunted_guard, wilds,
};

pub const ID: &str = "legendary_monsters:endersent";
const SLEEPING: &[u8] = b"LME\x01";
const AWAKE: &[u8] = b"LME\x00";
const TARGET: u64 = 0x4c4d_9100;
const WAKE: u64 = 0x4c4d_9101;
const SLEEP: u64 = 0x4c4d_9102;
const ATTACK: u64 = 0x4c4d_9103;
const CHASE: u64 = 0x4c4d_9104;
const FOLLOW: f64 = 30.0;
const WAKE_DISTANCE: f64 = 15.0;
const WAKE_TICKS: u8 = 20;
const ATTACK_TICKS: u8 = 45;
const DEATH_TICKS: u8 = 60;
const EXPERIENCE_REWARD: u32 = 40;
const ATTACK_FLAGS: u32 = goal_control::MOVE | goal_control::LOOK | goal_control::JUMP;
const CACHE_TICKS: u64 = 20 * 60 * 5;

static RULES: OnceLock<GoalControl> = OnceLock::new();
static TAGS: OnceLock<Tags> = OnceLock::new();

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Attack {
    #[default]
    Idle,
    Heavy,
    Light,
    Swipe,
    Teleport,
}

#[derive(Default)]
struct State {
    pending: Attack,
    attack: Attack,
    frame: u8,
    wake: u8,
    heavy: u8,
    light: u8,
    teleport: u8,
    destination: Option<[f64; 3]>,
    repath: u64,
    retaliation_tick: Option<i32>,
    target_priority: u8,
    unseen: u8,
}

#[derive(Default)]
struct Cache {
    mobs: HashMap<([u8; 16], i32), (u64, State)>,
    cleanup: u64,
}

static STATES: Mutex<Option<Cache>> = Mutex::new(None);

fn with_state<T>(mob: Entity<'_>, action: impl FnOnce(&mut State) -> T) -> Option<T> {
    let key = (MOBS.get()?.uuid(mob)?, mob.id());
    let tick = moddedmc_api::tick_count();
    let mut states = STATES.lock().unwrap_or_else(PoisonError::into_inner);
    let cache = states.get_or_insert_default();
    if tick >= cache.cleanup {
        cache
            .mobs
            .retain(|_, (last, _)| tick.saturating_sub(*last) <= CACHE_TICKS);
        cache.cleanup = tick.saturating_add(CACHE_TICKS);
    }
    let (last, state) = cache.mobs.entry(key).or_default();
    *last = tick;
    Some(action(state))
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = RULES.set(moddedmc_api::mob_ai::require_goal_control()?);
    let _ = TAGS.set(moddedmc_api::tags::require()?);
    moddedmc_api::mobs::require_policies()?;
    moddedmc_api::mobs::require_health()?.require_death_animation()?;
    moddedmc_api::effects::require()?.require_mob_sounds()?;
    moddedmc_api::entities::require()?
        .require_extension(moddedmc_api::entities::EntitiesExtension::ProjectileIdentity)
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(health) = moddedmc_api::mobs::require_health() {
        health.set_death_animation_ticks(mob, DEATH_TICKS);
    }
}

pub fn sleeping(mob: Entity<'_>) -> bool {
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

fn air(world: World<'_>, pos: Pos) -> Option<bool> {
    let mut state = UNLOADED_STATE;
    if !world.read(&[pos], std::slice::from_mut(&mut state)) || state == UNLOADED_STATE {
        return None;
    }
    let content = CONTENT.get()?;
    Some(
        ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"]
            .into_iter()
            .any(|id| content.state(id) == Some(state)),
    )
}

fn dodge(world: World<'_>, mob: Entity<'_>) {
    let Some(view) = mob.view() else { return };
    let [x, y, z] = view.position;
    for _ in 0..10 {
        let (Some(dx), Some(dz)) = (world.random_double(), world.random_double()) else {
            return;
        };
        let to = [x + (dx - 0.5) * 14.0, y, z + (dz - 0.5) * 14.0];
        let [x, y, z] = to.map(|part| part.floor() as i32);
        if air(world, Pos { x, y, z }) == Some(true)
            && air(world, Pos { x, y: y - 1, z }) == Some(false)
        {
            mob.set_position(to);
            break;
        }
    }
}

pub fn damage_allowed(world: World<'_>, mob: Entity<'_>, damage: &str) -> bool {
    let Some(mobs) = MOBS.get() else { return false };
    if let (Some(entities), Some((_, direct))) = (
        ENTITIES.get(),
        MOB_AI.get().and_then(|ai| ai.damage_source()),
    ) && direct >= 0
        && entities
            .with_entity(world, direct, |source| source.is_projectile())
            .flatten()
            == Some(true)
    {
        dodge(world, mob);
        return false;
    }
    if matches!(
        damage,
        "minecraft:in_fire" | "minecraft:trident" | "minecraft:fall" | "minecraft:in_wall"
    ) {
        return false;
    }
    let hidden = with_state(mob, |state| {
        state.attack == Attack::Teleport && (21..=26).contains(&state.frame)
    }) == Some(true);
    let bypass = TAGS.get().is_some_and(|tags| {
        tags.contains("damage_type", "minecraft:bypasses_invulnerability", damage)
    });
    (!(sleeping(mob) || hidden) || bypass) && mobs.passengers(mob).is_empty()
}

fn priority(entity: Entity<'_>, kind: Option<&str>) -> Option<u8> {
    if entity.view()?.kind & ENTITY_PLAYER != 0 {
        return Some(2);
    }
    match (kind, crate::vanilla_type_path(entity.type_id())) {
        (
            Some(
                "legendary_monsters:wandering_eye"
                | "legendary_monsters:flame_drifter"
                | "legendary_monsters:flameborn_guard"
                | "legendary_monsters:flameborn_warrior",
            ),
            _,
        ) => Some(1),
        (None, "iron_golem") => Some(3),
        (None, "snow_golem") => Some(4),
        _ => None,
    }
}

fn distance_squared(from: [f64; 3], to: [f64; 3]) -> f64 {
    from.into_iter()
        .zip(to)
        .map(|(from, to)| (to - from).powi(2))
        .sum()
}

fn select_target(world: World<'_>, mob: Entity<'_>) {
    let (Some(ai), Some(entities), Some(rules), Some(mobs), Some(own)) = (
        MOB_AI.get(),
        ENTITIES.get(),
        RULES.get(),
        MOBS.get(),
        mob.view(),
    ) else {
        return;
    };
    if let Some((id, stamp)) = ai.last_hurt_by(mob)
        && rules.target_predicates(mob, id) & native_target_predicate::CAN_ATTACK != 0
        && with_state(mob, |state| state.retaliation_tick != Some(stamp)) == Some(true)
        && ai.set_target(world, mob, Some(id))
    {
        with_state(mob, |state| {
            state.retaliation_tick = Some(stamp);
            state.target_priority = 1;
            state.unseen = 0;
        });
        return;
    }
    let current = haunted_guard::target(world, mob).is_some_and(|(id, at)| {
        let flags = rules.target_predicates(mob, id);
        if flags & native_target_predicate::CAN_ATTACK == 0
            || distance_squared(own.position, at) > FOLLOW * FOLLOW
        {
            return false;
        }
        with_state(mob, |state| {
            if flags & native_target_predicate::LINE_OF_SIGHT != 0 {
                state.unseen = 0;
            } else {
                state.unseen = state.unseen.saturating_add(1);
            }
            state.unseen <= 60
        }) == Some(true)
    });
    let rank = if current {
        with_state(mob, |state| state.target_priority).unwrap_or(u8::MAX)
    } else {
        if ai.target(mob).is_some() {
            ai.set_target(world, mob, None);
        }
        u8::MAX
    };
    let searches = [1, 2, 3, 4].map(|level| level < rank && world.random_int(10) == Some(0));
    if !searches.iter().any(|&search| search) {
        return;
    }
    let min = own.position.map(|axis| axis - FOLLOW);
    let max = own.position.map(|axis| axis + FOLLOW);
    let mut closest = None;
    for id in entities.entities_matching(world, min, max, mob.id(), 0) {
        let candidate = entities
            .with_entity(world, id, |actor| {
                let rank = priority(actor, mobs.kind(actor))?;
                let at = actor.view()?.position;
                let range = distance_squared(own.position, at);
                let required =
                    native_target_predicate::CAN_ATTACK | native_target_predicate::LINE_OF_SIGHT;
                (searches[usize::from(rank - 1)]
                    && (rank == 2 || (at[1] - own.position[1]).abs() <= 4.0)
                    && range < FOLLOW * FOLLOW
                    && rules.target_predicates(mob, id) & required == required)
                    .then_some((rank, range, id))
            })
            .flatten();
        if let Some(candidate) = candidate
            && closest.is_none_or(|previous| candidate < previous)
        {
            closest = Some(candidate);
        }
    }
    if let Some((rank, _, id)) = closest
        && ai.set_target(world, mob, Some(id))
    {
        with_state(mob, |state| {
            state.target_priority = rank;
            state.unseen = 0;
        });
    }
}

fn hold(mob: Entity<'_>) {
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
    }
    if let Some(view) = mob.view() {
        combat::motion(mob, [0.0, view.motion[1], 0.0]);
    }
}

fn wake(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    match phase {
        goal_phase::CAN_START => {
            sleeping(mob)
                && mob.view().is_some_and(|own| {
                    haunted_guard::target(world, mob).is_some_and(|(_, at)| {
                        distance_squared(own.position, at) < WAKE_DISTANCE * WAKE_DISTANCE
                    })
                })
        }
        goal_phase::CONTINUE => with_state(mob, |state| state.wake < WAKE_TICKS) == Some(true),
        goal_phase::START => {
            if let Some(mobs) = MOBS.get() {
                mobs.set_state(mob, AWAKE);
            }
            with_state(mob, |state| state.wake = 0);
            hold(mob);
            false
        }
        goal_phase::TICK => {
            with_state(mob, |state| state.wake = state.wake.saturating_add(1));
            false
        }
        _ => false,
    }
}

fn choose(world: World<'_>, distance: f64, heavy: u8, light: u8, teleport: u8) -> Attack {
    if distance < 5.0 {
        if world.random_int(40).is_some_and(|roll| roll < 16) && heavy == 0 {
            Attack::Heavy
        } else if world.random_int(50).is_some_and(|roll| roll < 16) && light == 0 {
            Attack::Light
        } else {
            Attack::Swipe
        }
    } else if distance < 12.0 && world.random_int(20).is_some_and(|roll| roll < 9) && teleport == 0
    {
        Attack::Teleport
    } else {
        Attack::Idle
    }
}

fn attack(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    match phase {
        goal_phase::CAN_START if !sleeping(mob) => {
            let (Some(own), Some((_, at)), Some((heavy, light, teleport))) = (
                mob.view(),
                haunted_guard::target(world, mob),
                with_state(mob, |state| (state.heavy, state.light, state.teleport)),
            ) else {
                return false;
            };
            let next = choose(
                world,
                distance_squared(own.position, at).sqrt(),
                heavy,
                light,
                teleport,
            );
            with_state(mob, |state| state.pending = next);
            next != Attack::Idle
        }
        goal_phase::CONTINUE => {
            with_state(mob, |state| {
                state.attack != Attack::Idle && state.frame < ATTACK_TICKS
            }) == Some(true)
        }
        goal_phase::START => {
            with_state(mob, |state| {
                state.attack = state.pending;
                state.frame = 0;
                state.destination = None;
            });
            false
        }
        goal_phase::TICK => {
            attack_frame(world, mob);
            false
        }
        goal_phase::STOP => {
            with_state(mob, |state| {
                match state.attack {
                    Attack::Heavy => state.heavy = 60,
                    Attack::Light => state.light = 60,
                    Attack::Teleport => state.teleport = 160,
                    _ => {}
                }
                state.attack = Attack::Idle;
                state.destination = None;
            });
            false
        }
        _ => false,
    }
}

fn attack_frame(world: World<'_>, mob: Entity<'_>) {
    let (Some(own), Some((attack, frame, destination))) = (
        mob.view(),
        with_state(mob, |state| {
            let frame = state.frame;
            state.frame = frame.saturating_add(1);
            (state.attack, frame, state.destination)
        }),
    ) else {
        return;
    };
    let current = haunted_guard::target(world, mob);
    let look_until = match attack {
        Attack::Teleport => 30,
        Attack::Swipe => 64,
        _ => 15,
    };
    if frame < look_until
        && let Some((_, at)) = current
    {
        combat::face(mob, own.position, at);
    }
    match (attack, frame) {
        (Attack::Teleport, 1) => play(
            world,
            own.position,
            "legendary_monsters:endersent_tp_hit",
            2.0,
        ),
        (Attack::Teleport, 7) => {
            with_state(mob, |state| {
                state.destination = current.map(|(_, at)| at.map(|axis| f64::from(axis as f32)))
            });
        }
        (Attack::Teleport, 20) if current.is_some() => {
            if let Some(at) = destination {
                mob.set_position(at);
            }
        }
        (_, 26) => {
            if attack != Attack::Teleport {
                play(
                    world,
                    own.position,
                    "legendary_monsters:endersent_attack",
                    1.0,
                );
            }
            let Some(view) = mob.view() else { return };
            let (radius, arc, damage) = match attack {
                Attack::Teleport => (5.0, 140.0, 12.0),
                Attack::Swipe => (7.0, 120.0, 15.0),
                _ => (7.0, 120.0, 12.0),
            };
            sweep(
                world,
                mob,
                view.position,
                view.body_yaw,
                radius,
                arc,
                damage,
            );
        }
        (Attack::Heavy | Attack::Light | Attack::Swipe, 29) => dodge(world, mob),
        _ => {}
    }
}

fn sweep(
    world: World<'_>,
    mob: Entity<'_>,
    from: [f64; 3],
    yaw: f32,
    radius: f64,
    arc: f64,
    damage: f32,
) {
    let (Some(entities), Some(mobs), Some(ai), Some(own)) =
        (ENTITIES.get(), MOBS.get(), MOB_AI.get(), mob.body())
    else {
        return;
    };
    let extent = [radius, 4.0, radius];
    let min = std::array::from_fn(|i| own.min[i] - extent[i]);
    let max = std::array::from_fn(|i| own.max[i] + extent[i]);
    for id in entities.entities_matching(world, min, max, mob.id(), 0) {
        entities.with_entity(world, id, |actor| {
            let (Some(view), Some(body)) = (actor.view(), actor.body()) else {
                return;
            };
            if view.kind & ENTITY_LIVING == 0
                || actor.flags() & ENTITY_ALIVE == 0
                || matches!(mobs.kind(actor), Some(ID | wilds::CHORUSLING))
                || mobs.allied(mob, actor)
            {
                return;
            }
            let [x, y, z] = std::array::from_fn(|i| view.position[i] - from[i]);
            let flat = x.hypot(z);
            let width = body.max[0] - body.min[0];
            let relative = (z.atan2(x).to_degrees() - 90.0).rem_euclid(360.0)
                - f64::from(yaw).rem_euclid(360.0);
            let angle = arc * 0.5;
            if y > 4.0
                || flat.hypot(y) > radius + width * 0.5
                || !((flat <= radius && relative.abs() <= angle) || relative.abs() >= 360.0 - angle)
            {
                return;
            }
            if actor.flags() & ENTITY_BLOCKING == 0 && world.random_int(2) == Some(0) {
                actor.add_effect(wilds::CHORUS_INFECTION, 40, 2, false, true);
            }
            ai.attack(world, mob, id, damage);
            combat::motion(actor, [0.0, 0.25, 0.0]);
            if view.kind & ENTITY_PLAYER != 0 && actor.flags() & ENTITY_BLOCKING != 0 {
                combat::disable_shield(actor, 40);
            }
        });
    }
}

fn play(world: World<'_>, at: [f64; 3], sound: &str, volume: f32) {
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(world, at, sound, 5, volume, 1.0);
    }
}

fn chase(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    match phase {
        goal_phase::CAN_START => !sleeping(mob) && haunted_guard::target(world, mob).is_some(),
        goal_phase::CONTINUE => haunted_guard::target(world, mob).is_some() && ai.navigating(mob),
        goal_phase::START => ai.set_aggressive(mob, true),
        goal_phase::STOP => {
            ai.stop(mob);
            ai.set_aggressive(mob, false);
            false
        }
        goal_phase::TICK => {
            if let Some((_, at)) = haunted_guard::target(world, mob) {
                ai.look_at(mob, at);
                let tick = moddedmc_api::tick_count();
                if with_state(mob, |state| tick >= state.repath) == Some(true) {
                    ai.walk_to(mob, at, 3.0);
                    let delay = 4 + world.random_int(7).unwrap_or_default() as u64;
                    with_state(mob, |state| state.repath = tick.saturating_add(delay));
                }
            }
            false
        }
        _ => false,
    }
}

pub const fn owns_goal(key: u64) -> bool {
    matches!(key, TARGET | WAKE | SLEEP | ATTACK | CHASE)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    match key {
        TARGET => {
            if phase == goal_phase::TICK {
                with_state(mob, |state| {
                    state.heavy = state.heavy.saturating_sub(1);
                    state.light = state.light.saturating_sub(1);
                    state.teleport = state.teleport.saturating_sub(1);
                });
                select_target(world, mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        WAKE => wake(phase, world, mob),
        SLEEP => {
            if matches!(phase, goal_phase::START | goal_phase::TICK) {
                hold(mob);
            }
            sleeping(mob) && matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        ATTACK => attack(phase, world, mob),
        CHASE => chase(phase, world, mob),
        _ => false,
    }
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let ai = MOB_AI.get().ok_or(missing)?;
    let effects = EFFECTS.get().ok_or(missing)?;
    moddedmc_api::mobs::require_policies()
        .map_err(|_| missing)?
        .set_base_experience_reward(registry, ID, EXPERIENCE_REWARD)?;
    MOBS.get().ok_or(missing)?.on_death(registry, ID, death)?;
    effects.mob_sounds(
        registry,
        ID,
        "legendary_monsters:endersent_ambient",
        "legendary_monsters:endersent_hurt1",
        "legendary_monsters:endersent_death",
        BLOCK_STEP_SOUND,
    )?;
    for (key, priority, controls) in [
        (TARGET, 1, goal_control::TARGET),
        (WAKE, 0, ATTACK_FLAGS),
        (SLEEP, 1, ATTACK_FLAGS),
        (ATTACK, 1, ATTACK_FLAGS),
        (CHASE, 2, goal_control::MOVE | goal_control::LOOK),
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
    moddedmc_api::mobs::require_structure_mobs()
        .map_err(|_| missing)?
        .on_load(registry, ID, crate::encounters::structure_init)?;
    effects.on_effect(registry, ID, crate::encounters::effect_allowed)
}
