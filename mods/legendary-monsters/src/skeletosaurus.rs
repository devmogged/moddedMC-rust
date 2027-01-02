use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    effects::EffectCategory,
    entities::{ENTITY_BLOCKING, ENTITY_PLAYER, Entity},
    mob_ai::{Goal, goal_control, goal_phase},
    mobs::{self, MobHealth},
    tags::Tags,
};

use crate::{EFFECTS, ENTITIES, MOB_AI, MOBS, ancient_guardian::combat, arena, haunted_guard};

pub const ID: &str = "legendary_monsters:skeletosaurus";
const FEAR: &str = "legendary_monsters:fear";
const ROAR_SOUND: &str = "legendary_monsters:ancient_guardian_roar";
const TAIL_SOUND: &str = "legendary_monsters:posessed_paladin_spin";
const SHOCK_SOUND: &str = "minecraft:entity.dragon_fireball.explode";
const SLEEPING: &[u8] = b"LMSK\x01";
const AWAKE: &[u8] = b"LMSK\x00";
const TARGET: u64 = 0x4c4d_9600;
const WAKE: u64 = 0x4c4d_9601;
const SLEEP: u64 = 0x4c4d_9602;
const ATTACK: u64 = 0x4c4d_9603;
const CHASE: u64 = 0x4c4d_9604;
const ATTACK_FLAGS: u32 = goal_control::MOVE | goal_control::LOOK | goal_control::JUMP;
const WAKE_TICKS: u8 = 70;
const WAKE_DISTANCE: f64 = 15.0;
const FEAR_RANGE: f64 = 16.0;
const DEATH_TICKS: u8 = 60;
const WALK_SPEED: f64 = 0.1_f32 as f64;
const ROAR_SPEED: f64 = 0.15_f32 as f64;
const WALK_SPEED_ATTRIBUTE: &str = "minecraft:movement_speed";

static STATE: arena::Runtime<State> = arena::Runtime::new();
static TAGS: OnceLock<Tags> = OnceLock::new();
static HEALTH: OnceLock<MobHealth> = OnceLock::new();

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Attack {
    #[default]
    Idle,
    Wake,
    Shockwave,
    Tail,
    DoubleTail,
    Bite,
    Roar,
}

