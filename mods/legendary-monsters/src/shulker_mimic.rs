//! Shulker Mimic encounter from Legendary Monsters 2.2.4.

use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{BLOCK_STEP_SOUND, MultipartRegion},
    content::{SafeLanding, World},
    effects::{EffectCategory, EffectModifier, EffectModifierOperation},
    entities::{ENTITY_ALIVE, ENTITY_BLOCKING, ENTITY_LIVING, ENTITY_PLAYER, Entity, EntityView},
    mob_ai::{Goal, goal_control, goal_phase},
    mobs::{self, MobHealth, MobsExtension},
    tags::Tags,
};

use crate::{
    EFFECTS, ENTITIES, MOB_AI, MOBS,
    ancient_guardian::combat,
    arena::{self, Runtime, TargetState, distance_squared},
    haunted_guard,
};

pub(crate) mod bullets;

pub const ID: &str = "legendary_monsters:shulker_mimic";
pub const GRAVITY_PULL: &str = "legendary_monsters:gravity_pull";
const STATE_MAGIC: &[u8; 3] = b"LMS";
const TARGET: u64 = 0x4c4d_9400;
const WAKE: u64 = 0x4c4d_9401;
const SLEEP: u64 = 0x4c4d_9402;
const ATTACK: u64 = 0x4c4d_9403;
const CHASE: u64 = 0x4c4d_9404;
const ATTACK_FLAGS: u32 = goal_control::MOVE | goal_control::LOOK | goal_control::JUMP;
const WAKE_TICKS: u8 = 40;
const WAKE_DISTANCE: f64 = 7.0;
const ATTACK_DELAY: u8 = 3;
const DAMAGE_NERF: f32 = 5.0;
const HEAD_WIDTH: f64 = 0.7;
const HEAD_HEIGHT: f64 = 0.7;
const SMALL_BULLET: f32 = 0.75;
const MEDIUM_BULLET: f32 = 1.0;
const LARGE_BULLET: f32 = 1.5;
const DEFAULT_COOLDOWNS: [u8; 6] = [80, 30, 60, 60, 40, 100];

static TAGS: OnceLock<Tags> = OnceLock::new();
static HEALTH: OnceLock<MobHealth> = OnceLock::new();
static STATES: Runtime<State> = Runtime::new();

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum Attack {
    #[default]
    Idle,
    BackstepRush,
    Backstep,
    Triple,
    TripleAlt,
    TeleportEarly,
    TeleportLate,
    Gravity,
    Double,
    Repel,
    Bite,
    DoubleSlash,
    Grab,
    FailedGrab,
    Firework,
}

#[derive(Clone, Copy)]
enum Cooldown {
    Backstep,
    Shoot,
    HeavyShoot,
    Repel,
    DoubleSlash,
    Grab,
}

#[derive(Clone, Copy)]
struct Profile {
    attack: Attack,
    range: f64,
    length: u8,
    tracking: u8,
    cooldown: Option<Cooldown>,
    roll: i32,
}

const PROFILES: &[Profile] = &[
    Profile::new(
        Attack::BackstepRush,
        5.0,
        51,
        25,
        Some(Cooldown::Backstep),
        16,
    ),
    Profile::new(Attack::Backstep, 5.0, 17, 25, Some(Cooldown::Backstep), 16),
    Profile::new(Attack::Triple, 12.0, 48, 42, Some(Cooldown::Shoot), 16),
    Profile::new(Attack::TripleAlt, 12.0, 48, 39, Some(Cooldown::Shoot), 16),
    Profile::new(
        Attack::TeleportEarly,
        12.0,
        67,
        60,
        Some(Cooldown::Shoot),
        16,
    ),
    Profile::new(
        Attack::TeleportLate,
        12.0,
        67,
        60,
        Some(Cooldown::Shoot),
        16,
    ),
    Profile::new(
        Attack::Gravity,
        12.0,
        42,
        38,
        Some(Cooldown::HeavyShoot),
        16,
    ),
    Profile::new(Attack::Double, 12.0, 45, 38, Some(Cooldown::HeavyShoot), 16),
    Profile::new(Attack::Repel, 6.0, 65, 5, Some(Cooldown::Repel), 16),
    Profile::new(Attack::Bite, 6.0, 36, 36, None, 16),
    Profile::new(
        Attack::DoubleSlash,
        6.0,
        50,
        20,
        Some(Cooldown::DoubleSlash),
        16,
    ),
    Profile::new(Attack::Grab, 6.0, 27, 5, Some(Cooldown::Grab), 32),
];

