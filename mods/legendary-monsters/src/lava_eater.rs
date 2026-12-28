//! Lava Eater encounter from Legendary Monsters 2.2.4.

use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::BLOCK_STEP_SOUND,
    content::World,
    entities::{ENTITY_BLOCKING, ENTITY_PLAYER, EntitiesExtension, Entity},
    mob_ai::{Goal, goal_control, goal_phase},
    mobs::{self, MobHealth},
    tags::Tags,
};

use crate::{
    EFFECTS, ENTITIES, MOB_AI, MOBS,
    ancient_guardian::combat,
    arena::{self, Runtime, TargetState, distance_squared},
    haunted_guard, terrain_attacks,
};

pub const ID: &str = "legendary_monsters:lava_eater";
const SLEEPING: &[u8] = b"LML\x01";
const AWAKE: &[u8] = b"LML\x00";
const TARGET: u64 = 0x4c4d_9200;
const WAKE: u64 = 0x4c4d_9201;
const SLEEP: u64 = 0x4c4d_9202;
const ATTACK: u64 = 0x4c4d_9203;
const CHASE: u64 = 0x4c4d_9204;
const ATTACK_FLAGS: u32 = goal_control::MOVE | goal_control::LOOK | goal_control::JUMP;
const WAKE_TICKS: u8 = 20;
const WAKE_DISTANCE: f64 = 15.0;
const DEATH_TICKS: u8 = 60;
const SMASH_ANCHOR_COOLDOWN: u16 = 100;
const SLAM_COOLDOWN: u16 = 200;
const BREATH_COOLDOWN: u16 = 160;
const DIG_COOLDOWN: u16 = 300;

static TAGS: OnceLock<Tags> = OnceLock::new();
static HEALTH: OnceLock<MobHealth> = OnceLock::new();
static STATES: Runtime<State> = Runtime::new();

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum Attack {
    #[default]
    Idle,
    Bite,
    Spin,
    Breath,
    Slam,
    Dig,
}

