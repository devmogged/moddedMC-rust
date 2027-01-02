//! Frostbitten Golem encounter from Legendary Monsters 2.2.4.

use std::{
    collections::HashMap,
    f64::consts::{PI, TAU},
    sync::OnceLock,
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::BLOCK_STEP_SOUND,
    content::World,
    effects::EffectCategory,
    entities::{ENTITY_BLOCKING, ENTITY_PLAYER, Entity, EntityView},
    mob_ai::{Goal, goal_control, goal_phase},
    mobs::{self, MobHealth},
    stacks::{self, ItemStacks},
    tags::Tags,
};

use crate::{
    EFFECTS, ENTITIES, MOB_AI, MOBS,
    ancient_guardian::combat,
    arena::{self, Runtime, TargetState, distance_squared},
    haunted_guard, lava_eater, terrain_attacks,
};

pub const ID: &str = "legendary_monsters:frostbitten_golem";
pub const FREEZE: &str = "legendary_monsters:freeze";
const PRIMAL_ICE: &str = "legendary_monsters:primal_ice_shard";
const STATE: &[u8; 3] = b"LMF";
const SLEEPING: u8 = 1;
const DROPPED_ICE_1: u8 = 2;
const DROPPED_ICE_2: u8 = 4;
const TARGET: u64 = 0x4c4d_9300;
const WAKE: u64 = 0x4c4d_9301;
const SLEEP: u64 = 0x4c4d_9302;
const ATTACK: u64 = 0x4c4d_9303;
const CHASE: u64 = 0x4c4d_9304;
const ATTACK_FLAGS: u32 = goal_control::MOVE | goal_control::LOOK | goal_control::JUMP;
const WAKE_DISTANCE: f64 = 15.0;
const WAKE_TICKS: u8 = 20;
const DEATH_TICKS: u8 = 60;
const SMASH_ANCHOR_COOLDOWN: u8 = 160;
const SMASH_COOLDOWN: u8 = 160;
const SMASH_ANCHOR_2_COOLDOWN: u8 = 100;
const SPIKE_ROW_COOLDOWN: u8 = 60;

static TAGS: OnceLock<Tags> = OnceLock::new();
static HEALTH: OnceLock<MobHealth> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();
static STATES: Runtime<State> = Runtime::new();

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum Attack {
    #[default]
    Idle,
    SpikeSlam,
    SmashLeft,
    SmashRight,
    DoubleSmash,
    SpikeRow,
}