impl Profile {
    const fn new(
        attack: Attack,
        range: f64,
        length: u8,
        tracking: u8,
        cooldown: Option<Cooldown>,
        roll: i32,
    ) -> Self {
        Self {
            attack,
            range,
            length,
            tracking,
            cooldown,
            roll,
        }
    }
}

impl Attack {
    fn profile(self) -> Option<Profile> {
        PROFILES
            .iter()
            .find(|profile| profile.attack == self)
            .copied()
    }

    fn duration(self) -> u8 {
        match self {
            Self::FailedGrab => 21,
            Self::Firework => 45,
            _ => self.profile().map_or(0, |profile| profile.length),
        }
    }
}

#[derive(Clone, Copy)]
struct State {
    pending: Attack,
    attack: Attack,
    frame: u8,
    wake: u8,
    repath: u64,
    delay: u8,
    cooldowns: [u8; 6],
    shoot_type: u8,
    backstep_type: u8,
    seized: Option<i32>,
    targeting: TargetState,
}

impl Default for State {
    fn default() -> Self {
        Self {
            pending: Attack::Idle,
            attack: Attack::Idle,
            frame: 0,
            wake: 0,
            repath: 0,
            delay: 0,
            cooldowns: DEFAULT_COOLDOWNS,
            shoot_type: 4,
            backstep_type: 2,
            seized: None,
            targeting: TargetState::default(),
        }
    }
}

impl State {
    fn choose(self, world: World<'_>, distance: f64, target_height: f64) -> Attack {
        if self.delay != 0 {
            return Attack::Idle;
        }
        for profile in PROFILES {
            if distance >= profile.range
                || !world
                    .random_int(100)
                    .is_some_and(|roll| roll < profile.roll)
                || profile
                    .cooldown
                    .is_some_and(|cooldown| self.cooldowns[cooldown as usize] != 0)
            {
                continue;
            }
            let valid = match profile.attack {
                Attack::BackstepRush => self.backstep_type == 2,
                Attack::Backstep => self.backstep_type == 1,
                Attack::Triple => self.shoot_type == 1,
                Attack::TripleAlt | Attack::TeleportLate => self.shoot_type == 3,
                Attack::TeleportEarly => self.shoot_type == 2,
                Attack::Double => self.shoot_type == 4,
                Attack::DoubleSlash => target_height <= 1.0,
                _ => true,
            };
            if valid {
                return profile.attack;
            }
        }
        Attack::Idle
    }

