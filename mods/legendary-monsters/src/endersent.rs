//! Chorusent goals, defense and teleport attacks from Legendary Monsters 2.2.4.

use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{BLOCK_STEP_SOUND, UNLOADED_STATE},
    content::World,
    entities::{ENTITY_BLOCKING, ENTITY_PLAYER, Entity},
    mob_ai::{Goal, goal_control, goal_phase},
    tags::Tags,
};

use crate::{
    CONTENT, EFFECTS, ENTITIES, MOB_AI, MOBS,
    ancient_guardian::combat,
    arena::{self, Runtime, TargetState, distance_squared},
    haunted_guard, wilds,
};

pub const ID: &str = "legendary_monsters:endersent";
const SLEEPING: &[u8] = b"LME\x01";
const AWAKE: &[u8] = b"LME\x00";
const TARGET: u64 = 0x4c4d_9100;
const WAKE: u64 = 0x4c4d_9101;
const SLEEP: u64 = 0x4c4d_9102;
const ATTACK: u64 = 0x4c4d_9103;
const CHASE: u64 = 0x4c4d_9104;
const WAKE_DISTANCE: f64 = 15.0;
const WAKE_TICKS: u8 = 20;
const ATTACK_TICKS: u8 = 45;
const DEATH_TICKS: u8 = 60;
const EXPERIENCE_REWARD: u32 = 40;
const ATTACK_FLAGS: u32 = goal_control::MOVE | goal_control::LOOK | goal_control::JUMP;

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

impl Attack {
    const fn clip(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Heavy => "ATTACK4",
            Self::Light => "ATTACK3",
            Self::Swipe => "ATTACK2",
            Self::Teleport => "ATTACKTELEPORT",
        }
    }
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
    targeting: TargetState,
}

static STATES: Runtime<State> = Runtime::new();

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = TAGS.set(moddedmc_api::tags::require()?);
    moddedmc_api::mobs::require_policies()?;
    moddedmc_api::mobs::require_health()?.require_death_animation()?;
    moddedmc_api::effects::require()?.require_mob_sounds()?;
    moddedmc_api::entities::require()?
        .require_extension(moddedmc_api::entities::EntitiesExtension::ProjectileIdentity)
}

fn death(world: World<'_>, mob: Entity<'_>) {
    arena::show(world, mob, "DEATH", "");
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
    let hidden = STATES.with(mob, |state| {
        state.attack == Attack::Teleport && (21..=26).contains(&state.frame)
    }) == Some(true);
    let bypass = TAGS.get().is_some_and(|tags| {
        tags.contains("damage_type", "minecraft:bypasses_invulnerability", damage)
    });
    (!(sleeping(mob) || hidden) || bypass) && mobs.passengers(mob).is_empty()
}

fn priority(entity: Entity<'_>, kind: Option<&str>) -> Option<u8> {
    if matches!(
        kind,
        Some(
            "legendary_monsters:wandering_eye"
                | "legendary_monsters:flame_drifter"
                | "legendary_monsters:flameborn_guard"
                | "legendary_monsters:flameborn_warrior"
        )
    ) {
        Some(1)
    } else {
        arena::player_and_golem_priority(entity, kind)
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
        goal_phase::CONTINUE => STATES.with(mob, |state| state.wake < WAKE_TICKS) == Some(true),
        goal_phase::START => {
            if let Some(mobs) = MOBS.get() {
                mobs.set_state(mob, AWAKE);
            }
            STATES.with(mob, |state| state.wake = 0);
            arena::show(world, mob, "AWAKE", "");
            arena::hold(mob);
            false
        }
        goal_phase::TICK => {
            STATES.with(mob, |state| state.wake = state.wake.saturating_add(1));
            false
        }
        goal_phase::STOP => {
            arena::show(world, mob, "idle", "");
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
                STATES.with(mob, |state| (state.heavy, state.light, state.teleport)),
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
            STATES.with(mob, |state| state.pending = next);
            next != Attack::Idle
        }
        goal_phase::CONTINUE => {
            STATES.with(mob, |state| {
                state.attack != Attack::Idle && state.frame < ATTACK_TICKS
            }) == Some(true)
        }
        goal_phase::START => {
            if let Some(attack) = STATES.with(mob, |state| {
                state.attack = state.pending;
                state.frame = 0;
                state.destination = None;
                state.attack
            }) {
                arena::show(world, mob, attack.clip(), "");
            }
            false
        }
        goal_phase::TICK => {
            attack_frame(world, mob);
            false
        }
        goal_phase::STOP => {
            arena::show(world, mob, "idle", "");
            STATES.with(mob, |state| {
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
        STATES.with(mob, |state| {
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
            STATES.with(mob, |state| {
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
            let (radius, arc, damage) = match attack {
                Attack::Teleport => (5.0, 140.0, 12.0),
                Attack::Swipe => (7.0, 120.0, 15.0),
                _ => (7.0, 120.0, 12.0),
            };
            sweep(world, mob, radius, arc, damage);
        }
        (Attack::Heavy | Attack::Light | Attack::Swipe, 29) => dodge(world, mob),
        _ => {}
    }
}

fn sweep(world: World<'_>, mob: Entity<'_>, radius: f64, arc: f64, damage: f32) {
    let (Some(mobs), Some(ai)) = (MOBS.get(), MOB_AI.get()) else {
        return;
    };
    arena::sweep(world, mob, radius, 4.0, arc, |actor, view, _| {
        if matches!(mobs.kind(actor), Some(ID | wilds::CHORUSLING)) {
            return;
        }
        if actor.flags() & ENTITY_BLOCKING == 0 && world.random_int(2) == Some(0) {
            actor.add_effect(wilds::CHORUS_INFECTION, 40, 2, false, true);
        }
        ai.attack(world, mob, actor.id(), damage);
        combat::motion(actor, [0.0, 0.25, 0.0]);
        if view.kind & ENTITY_PLAYER != 0 && actor.flags() & ENTITY_BLOCKING != 0 {
            combat::disable_shield(actor, 40);
        }
    });
}

fn play(world: World<'_>, at: [f64; 3], sound: &str, volume: f32) {
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(world, at, sound, 5, volume, 1.0);
    }
}

pub const fn owns_goal(key: u64) -> bool {
    matches!(key, TARGET | WAKE | SLEEP | ATTACK | CHASE)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    match key {
        TARGET => {
            if phase == goal_phase::TICK
                && let Some(targeting) = STATES.with(mob, |state| {
                    state.heavy = state.heavy.saturating_sub(1);
                    state.light = state.light.saturating_sub(1);
                    state.teleport = state.teleport.saturating_sub(1);
                    state.targeting
                })
            {
                let targeting = arena::select_target(world, mob, targeting, 1, priority);
                STATES.with(mob, |state| state.targeting = targeting);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        WAKE => wake(phase, world, mob),
        SLEEP => arena::sleep(phase, world, mob, sleeping(mob), "SLEEP"),
        ATTACK => attack(phase, world, mob),
        CHASE => arena::chase(
            phase,
            world,
            mob,
            sleeping(mob),
            || STATES.with(mob, |state| state.repath).unwrap_or(u64::MAX),
            |repath| {
                STATES.with(mob, |state| state.repath = repath);
            },
        ),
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