impl Attack {
    const fn clip(self) -> &'static str {
        match self {
            // Release attack states 3 and 4 play the opposite arm to the cooldown name.
            Self::Idle => "idle",
            Self::SpikeSlam => "IceSpikeBigSummon",
            Self::SmashLeft => "rightArmSlam",
            Self::SmashRight => "leftArmSlam",
            Self::DoubleSmash => "slamAttack",
            Self::SpikeRow => "IceSpikeSummon",
        }
    }

    const fn duration(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::SpikeSlam => 35,
            _ => 46,
        }
    }

    const fn tracking_ticks(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::SpikeSlam | Self::SmashLeft => 10,
            Self::SmashRight => 15,
            Self::SpikeRow => 30,
            Self::DoubleSmash => 75,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct State {
    pending: Attack,
    attack: Attack,
    frame: u8,
    wake_ticks: u8,
    repath: u64,
    spike_slam_cooldown: u8,
    left_smash_cooldown: u8,
    right_smash_cooldown: u8,
    spike_row_cooldown: u8,
    targeting: TargetState,
}

impl State {
    fn tick_cooldowns(&mut self) {
        self.spike_slam_cooldown = self.spike_slam_cooldown.saturating_sub(1);
        self.left_smash_cooldown = self.left_smash_cooldown.saturating_sub(1);
        self.right_smash_cooldown = self.right_smash_cooldown.saturating_sub(1);
        self.spike_row_cooldown = self.spike_row_cooldown.saturating_sub(1);
    }

    fn choose_attack(self, world: World<'_>, distance: f64) -> Attack {
        let roll = |upper| world.random_int(upper).is_some_and(|value| value < 16);
        if distance < 5.0 {
            if roll(45) && self.spike_slam_cooldown == 0 {
                Attack::SpikeSlam
            } else if roll(25) && self.left_smash_cooldown == 0 {
                Attack::SmashLeft
            } else if roll(35) && self.right_smash_cooldown == 0 {
                Attack::SmashRight
            } else {
                Attack::DoubleSmash
            }
        } else if distance < 12.0
            && world.random_int(20).is_some_and(|value| value < 9)
            && self.spike_row_cooldown == 0
        {
            Attack::SpikeRow
        } else {
            Attack::Idle
        }
    }

    fn stop_attack(&mut self) {
        match self.attack {
            Attack::SpikeSlam => self.spike_slam_cooldown = SMASH_ANCHOR_COOLDOWN,
            Attack::SmashLeft => self.left_smash_cooldown = SMASH_ANCHOR_2_COOLDOWN,
            Attack::SmashRight => self.right_smash_cooldown = SMASH_COOLDOWN,
            Attack::SpikeRow => self.spike_row_cooldown = SPIKE_ROW_COOLDOWN,
            Attack::DoubleSmash | Attack::Idle => {}
        }
        self.attack = Attack::Idle;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cracks {
    Light,
    Medium,
    High,
}

impl Cracks {
    fn from_health(health: f32, max: f32) -> Self {
        if health < max * 0.25 {
            Self::High
        } else if health < max * 0.5 {
            Self::Medium
        } else {
            Self::Light
        }
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = TAGS.set(moddedmc_api::tags::require()?);
    let health = mobs::require_health()?;
    health.require_death_animation()?;
    let _ = HEALTH.set(health);
    let _ = STACKS.set(stacks::require()?);
    Ok(())
}

fn flags(mob: Entity<'_>) -> u8 {
    MOBS.get()
        .and_then(|mobs| mobs.state(mob))
        .and_then(|bytes| {
            let &[a, b, c, flags] = bytes.as_slice() else {
                return None;
            };
            ([a, b, c] == *STATE).then_some(flags)
        })
        .unwrap_or_default()
}

fn save_flags(mob: Entity<'_>, flags: u8) {
    if let Some(mobs) = MOBS.get() {
        let mut bytes = [0; 4];
        bytes[..3].copy_from_slice(STATE);
        bytes[3] = flags;
        mobs.set_state(mob, &bytes);
    }
}

pub fn spawned_from_structure(mob: Entity<'_>, nbt: &[u8]) {
    if let Ok(fields) = fastnbt::from_bytes::<HashMap<String, Value>>(nbt) {
        let read = |key| fields.get(key) == Some(&Value::Byte(1));
        let flags = (u8::from(read("is_Sleep")) * SLEEPING)
            | (u8::from(read("DroppedIce1")) * DROPPED_ICE_1)
            | (u8::from(read("DroppedIce2")) * DROPPED_ICE_2);
        save_flags(mob, flags);
    }
}

pub fn sleeping(mob: Entity<'_>) -> bool {
    flags(mob) & SLEEPING != 0
}

fn cracks(mob: Entity<'_>) -> Cracks {
    MOBS.get()
        .and_then(|mobs| mobs.health(mob))
        .map_or(Cracks::Light, |(health, max)| {
            Cracks::from_health(health, max)
        })
}

fn shed_ice(world: World<'_>, mob: Entity<'_>) {
    let drop_flag = match cracks(mob) {
        Cracks::Medium => DROPPED_ICE_1,
        Cracks::High => DROPPED_ICE_2,
        Cracks::Light => return,
    };
    let flags = flags(mob);
    if flags & drop_flag != 0 {
        return;
    }
    let (Some(stacks), Some(view)) = (STACKS.get(), mob.view()) else {
        return;
    };
    let Ok(shard) = fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(PRIMAL_ICE.to_owned())),
        ("count", Value::Int(1)),
    ])) else {
        return;
    };
    let [x, y, z] = view.position;
    if stacks
        .spawn(world, [x, y + 3.0, z], [0.0, 0.04, 0.0], &shard)
        .is_none()
    {
        return;
    }
    save_flags(mob, flags | drop_flag);
    play(
        world,
        view.position,
        "minecraft:block.amethyst_block.break",
        3.0,
    );
    play(world, view.position, "minecraft:block.glass.break", 2.0);
    play(world, view.position, "minecraft:entity.item.pickup", 15.0);
}

pub fn damage_allowed(world: World<'_>, mob: Entity<'_>, damage: &str) -> bool {
    if matches!(damage, "minecraft:fall" | "minecraft:in_wall") {
        return false;
    }
    if let (Some(entities), Some((_, direct))) = (
        ENTITIES.get(),
        MOB_AI.get().and_then(|ai| ai.damage_source()),
    ) && entities.with_entity(world, direct, |source| {
        matches!(
            crate::vanilla_type_path(source.type_id()),
            "arrow"
                | "spectral_arrow"
                | "trident"
                | "splash_potion"
                | "lingering_potion"
                | "area_effect_cloud"
        )
    }) == Some(true)
    {
        return false;
    }
    let bypass = TAGS.get().is_some_and(|tags| {
        tags.contains("damage_type", "minecraft:bypasses_invulnerability", damage)
    });
    let riding = MOBS
        .get()
        .is_some_and(|mobs| !mobs.passengers(mob).is_empty());
    (!sleeping(mob) || bypass) && !riding
}