    fn finish(&mut self, shot: Option<i32>, backstep: Option<i32>, phase: u8) {
        let default_shot = if phase <= 1 { 4 } else { 1 };
        self.shoot_type = match shot {
            Some(0) => default_shot,
            Some(1) if phase == 3 => 2,
            Some(2) if phase == 3 => 3,
            Some(1 | 2) => default_shot,
            _ => self.shoot_type,
        };
        if let Some(backstep) = backstep {
            self.backstep_type = if backstep == 0 || phase <= 1 { 2 } else { 1 };
        }
        if matches!(
            self.attack,
            Attack::Grab | Attack::Firework | Attack::FailedGrab
        ) {
            if self.attack == Attack::Grab {
                self.attack = if self.seized.is_some() {
                    Attack::Firework
                } else {
                    Attack::FailedGrab
                };
                self.frame = 0;
                return;
            }
            self.cooldowns[Cooldown::Grab as usize] = DEFAULT_COOLDOWNS[Cooldown::Grab as usize];
        } else if let Some(cooldown) = self.attack.profile().and_then(|profile| profile.cooldown) {
            self.cooldowns[cooldown as usize] = DEFAULT_COOLDOWNS[cooldown as usize];
        }
        self.attack = Attack::Idle;
        self.frame = 0;
        self.delay = ATTACK_DELAY;
        self.seized = None;
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = TAGS.set(moddedmc_api::tags::require()?);
    let health = mobs::require_health()?;
    health.require_death_animation()?;
    let _ = HEALTH.set(health);
    mobs::require()?.require_extension(MobsExtension::MultipartRegions)?;
    bullets::require()
}

fn saved(mob: Entity<'_>) -> (u8, bool) {
    MOBS.get()
        .and_then(|mobs| mobs.state(mob))
        .and_then(|bytes| {
            let &[a, b, c, phase, sleeping] = bytes.as_slice() else {
                return None;
            };
            ([a, b, c] == *STATE_MAGIC && (1..=3).contains(&phase) && sleeping <= 1)
                .then_some((phase, sleeping != 0))
        })
        .unwrap_or((1, false))
}

fn save(mob: Entity<'_>, phase: u8, sleep: bool) {
    if let Some(mobs) = MOBS.get() {
        let mut bytes = [0; 5];
        bytes[..3].copy_from_slice(STATE_MAGIC);
        bytes[3] = phase;
        bytes[4] = u8::from(sleep);
        mobs.set_state(mob, &bytes);
    }
}

pub fn spawned_from_structure(mob: Entity<'_>, nbt: &[u8]) {
    if let Ok(fields) = fastnbt::from_bytes::<HashMap<String, Value>>(nbt) {
        let phase = match fields.get("phase") {
            Some(Value::Int(2)) => 2,
            Some(Value::Int(3)) => 3,
            _ => 1,
        };
        save(mob, phase, fields.get("is_Sleep") == Some(&Value::Byte(1)));
    }
}

pub fn sleeping(mob: Entity<'_>) -> bool {
    saved(mob).1
}

fn update_phase(world: World<'_>, mob: Entity<'_>) {
    let (Some(mobs), Some(view)) = (MOBS.get(), mob.view()) else {
        return;
    };
    let (phase, sleep) = saved(mob);
    if let Some((health, maximum)) = mobs.health(mob) {
        let next = if health < maximum * 0.25 {
            3
        } else if health < maximum * 0.5 {
            2
        } else {
            phase
        };
        if next != phase {
            save(mob, next, sleep);
            play(world, view.position, "minecraft:entity.shulker.hurt", 1.0);
        }
    }
    let angle = f64::from(view.body_yaw).to_radians() + 1.0;
    let height = 1.0 + f64::from(view.pitch).to_radians();
    let offset = [angle.cos(), height, angle.sin()];
    let half = HEAD_WIDTH * 0.5;
    mobs.set_multipart_regions(
        mob,
        &[MultipartRegion {
            min: [offset[0] - half, offset[1], offset[2] - half],
            max: [offset[0] + half, offset[1] + HEAD_HEIGHT, offset[2] + half],
            damage_multiplier: 1.0,
        }],
    );
}

pub fn damage_allowed(mob: Entity<'_>, damage: &str) -> bool {
    if sleeping(mob)
        || matches!(damage, "minecraft:fall" | "minecraft:in_wall")
        || TAGS
            .get()
            .is_some_and(|tags| tags.contains("damage_type", "minecraft:is_projectile", damage))
        || MOBS
            .get()
            .is_some_and(|mobs| !mobs.passengers(mob).is_empty())
    {
        return false;
    }
    STATES
        .with(mob, |state| match state.attack {
            Attack::TeleportEarly => !(24..=29).contains(&state.frame),
            Attack::TeleportLate => !(34..=39).contains(&state.frame),
            _ => true,
        })
        .unwrap_or(true)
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
            STATES.with(mob, |state| state.wake = 0);
            arena::hold(mob);
            false
        }
        goal_phase::TICK => {
            STATES.with(mob, |state| state.wake = state.wake.saturating_add(1));
            false
        }
        goal_phase::STOP => {
            let (phase, _) = saved(mob);
            save(mob, phase, false);
            STATES.with(mob, |state| state.delay = ATTACK_DELAY);
            false
        }
        _ => false,
    }
}