impl Attack {
    const fn clip(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Bite => "attack",
            Self::Spin => "spin",
            Self::Breath => "fire2",
            Self::Slam => "Slam",
            Self::Dig => "digAttack",
        }
    }

    const fn duration(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Bite => 24,
            Self::Spin | Self::Slam => 48,
            Self::Breath => 80,
            Self::Dig => 104,
        }
    }

    const fn tracking_ticks(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Bite => 18,
            Self::Spin | Self::Slam => 15,
            Self::Breath => 20,
            Self::Dig => 64,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct State {
    pending: Attack,
    attack: Attack,
    frame: u8,
    wake: u8,
    repath: u64,
    spin_cooldown: u16,
    breath_cooldown: u16,
    slam_cooldown: u16,
    dig_cooldown: u16,
    target: TargetState,
}

impl State {
    fn tick_cooldowns(&mut self) {
        self.spin_cooldown = self.spin_cooldown.saturating_sub(1);
        self.breath_cooldown = self.breath_cooldown.saturating_sub(1);
        self.slam_cooldown = self.slam_cooldown.saturating_sub(1);
        self.dig_cooldown = self.dig_cooldown.saturating_sub(1);
    }

    fn choose_attack(self, world: World<'_>, distance: f64) -> Attack {
        let usual_roll = || world.random_int(40).is_some_and(|roll| roll < 16);
        if distance < 4.5 && usual_roll() {
            Attack::Bite
        } else if distance < 5.0 && usual_roll() && self.spin_cooldown == 0 {
            Attack::Spin
        } else if distance < 7.0 && usual_roll() && self.breath_cooldown == 0 {
            Attack::Breath
        } else if distance < 5.0 && usual_roll() && self.slam_cooldown == 0 {
            Attack::Slam
        } else if distance > 6.0
            && distance < 12.0
            && world.random_int(20).is_some_and(|roll| roll < 9)
            && self.dig_cooldown == 0
        {
            Attack::Dig
        } else {
            Attack::Idle
        }
    }

    fn stop_attack(&mut self) {
        match self.attack {
            Attack::Spin => self.spin_cooldown = SMASH_ANCHOR_COOLDOWN,
            Attack::Breath => self.breath_cooldown = BREATH_COOLDOWN,
            Attack::Slam => self.slam_cooldown = SLAM_COOLDOWN,
            Attack::Dig => self.dig_cooldown = DIG_COOLDOWN,
            Attack::Bite | Attack::Idle => {}
        }
        self.attack = Attack::Idle;
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = TAGS.set(moddedmc_api::tags::require()?);
    let health = mobs::require_health()?;
    health.require_death_animation()?;
    let _ = HEALTH.set(health);
    mobs::require_policies()?;
    moddedmc_api::effects::require()?.require_mob_sounds()?;
    let entities = moddedmc_api::entities::require()?;
    entities.require_extension(EntitiesExtension::Carriers)?;
    entities.require_extension(EntitiesExtension::CombatEffects)?;
    Ok(())
}

pub fn spawned_from_structure(mob: Entity<'_>, nbt: &[u8]) {
    if let Some(mobs) = MOBS.get()
        && fastnbt::from_bytes::<HashMap<String, Value>>(nbt)
            .is_ok_and(|fields| fields.get("is_Sleep") == Some(&Value::Byte(1)))
    {
        mobs.set_state(mob, SLEEPING);
    }
}

pub fn sleeping(mob: Entity<'_>) -> bool {
    MOBS.get().and_then(|mobs| mobs.state(mob)).as_deref() == Some(SLEEPING)
}

pub fn damage_allowed(world: World<'_>, mob: Entity<'_>, damage: &str) -> bool {
    if matches!(
        damage,
        "minecraft:in_fire"
            | "minecraft:on_fire"
            | "minecraft:hot_floor"
            | "minecraft:lava"
            | "minecraft:fall"
            | "minecraft:in_wall"
    ) {
        return false;
    }
    if let (Some(entities), Some((_, direct))) = (
        ENTITIES.get(),
        MOB_AI.get().and_then(|ai| ai.damage_source()),
    ) && entities.with_entity(world, direct, |source| {
        matches!(
            crate::vanilla_type_path(source.type_id()),
            "arrow" | "spectral_arrow" | "trident"
        )
    }) == Some(true)
    {
        return false;
    }
    let digging = STATES.with(mob, |state| {
        state.attack == Attack::Dig && state.frame <= 54
    }) == Some(true);
    let bypass = TAGS.get().is_some_and(|tags| {
        tags.contains("damage_type", "minecraft:bypasses_invulnerability", damage)
    });
    let riding = MOBS
        .get()
        .is_some_and(|mobs| !mobs.passengers(mob).is_empty());
    (!sleeping(mob) && !digging || bypass) && !riding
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
            arena::show(world, mob, "awaken", "");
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
            if STATES.with(mob, |state| state.attack) == Some(Attack::Dig) {
                eject(world, mob);
            }
            STATES.with(mob, State::stop_attack);
            false
        }
        _ => false,
    }
}

fn eject(world: World<'_>, mob: Entity<'_>) {
    let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
        return;
    };
    for rider in mobs.passengers(mob) {
        entities.with_entity(world, rider, |passenger| passenger.stop_riding());
    }
}

fn attack_frame(world: World<'_>, mob: Entity<'_>) {
    let (Some(own), Some((attack, frame))) = (
        mob.view(),
        STATES.with(mob, |state| {
            let frame = state.frame;
            state.frame = frame.saturating_add(1);
            (state.attack, frame)
        }),
    ) else {
        return;
    };
    let target = haunted_guard::target(world, mob);
    if frame < attack.tracking_ticks()
        && let Some((_, position)) = target
    {
        combat::face(mob, own.position, position);
    }
    match (attack, frame) {
        (Attack::Bite, 3) => play(
            world,
            own.position,
            "minecraft:entity.evoker_fangs.attack",
            1.0,
        ),
        (Attack::Bite, 8) => sweep(world, mob, 4.5, 3.0, 100.0, 8.0, Attack::Bite),
        (Attack::Spin, 13) => {
            sweep(world, mob, 6.7, 3.0, 140.0, 12.0, Attack::Spin);
            play(
                world,
                own.position,
                "legendary_monsters:posessed_paladin_attack",
                2.0,
            );
        }
        (Attack::Slam, 28) => {
            play(
                world,
                own.position,
                "minecraft:entity.dragon_fireball.explode",
                2.0,
            );
            sweep(world, mob, 7.5, 6.0, 200.0, 16.0, Attack::Slam);
            terrain_attacks::fire_strike(world, mob, own.position);
        }
        (Attack::Breath, 6..=59) => {
            play(
                world,
                own.position,
                "minecraft:entity.warden.sonic_charge",
                1.0,
            );
            if frame == 13 {
                terrain_attacks::breath(world, mob, own.position);
            }
        }
        (Attack::Dig, _) => dig(world, mob, own.position, target, frame),
        _ => {}
    }
}