fn priority(entity: Entity<'_>, kind: Option<&str>) -> Option<u8> {
    if kind == Some(lava_eater::ID) {
        Some(3)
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
        goal_phase::CONTINUE => {
            STATES.with(mob, |state| state.wake_ticks < WAKE_TICKS) == Some(true)
        }
        goal_phase::START => {
            save_flags(mob, flags(mob) & !SLEEPING);
            STATES.with(mob, |state| state.wake_ticks = 0);
            arena::show(world, mob, "awake", "");
            arena::hold(mob);
            false
        }
        goal_phase::TICK => {
            STATES.with(mob, |state| {
                state.wake_ticks = state.wake_ticks.saturating_add(1)
            });
            false
        }
        goal_phase::STOP => {
            arena::show(world, mob, "idle", "");
            false
        }
        _ => false,
    }
}

fn attack(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    match phase {
        goal_phase::CAN_START if !sleeping(mob) => {
            let (Some(own), Some((_, at)), Some(state)) = (
                mob.view(),
                haunted_guard::target(world, mob),
                STATES.with(mob, |state| *state),
            ) else {
                return false;
            };
            let next = state.choose_attack(world, distance_squared(own.position, at).sqrt());
            STATES.with(mob, |state| state.pending = next);
            next != Attack::Idle
        }
        goal_phase::CONTINUE => {
            STATES.with(mob, |state| state.frame < state.attack.duration()) == Some(true)
        }
        goal_phase::START => {
            if let Some(attack) = STATES.with(mob, |state| {
                state.attack = state.pending;
                state.frame = 0;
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
            STATES.with(mob, State::stop_attack);
            false
        }
        _ => false,
    }
}

fn attack_frame(world: World<'_>, mob: Entity<'_>) {
    let (Some(own), Some((attack, frame))) = (
        mob.view(),
        STATES.with(mob, |state| {
            state.frame = state.frame.saturating_add(1);
            (state.attack, state.frame)
        }),
    ) else {
        return;
    };
    let target = haunted_guard::target(world, mob).map(|(_, at)| at);
    if frame < attack.tracking_ticks()
        && let Some(at) = target
    {
        combat::face(mob, own.position, at);
    }
    let owner = MOBS.get().and_then(|mobs| mobs.uuid(mob));
    match (attack, frame) {
        (Attack::SmashLeft | Attack::SmashRight, 16) => melee(world, mob, own.position, attack),
        (Attack::DoubleSmash, 18) => melee(world, mob, own.position, attack),
        (Attack::DoubleSmash, 28) => {
            if let (Some(at), Some(owner)) = (target, owner) {
                spawn_target_rings(world, mob, owner, own.position[1], at);
            }
        }
        (Attack::SpikeSlam, 12) => {
            melee(world, mob, own.position, attack);
            if let Some(owner) = owner {
                radial_spikes(world, owner, own.position, 19, 8, 2);
            }
        }
        (Attack::SpikeRow, 14) => {
            if let (Some(at), Some(owner)) = (target, owner) {
                spike_rows(world, owner, mob.view().unwrap_or(own), at);
                if cracks(mob) == Cracks::High {
                    radial_spikes(world, owner, own.position, 7, 6, 1);
                }
            }
        }
        _ => {}
    }
}

fn spawn_target_rings(
    world: World<'_>,
    mob: Entity<'_>,
    owner: [u8; 16],
    y: f64,
    target: [f64; 3],
) {
    let cracks = cracks(mob);
    if cracks == Cracks::Light {
        return;
    }
    let height = [y.floor(), target[1] + 1.0];
    let rings = [
        (6, 2.5, TAU / 5.0, 0),
        (11, 3.5, PI / 5.0, 2),
        (14, 4.5, PI / 10.0, 4),
    ];
    let count = if cracks == Cracks::High { 3 } else { 2 };
    for (spikes, radius, offset, warmup) in rings.into_iter().take(count) {
        for spike in 0..spikes {
            let angle = f64::from(spike) * TAU / f64::from(spikes) + offset;
            terrain_attacks::ice_spike(
                world,
                owner,
                target[0] + angle.cos() * radius,
                target[2] + angle.sin() * radius,
                height,
                warmup,
                false,
            );
        }
    }
}

fn radial_spikes(
    world: World<'_>,
    owner: [u8; 16],
    at: [f64; 3],
    directions: u8,
    steps: u8,
    interval: u8,
) {
    for direction in 0..directions {
        let angle = f64::from(direction) * PI / f64::from(directions / 2);
        for step in 1..=steps {
            let radius = 1.25 * 1.15 * f64::from(step);
            terrain_attacks::ice_spike(
                world,
                owner,
                at[0] + angle.cos() * radius,
                at[2] + angle.sin() * radius,
                [at[1], at[1] + 2.0],
                step * interval,
                false,
            );
        }
    }
}

fn spike_rows(world: World<'_>, owner: [u8; 16], mob: EntityView, at: [f64; 3]) {
    let [x, y, z] = mob.position;
    let angle = (at[2] - z).atan2(at[0] - x);
    let yaw = f64::from(mob.yaw).to_radians();
    let height = [y.min(at[1]), y.max(at[1]) + 2.0];
    for i in 0..10 {
        let radius = 1.25 * f64::from(i + 1);
        let warmup = (1.25 * f64::from(i)) as u8;
        for side in [-1.1, 1.1] {
            terrain_attacks::ice_spike(
                world,
                owner,
                x + yaw.cos() * side + angle.cos() * radius,
                z + yaw.sin() * side + angle.sin() * radius,
                height,
                warmup,
                true,
            );
        }
    }
}

fn melee(world: World<'_>, mob: Entity<'_>, at: [f64; 3], attack: Attack) {
    let (Some(ai), Some(mobs)) = (MOB_AI.get(), MOBS.get()) else {
        return;
    };
    let (radius, height, arc, damage, shield, scale, lift, min_distance) = match attack {
        Attack::SpikeSlam => (4.5, 5.0, 100.0, 13.0, 80, 2.0, 0.5, 1.0e-4),
        Attack::DoubleSmash => (7.0, 6.0, 170.0, 13.0, 100, 2.0, 0.5, 1.0e-4),
        _ => (6.0, 5.0, 150.0, 12.0, 40, 1.2, 0.3, 0.001),
    };
    play(world, at, "legendary_monsters:endersent_attack", 1.0);
    arena::sweep(
        world,
        mob,
        radius,
        height,
        arc,
        |victim, view, [x, _, z]| {
            if matches!(
                mobs.kind(victim),
                Some(ID | "legendary_monsters:mossy_golem")
            ) {
                return;
            }
            if victim.flags() & ENTITY_BLOCKING == 0 && world.random_int(2) == Some(0) {
                victim.add_effect(FREEZE, 40, 5, false, true);
            }
            ai.attack(world, mob, victim.id(), damage);
            let scale = scale / (x * x + z * z).max(min_distance);
            combat::motion(
                victim,
                [
                    view.motion[0] + x * scale,
                    view.motion[1] + lift,
                    view.motion[2] + z * scale,
                ],
            );
            if view.kind & ENTITY_PLAYER != 0 && victim.flags() & ENTITY_BLOCKING != 0 {
                combat::disable_shield(victim, shield);
            }
        },
    );
}

fn play(world: World<'_>, at: [f64; 3], sound: &str, volume: f32) {
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(world, at, sound, 5, volume, 1.0);
    }
}

fn death(world: World<'_>, mob: Entity<'_>) {
    use moddedmc_api::entities::{EntityChange, SET_BODY_YAW, SET_HEAD_YAW, SET_YAW};

    // Only Frostbitten Golem faces a fixed direction during its death animation.
    mob.change(&EntityChange {
        mask: SET_YAW | SET_HEAD_YAW | SET_BODY_YAW,
        ..EntityChange::default()
    });
    mob.set_pitch(0.0);
    arena::show(world, mob, "death", "");
    shed_ice(world, mob);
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
                && let Some(targeting) = STATES.with(mob, |state| {
                    state.tick_cooldowns();
                    state.targeting
                })
            {
                let targeting = arena::select_target(world, mob, targeting, 2, priority);
                STATES.with(mob, |state| state.targeting = targeting);
                shed_ice(world, mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        WAKE => wake(phase, world, mob),
        SLEEP => arena::sleep(phase, world, mob, sleeping(mob), "sleep"),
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
        .set_base_experience_reward(registry, ID, 100)?;
    MOBS.get().ok_or(missing)?.on_death(registry, ID, death)?;
    effects.mob_sounds(
        registry,
        ID,
        "",
        "legendary_monsters:overgrown_colossus_hurt",
        "legendary_monsters:overgrown_colossus_death",
        BLOCK_STEP_SOUND,
    )?;
    // Freeze does not override the source effect's duration predicate.
    effects.register_custom_effect(
        registry,
        FREEZE,
        EffectCategory::Harmful,
        3_124_687,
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
    effects.on_effect(registry, ID, crate::encounters::effect_allowed)
}