fn attack(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    match phase {
        goal_phase::CAN_START if !sleeping(mob) => {
            let Some(state) = STATES.with(mob, |state| *state) else {
                return false;
            };
            if matches!(state.attack, Attack::FailedGrab | Attack::Firework) {
                STATES.with(mob, |state| state.pending = state.attack);
                return true;
            }
            let (Some(own), Some((_, at))) = (mob.view(), haunted_guard::target(world, mob)) else {
                return false;
            };
            let next = state.choose(
                world,
                distance_squared(own.position, at).sqrt(),
                at[1] - own.position[1],
            );
            STATES.with(mob, |state| state.pending = next);
            next != Attack::Idle
        }
        goal_phase::CONTINUE => {
            STATES.with(mob, |state| state.frame < state.attack.duration()) == Some(true)
        }
        goal_phase::START => {
            STATES.with(mob, |state| {
                state.attack = state.pending;
                state.frame = 0;
            });
            false
        }
        goal_phase::TICK => {
            attack_frame(world, mob);
            false
        }
        goal_phase::STOP => {
            let (phase, _) = saved(mob);
            if STATES.with(mob, |state| state.attack) == Some(Attack::Firework) {
                eject(world, mob);
            }
            let shot = world.random_int(4);
            let backstep = world.random_int(2);
            STATES.with(mob, |state| state.finish(shot, backstep, phase));
            false
        }
        _ => false,
    }
}

fn eject(world: World<'_>, mob: Entity<'_>) {
    if let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) {
        for passenger in mobs.passengers(mob) {
            entities.with_entity(world, passenger, |rider| rider.stop_riding());
        }
    }
}

fn attack_frame(world: World<'_>, mob: Entity<'_>) {
    let (Some(own), Some((attack, frame, seized))) = (
        mob.view(),
        STATES.with(mob, |state| {
            let frame = state.frame;
            state.frame = frame.saturating_add(1);
            (state.attack, frame, state.seized)
        }),
    ) else {
        return;
    };
    let target = haunted_guard::target(world, mob);
    if attack
        .profile()
        .is_some_and(|profile| frame < profile.tracking)
        && let Some((_, at)) = target
    {
        combat::face(mob, own.position, at);
    }
    match (attack, frame) {
        (Attack::Bite, 14) => {
            dash(mob, own, target, 0.2);
            play(
                world,
                own.position,
                "minecraft:entity.evoker_fangs.attack",
                1.0,
            );
        }
        (Attack::Bite, 17) => melee(world, mob, 3.9, 4.0, 16.0, 100, true),
        (Attack::Backstep | Attack::BackstepRush, 4..=6) => move_along_yaw(mob, own, -0.75),
        (Attack::BackstepRush, 23) => dash(mob, own, target, 0.35),
        (Attack::BackstepRush, 31) => front_hit(world, mob, own, 4.0, 20.0, 100, true),
        (Attack::DoubleSlash, 14 | 27) => play(
            world,
            own.position,
            "legendary_monsters:possessed_paladin_swing",
            1.0,
        ),
        (Attack::DoubleSlash, 17 | 30) => melee(world, mob, 4.5, 1.1, 18.0, 100, false),
        (Attack::Repel, 24..=29) => {
            if frame == 24 {
                play(
                    world,
                    own.position,
                    "minecraft:entity.dragon_fireball.explode",
                    1.0,
                );
                melee(world, mob, 5.0, 4.0, 20.0, 140, true);
            }
            repel_wave(world, mob, own, f64::from(frame - 22));
        }
        (Attack::TeleportEarly, 23) | (Attack::TeleportLate, 34) => {
            if let Some((id, _)) = target {
                teleport(world, mob, id);
            }
        }
        (Attack::Triple | Attack::TripleAlt, 10 | 21 | 32)
        | (Attack::TeleportEarly, 10 | 33 | 43)
        | (Attack::TeleportLate, 10 | 21 | 44)
        | (Attack::Double, 10 | 21) => {
            volley(world, mob, own, target, attack, frame);
        }
        (Attack::Gravity, 18) => {
            play(world, own.position, "minecraft:entity.shulker.shoot", 1.0);
            if let Some((id, _)) = target {
                let at = [own.position[0], own.position[1] + 2.0, own.position[2]];
                for inaccuracy in [15.0, 45.0] {
                    bullets::falling(world, mob, at, id, SMALL_BULLET, inaccuracy);
                }
            }
        }
        (Attack::Gravity, 19) => play(world, own.position, "minecraft:entity.shulker.shoot", 1.0),
        (Attack::Grab, 22) => {
            dash(mob, own, target, 0.2);
            play(
                world,
                own.position,
                "minecraft:entity.player.attack.sweep",
                0.5,
            );
        }
        (Attack::Grab, 25) => {
            if let Some((id, _)) = target
                && let Some(rider) = grab(world, mob, own, id)
            {
                STATES.with(mob, |state| state.seized = Some(rider));
            }
        }
        (Attack::Firework, 22) => {
            if let Some(rider) = seized {
                let [x, y, z] = own.position;
                play(world, own.position, "minecraft:entity.shulker.shoot", 1.0);
                bullets::powered(
                    world,
                    mob,
                    [x, y + 0.45, z],
                    [x, y + 10.0, z],
                    MEDIUM_BULLET,
                    Some(rider),
                );
            }
        }
        _ => {}
    }
}