fn dig(
    world: World<'_>,
    mob: Entity<'_>,
    at: [f64; 3],
    target: Option<(i32, [f64; 3])>,
    frame: u8,
) {
    if frame == 25 {
        mob.add_effect("minecraft:invisibility", 25, 0, false, false);
    }
    if (11..35).contains(&frame) && moddedmc_api::tick_count().is_multiple_of(2) {
        play(world, at, "minecraft:block.rooted_dirt.break", 2.0);
    }
    let (Some((target_id, position)), Some(mobs), Some(entities)) =
        (target, MOBS.get(), ENTITIES.get())
    else {
        return;
    };
    if frame == 54 && mobs.passengers(mob).is_empty() {
        entities.with_entity(world, target_id, |rider| {
            if rider.flags() & ENTITY_BLOCKING == 0 {
                rider.start_riding(mob.id(), true);
            } else if rider
                .view()
                .is_some_and(|view| view.kind & ENTITY_PLAYER != 0)
            {
                combat::disable_shield(rider, 200);
            }
        });
    }
    match frame {
        27..=50 if distance_squared(at, position) < 225.0 => mob.set_position(position),
        54..=90 if distance_squared(at, position) < 9.0 && !mobs.passengers(mob).is_empty() => {
            let damage = entities
                .with_entity(world, target_id, |rider| mobs.health(rider))
                .flatten()
                .map_or(10.0, |(_, maximum)| 10.0 + maximum * 0.01);
            sweep(world, mob, 2.0, 5.0, 560.0, damage, Attack::Dig);
            if moddedmc_api::tick_count().is_multiple_of(5) {
                mobs.heal(mob, 2.0);
            }
        }
        93 => eject(world, mob),
        95 => mob.set_position([position[0] + 2.0, position[1], position[2]]),
        _ => {}
    }
}

fn sweep(
    world: World<'_>,
    mob: Entity<'_>,
    radius: f64,
    height: f64,
    arc: f64,
    damage: f32,
    attack: Attack,
) {
    let (Some(ai), Some(mobs)) = (MOB_AI.get(), MOBS.get()) else {
        return;
    };
    arena::sweep(
        world,
        mob,
        radius,
        height,
        arc,
        |victim, view, [x, _, z]| {
            if mobs.kind(victim) == Some(ID) {
                return;
            }
            if attack == Attack::Bite {
                mobs.set_on_fire(victim, 80);
            }
            ai.attack(world, mob, victim.id(), damage);
            if matches!(attack, Attack::Spin | Attack::Slam) {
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
            if attack != Attack::Dig
                && view.kind & ENTITY_PLAYER != 0
                && victim.flags() & ENTITY_BLOCKING != 0
            {
                combat::disable_shield(victim, 40);
            }
        },
    );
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
                && let Some(target) = STATES.with(mob, |state| {
                    state.tick_cooldowns();
                    state.target
                })
            {
                let target =
                    arena::select_target(world, mob, target, 2, arena::player_and_golem_priority);
                STATES.with(mob, |state| state.target = target);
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

fn death(world: World<'_>, mob: Entity<'_>) {
    arena::show(world, mob, "death", "");
    eject(world, mob);
    if let Some(health) = HEALTH.get() {
        health.set_death_animation_ticks(mob, DEATH_TICKS);
    }
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let ai = MOB_AI.get().ok_or(missing)?;
    let effects = EFFECTS.get().ok_or(missing)?;
    mobs::require_policies()
        .map_err(|_| missing)?
        .set_base_experience_reward(registry, ID, 5)?;
    MOBS.get().ok_or(missing)?.on_death(registry, ID, death)?;
    effects.mob_sounds(
        registry,
        ID,
        "",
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
    mobs::require_structure_mobs()
        .map_err(|_| missing)?
        .on_load(registry, ID, crate::encounters::structure_init)?;
    effects.on_effect(registry, ID, crate::encounters::effect_allowed)
}