impl Attack {
    const fn clip(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Wake => "awake",
            Self::Shockwave => "shockwaves",
            Self::Tail => "tailhit",
            Self::DoubleTail => "tailhitM",
            Self::Bite => "BiteAttackNew",
            Self::Roar => "roar",
        }
    }

    const fn duration(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Wake => WAKE_TICKS,
            Self::Shockwave => 80,
            Self::Tail | Self::Roar => 50,
            Self::DoubleTail => 48,
            Self::Bite => 20,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct State {
    initialized: bool,
    attack: Attack,
    pending: Attack,
    frame: u8,
    shock_cooldown: u8,
    tail_cooldown: u8,
    double_tail_cooldown: u8,
    roar_cooldown: u16,
    speed_ticks: u8,
    repath: u64,
    targeting: arena::TargetState,
}

impl State {
    fn tick_cooldowns(&mut self) -> bool {
        self.shock_cooldown = self.shock_cooldown.saturating_sub(1);
        self.tail_cooldown = self.tail_cooldown.saturating_sub(1);
        self.double_tail_cooldown = self.double_tail_cooldown.saturating_sub(1);
        self.roar_cooldown = self.roar_cooldown.saturating_sub(1);
        let speed_expires = !self.initialized || self.speed_ticks == 1;
        self.initialized = true;
        self.speed_ticks = self.speed_ticks.saturating_sub(1);
        speed_expires
    }

    fn choose(self, mob: Entity<'_>, distance: f64, health_fraction: f32) -> Attack {
        let roll = |scale: f32, threshold: f32| {
            mob.combat_random_float()
                .is_some_and(|random| random * scale < threshold)
        };
        if distance < 7.0 && roll(42.0, 16.0) && self.shock_cooldown == 0 {
            Attack::Shockwave
        } else if distance < 7.0
            && roll(40.0, 16.0)
            && self.tail_cooldown == 0
            && health_fraction >= 0.5
        {
            Attack::Tail
        } else if distance < 7.0
            && roll(40.0, 16.0)
            && health_fraction < 0.5
            && self.double_tail_cooldown == 0
        {
            Attack::DoubleTail
        } else if distance < 6.0 && roll(40.0, 16.0) {
            Attack::Bite
        } else if distance > 9.0 && distance < 12.0 && roll(20.0, 9.0) && self.roar_cooldown == 0 {
            Attack::Roar
        } else {
            Attack::Idle
        }
    }

    fn stop(&mut self) -> bool {
        let attack = self.attack;
        match attack {
            Attack::Shockwave => self.shock_cooldown = 100,
            Attack::Tail => self.tail_cooldown = 100,
            Attack::DoubleTail => self.double_tail_cooldown = 180,
            Attack::Roar => {
                self.roar_cooldown = 300;
                self.speed_ticks = 40;
            }
            _ => {}
        }
        self.attack = Attack::Idle;
        self.frame = 0;
        attack == Attack::Roar
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let health = mobs::require_health()?;
    health.require_death_animation()?;
    health.require_attributes()?;
    let _ = HEALTH.set(health);
    let _ = TAGS.set(moddedmc_api::tags::require()?);
    Ok(())
}

pub fn sleeping(mob: Entity<'_>) -> bool {
    MOBS.get()
        .and_then(|mobs| mobs.state(mob))
        .is_some_and(|state| state == SLEEPING)
}

pub fn spawned_from_structure(mob: Entity<'_>, nbt: &[u8]) {
    if let (Some(mobs), Ok(fields)) = (
        MOBS.get(),
        fastnbt::from_bytes::<HashMap<String, Value>>(nbt),
    ) {
        let state = if fields.get("is_Sleep") == Some(&Value::Byte(1)) {
            SLEEPING
        } else {
            AWAKE
        };
        mobs.set_state(mob, state);
    }
}

pub fn damage_allowed(world: World<'_>, mob: Entity<'_>, damage: &str) -> bool {
    let bypass = TAGS.get().is_some_and(|tags| {
        tags.contains("damage_type", "minecraft:bypasses_invulnerability", damage)
    });
    let fire = TAGS
        .get()
        .is_some_and(|tags| tags.contains("damage_type", "minecraft:is_fire", damage));
    let potion = ENTITIES
        .get()
        .zip(MOB_AI.get().and_then(|ai| ai.damage_source()))
        .is_some_and(|(entities, (_, direct))| {
            entities.with_entity(world, direct, |source| {
                matches!(
                    crate::vanilla_type_path(source.type_id()),
                    "splash_potion" | "lingering_potion" | "area_effect_cloud"
                )
            }) == Some(true)
        });
    (!sleeping(mob) || bypass) && !fire && !potion && damage != "minecraft:fall"
}

fn attack(phase: u32, world: World<'_>, mob: Entity<'_>, waking: bool) -> bool {
    match phase {
        goal_phase::CAN_START if sleeping(mob) == waking => {
            let (Some(own), Some((_, at))) = (mob.view(), haunted_guard::target(world, mob)) else {
                return false;
            };
            let distance = arena::distance_squared(own.position, at).sqrt();
            if waking {
                return distance < WAKE_DISTANCE;
            }
            let health_fraction = MOBS
                .get()
                .and_then(|mobs| mobs.health(mob))
                .map_or(1.0, |(health, max)| health / max);
            STATE.with(mob, |state| {
                state.pending = state.choose(mob, distance, health_fraction);
                state.pending != Attack::Idle
            }) == Some(true)
        }
        goal_phase::CONTINUE => {
            STATE.with(mob, |state| state.frame < state.attack.duration()) == Some(true)
        }
        goal_phase::START => {
            if waking && let Some(mobs) = MOBS.get() {
                mobs.set_state(mob, AWAKE);
            }
            let attack = STATE.with(mob, |state| {
                state.attack = if waking { Attack::Wake } else { state.pending };
                state.frame = 0;
                if state.attack == Attack::Roar {
                    state.speed_ticks = 0;
                }
                state.attack
            });
            if let Some(attack) = attack {
                arena::show(world, mob, attack.clip(), "");
            }
            if attack == Some(Attack::Roar)
                && let Some(health) = HEALTH.get()
            {
                health.set_attribute(mob, WALK_SPEED_ATTRIBUTE, WALK_SPEED);
            }
            arena::hold(mob);
            false
        }
        goal_phase::TICK => {
            frame(world, mob);
            false
        }
        goal_phase::STOP => {
            arena::show(world, mob, "idle", "");
            if STATE.with(mob, State::stop) == Some(true)
                && let Some(health) = HEALTH.get()
            {
                health.set_attribute(mob, WALK_SPEED_ATTRIBUTE, ROAR_SPEED);
            }
            false
        }
        _ => false,
    }
}

fn sound(world: World<'_>, at: [f64; 3], sound: &str, volume: f32, pitch: f32) {
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(world, at, sound, 5, volume, pitch);
    }
}

fn frame(world: World<'_>, mob: Entity<'_>) {
    let (Some(own), Some((attack, frame))) = (
        mob.view(),
        STATE.with(mob, |state| {
            state.frame += 1;
            (state.attack, state.frame)
        }),
    ) else {
        return;
    };
    if attack != Attack::Wake
        && let (Some(ai), Some((_, at))) = (MOB_AI.get(), haunted_guard::target(world, mob))
    {
        ai.look_at(mob, at);
    }
    match (attack, frame) {
        (Attack::Wake, 23) | (Attack::Roar, 1) => sound(world, own.position, ROAR_SOUND, 4.0, 0.75),
        (Attack::Wake, 45) | (Attack::Roar, 6) => {
            let duration = if attack == Attack::Wake { 140 } else { 240 };
            arena::sweep(world, mob, FEAR_RANGE, 10.0, 360.0, |victim, _, _| {
                victim.add_effect(FEAR, duration, 0, false, true);
            });
        }
        (Attack::Bite, 3) => sound(
            world,
            own.position,
            "minecraft:entity.evoker_fangs.attack",
            1.0,
            1.0,
        ),
        (Attack::Bite, 8) => strike(world, mob, own.position, false),
        (Attack::Tail | Attack::DoubleTail, 7) | (Attack::DoubleTail, 33) => {
            sound(world, own.position, TAIL_SOUND, 2.0, 1.0)
        }
        (Attack::Tail | Attack::DoubleTail, 16) | (Attack::DoubleTail, 36) => {
            strike(world, mob, own.position, true)
        }
        (Attack::Shockwave, _) => shockwaves(world, mob, own.position, frame),
        _ => {}
    }
}

fn strike(world: World<'_>, mob: Entity<'_>, at: [f64; 3], tail: bool) {
    let (Some(ai), Some(mobs)) = (MOB_AI.get(), MOBS.get()) else {
        return;
    };
    let (height, damage) = if tail { (7.0, 14.0) } else { (5.0, 9.0) };
    arena::sweep(world, mob, 8.0, height, 380.0, |victim, view, [x, _, z]| {
        if mobs.kind(victim) == Some(ID) {
            return;
        }
        ai.attack(world, mob, victim.id(), damage);
        if tail {
            sound(
                world,
                at,
                "legendary_monsters:posessed_paladin_attack",
                2.0,
                1.0,
            );
            let scale = 2.0 / (x * x + z * z).max(1.0e-4);
            combat::motion(
                victim,
                [
                    view.motion[0] + x * scale,
                    view.motion[1] + 0.5,
                    view.motion[2] + z * scale,
                ],
            );
        }
        if view.kind & ENTITY_PLAYER != 0 && victim.flags() & ENTITY_BLOCKING != 0 {
            combat::disable_shield(victim, 40);
        }
    });
}

fn shockwaves(world: World<'_>, mob: Entity<'_>, at: [f64; 3], frame: u8) {
    use std::f64::consts::{PI, TAU};

    if matches!(frame, 12 | 37 | 62) {
        sound(world, at, SHOCK_SOUND, 2.0, 1.0);
    }
    let (radius, count, offset) = match frame {
        12 | 37 | 62 => (2.5, 6, TAU / 5.0),
        13 | 40 | 65 => (3.5, 11, PI / 5.0),
        16 | 43 | 68 => (4.5, 14, PI / 10.0),
        19 | 46 | 71 => (5.5, 19, 0.25132743),
        21 | 49 | 74 => (6.5, 26, 0.17951958),
        _ => return,
    };
    if haunted_guard::target(world, mob).is_none() {
        return;
    }
    crate::terrain_attacks::shockwave_ring(world, mob, at, radius, count, offset);
}

fn death(world: World<'_>, mob: Entity<'_>) {
    arena::show(world, mob, "death", "");
    if let Some(health) = HEALTH.get() {
        health.set_death_animation_ticks(mob, DEATH_TICKS);
    }
}

pub const fn owns_goal(key: u64) -> bool {
    matches!(key, TARGET | WAKE | SLEEP | ATTACK | CHASE)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    match key {
        TARGET => {
            if phase == goal_phase::TICK
                && let Some((targeting, reset_speed)) =
                    STATE.with(mob, |state| (state.targeting, state.tick_cooldowns()))
            {
                if reset_speed && let Some(health) = HEALTH.get() {
                    health.set_attribute(mob, WALK_SPEED_ATTRIBUTE, WALK_SPEED);
                }
                let targeting = arena::select_target(
                    world,
                    mob,
                    targeting,
                    2,
                    arena::player_and_golem_priority,
                );
                STATE.with(mob, |state| state.targeting = targeting);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        WAKE => attack(phase, world, mob, true),
        SLEEP => arena::sleep(phase, world, mob, sleeping(mob), "sleep"),
        ATTACK => attack(phase, world, mob, false),
        CHASE => arena::chase(
            phase,
            world,
            mob,
            sleeping(mob),
            || STATE.with(mob, |state| state.repath).unwrap_or(u64::MAX),
            |repath| {
                STATE.with(mob, |state| state.repath = repath);
            },
        ),
        _ => false,
    }
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let ai = MOB_AI.get().ok_or(missing)?;
    let effects = EFFECTS.get().ok_or(missing)?;
    mobs::require_policies()
        .map_err(|_| missing)?
        .set_base_experience_reward(registry, ID, 10)?;
    MOBS.get().ok_or(missing)?.on_death(registry, ID, death)?;
    effects.mob_sounds(
        registry,
        ID,
        "minecraft:entity.skeleton.ambient",
        "legendary_monsters:skeletosaurus_hurt3",
        "legendary_monsters:skeletosaurus_death",
        "minecraft:block.stone.step",
    )?;
    effects.register_custom_effect(
        registry,
        FEAR,
        EffectCategory::Harmful,
        11_141_120,
        &[],
        |_, _, _| true,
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
    mobs::require_structure_mobs()
        .map_err(|_| missing)?
        .on_load(registry, ID, crate::encounters::structure_init)?;
    ai.on_hurt(registry, ID, crate::encounters::hurt)?;
    effects.on_effect(registry, ID, crate::encounters::effect_allowed)
}