fn dash(mob: Entity<'_>, own: EntityView, target: Option<(i32, [f64; 3])>, strength: f64) {
    if let Some((_, at)) = target {
        combat::motion(
            mob,
            [
                (at[0] - own.position[0]) * strength,
                0.0,
                (at[2] - own.position[2]) * strength,
            ],
        );
    }
}

fn move_along_yaw(mob: Entity<'_>, own: EntityView, speed: f64) {
    let angle = f64::from(own.yaw).to_radians();
    combat::motion(
        mob,
        [-angle.sin() * speed, own.motion[1], angle.cos() * speed],
    );
}

fn volley(
    world: World<'_>,
    mob: Entity<'_>,
    own: EntityView,
    target: Option<(i32, [f64; 3])>,
    attack: Attack,
    frame: u8,
) {
    play(world, own.position, "minecraft:entity.shulker.shoot", 1.0);
    let Some((_, mut target)) = target else {
        return;
    };
    let [x, y, z] = own.position;
    let size = match frame {
        10 => SMALL_BULLET,
        21 | 33 => MEDIUM_BULLET,
        _ => LARGE_BULLET,
    };
    target[1] += 1.5;
    move_along_yaw(mob, own, -0.5);
    bullets::powered(world, mob, [x, y + 2.0, z], target, size, None);
    if matches!(attack, Attack::Triple | Attack::TripleAlt) && matches!(frame, 10 | 21) {
        bullets::powered(world, mob, [x, y + 2.0, z], target, size, None);
    }
}

fn teleport(world: World<'_>, mob: Entity<'_>, id: i32) {
    let Some(target) = ENTITIES.get().and_then(|entities| {
        entities
            .with_entity(world, id, |target| target.view())
            .flatten()
    }) else {
        return;
    };
    let theta = f64::from(target.body_yaw).to_radians();
    let [x, y, z] = target.position;
    let x = x - 5.0 * (theta + 1.0).cos() + 2.0 * theta.cos();
    let z = z - 5.0 * (theta + 1.0).sin() + 2.0 * theta.sin();
    if let SafeLanding::StandingAt(y) =
        world.safe_landing_near_loaded(x.floor() as i32, z.floor() as i32, y.floor() as i32)
    {
        let at = [x, f64::from(y), z];
        mob.set_position(at);
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
        }
        play(world, at, "minecraft:entity.shulker.teleport", 4.0);
    }
}

fn melee(
    world: World<'_>,
    mob: Entity<'_>,
    range: f64,
    height: f64,
    damage: f32,
    shield: u32,
    launch: bool,
) {
    let (Some(ai), Some(mobs)) = (MOB_AI.get(), MOBS.get()) else {
        return;
    };
    arena::sweep(world, mob, range, height, 180.0, |actor, view, delta| {
        if mobs.kind(actor) == Some(ID) {
            return;
        }
        if ai.attack(world, mob, actor.id(), damage - DAMAGE_NERF) && launch {
            launch_target(actor, view, delta);
        }
        shield_cooldown(actor, view, shield);
    });
}

fn launch_target(actor: Entity<'_>, view: EntityView, [x, _, z]: [f64; 3]) {
    let scale = 2.0 / (x * x + z * z).max(1.0e-4);
    combat::motion(
        actor,
        [
            view.motion[0] + x * scale,
            view.motion[1] + 0.5,
            view.motion[2] + z * scale,
        ],
    );
}

fn shield_cooldown(actor: Entity<'_>, view: EntityView, ticks: u32) {
    if view.kind & ENTITY_PLAYER != 0 && actor.flags() & ENTITY_BLOCKING != 0 {
        combat::disable_shield(actor, ticks);
    }
}

fn front_targets(
    world: World<'_>,
    mob: Entity<'_>,
    own: EntityView,
    padding: f64,
    height: f64,
    distance: f64,
) -> Vec<i32> {
    let (Some(entities), Some(body)) = (ENTITIES.get(), mob.body()) else {
        return Vec::new();
    };
    let theta = f64::from(own.yaw).to_radians();
    let x = -theta.sin() * distance;
    let z = theta.cos() * distance;
    let min = [
        body.min[0] - padding + x.min(0.0),
        body.min[1] - height,
        body.min[2] - padding + z.min(0.0),
    ];
    let max = [
        body.max[0] + padding + x.max(0.0),
        body.max[1] + height,
        body.max[2] + padding + z.max(0.0),
    ];
    entities.entities_matching(
        world,
        min,
        max,
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING
            | moddedmc_api::entities::ENTITY_PUSH_IGNORED
            | moddedmc_api::abi::ENTITY_NON_LIVING,
    )
}

fn front_hit(
    world: World<'_>,
    mob: Entity<'_>,
    own: EntityView,
    range: f64,
    damage: f32,
    shield: u32,
    launch: bool,
) {
    let (Some(entities), Some(mobs), Some(ai)) = (ENTITIES.get(), MOBS.get(), MOB_AI.get()) else {
        return;
    };
    for id in front_targets(world, mob, own, 0.005, 4.0, range) {
        entities.with_entity(world, id, |actor| {
            let Some(view) = actor.view() else { return };
            if view.kind & ENTITY_LIVING == 0 || mobs.allied(mob, actor) {
                return;
            }
            if ai.attack(world, mob, id, damage - DAMAGE_NERF) && launch {
                launch_target(
                    actor,
                    view,
                    std::array::from_fn(|axis| view.position[axis] - own.position[axis]),
                );
            }
            shield_cooldown(actor, view, shield);
        });
    }
}

fn grab(world: World<'_>, mob: Entity<'_>, own: EntityView, target: i32) -> Option<i32> {
    let (entities, mobs, ai) = (ENTITIES.get()?, MOBS.get()?, MOB_AI.get()?);
    let maximum = entities
        .with_entity(world, target, |target| mobs.health(target))
        .flatten()?
        .1;
    for id in front_targets(world, mob, own, 0.0025, 2.0, 3.5) {
        if let Some(Some(result)) = entities.with_entity(world, id, |actor| {
            let view = actor.view()?;
            if view.kind & ENTITY_LIVING == 0 || mobs.allied(mob, actor) {
                return None;
            }
            let hit = ai.attack(world, mob, id, maximum * 0.03);
            let mounted = id == target && actor.start_riding(mob.id(), true);
            if hit && mounted {
                play(
                    world,
                    own.position,
                    "minecraft:entity.player.attack.sweep",
                    0.75,
                );
            }
            shield_cooldown(actor, view, 100);
            Some(hit && mounted)
        }) {
            return result.then_some(id);
        }
    }
    None
}

fn repel_wave(world: World<'_>, mob: Entity<'_>, own: EntityView, radius: f64) {
    let (Some(entities), Some(mobs), Some(ai), Some(effects)) =
        (ENTITIES.get(), MOBS.get(), MOB_AI.get(), EFFECTS.get())
    else {
        return;
    };
    let [x, y, z] = own.position;
    let facing = (f64::from(own.body_yaw) + 90.0).to_radians();
    let spread = std::f64::consts::PI * 0.7;
    let samples = (radius * spread).ceil() as u32;
    for i in 0..samples {
        let angle = (f64::from(i) / f64::from(samples - 1) - 0.5) * spread + facing;
        let px = x + angle.cos() * radius + 2.0 * facing.cos();
        let pz = z + angle.sin() * radius + 2.0 * facing.sin();
        effects.particles(
            world,
            "minecraft:poof",
            [px, y + 0.5, pz],
            [0.1, 0.2, 0.1],
            0.025,
            1,
        );
        let min = [px - 0.5, y - 1.0, pz - 0.5];
        let max = [px + 0.5, y + 4.0, pz + 0.5];
        for id in entities.entities_matching(
            world,
            min,
            max,
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING
                | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                | moddedmc_api::abi::ENTITY_NON_LIVING,
        ) {
            entities.with_entity(world, id, |actor| {
                let Some(view) = actor.view() else { return };
                if view.kind & ENTITY_LIVING == 0 || mobs.allied(mob, actor) {
                    return;
                }
                let Some((_, health)) = mobs.health(actor) else {
                    return;
                };
                if ai.attack(world, mob, id, 11.0 - DAMAGE_NERF + health.min(11.0)) {
                    let upward = radius * 0.05 + world.random_double().unwrap_or_default() * 0.15;
                    combat::motion(
                        actor,
                        [view.motion[0], view.motion[1] + upward, view.motion[2]],
                    );
                }
            });
        }
    }
}

fn play(world: World<'_>, at: [f64; 3], sound: &str, volume: f32) {
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(world, at, sound, 5, volume, 1.0);
    }
}

fn death(world: World<'_>, mob: Entity<'_>) {
    eject(world, mob);
    if let Some(health) = HEALTH.get() {
        health.set_death_animation_ticks(mob, 60);
    }
}

pub const fn owns_goal(key: u64) -> bool {
    matches!(key, TARGET | WAKE | SLEEP | ATTACK | CHASE)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    match key {
        TARGET => {
            if phase == goal_phase::TICK
                && mob.flags() & ENTITY_ALIVE != 0
                && let Some(targeting) = STATES.with(mob, |state| {
                    state.delay = state.delay.saturating_sub(1);
                    state
                        .cooldowns
                        .iter_mut()
                        .for_each(|left| *left = left.saturating_sub(1));
                    state.targeting
                })
            {
                let targeting = arena::select_target(
                    world,
                    mob,
                    targeting,
                    2,
                    arena::player_and_golem_priority,
                );
                STATES.with(mob, |state| state.targeting = targeting);
                update_phase(world, mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        WAKE => wake(phase, world, mob),
        SLEEP => {
            if matches!(phase, goal_phase::START | goal_phase::TICK) {
                arena::hold(mob);
            }
            sleeping(mob) && matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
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
    mobs::require_policies()
        .map_err(|_| missing)?
        .set_base_experience_reward(registry, ID, 20)?;
    MOBS.get().ok_or(missing)?.on_death(registry, ID, death)?;
    effects.mob_sounds(
        registry,
        ID,
        "minecraft:entity.shulker.ambient",
        "minecraft:entity.shulker.hurt_closed",
        "minecraft:entity.shulker.death",
        BLOCK_STEP_SOUND,
    )?;
    effects.register_custom_effect(
        registry,
        GRAVITY_PULL,
        EffectCategory::Harmful,
        0,
        &[EffectModifier {
            attribute: "minecraft:gravity",
            id: "legendary_monsters:gravity_pull_gravity",
            amount: 0.05,
            operation: EffectModifierOperation::AddValue,
        }],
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
    effects.on_effect(registry, ID, crate::encounters::effect_allowed)
}
