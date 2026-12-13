//! Quark's Foxhound and Shiba share ownership, feeding and petting. Each gets
//! the goals from its own registerGoals, in place of the wolf carrier's goals.
mod behavior;
mod interaction;
mod model;

use std::sync::OnceLock;

use fastnbt::ByteArray;
use moddedmc_api::{
    InterfaceUnavailable, Player, Pos, RegistrationError, Registry, containers,
    content::{self, Difficulty, World, WorldExtension},
    effects::SOUND_NEUTRAL,
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    equipment::SpawnRandom,
    mob_ai::{self, NativeGoal, native_goal_kind},
    mobs::{self, MobsExtension, SpawnCategory},
    player_damage::{self, DamageSource},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    FOXHOUND,
    shared::{self, HOST, Host},
};
use crate::{module_enabled, world_generation::Biomes};

pub(super) use behavior::{goal, world_tick};
pub(super) use interaction::interact;

const FIRE_RESISTANCE: &str = "minecraft:fire_resistance";
const HEALTH: &str = "minecraft:max_health";
const SHIBA_HEALTH: f32 = 20.;
const FOXHOUND_HEALTH: f32 = 30.;

struct Foxhounds {
    tame_chance: f64,
    speed_up_furnaces: bool,
    pettable: bool,
}

static FOXHOUNDS: OnceLock<Foxhounds> = OnceLock::new();
static IGNORE_SKYLIGHT: OnceLock<bool> = OnceLock::new();

pub(super) fn enabled() -> bool {
    module_enabled("foxhounds.json") || module_enabled("shiba.json")
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct State {
    // The native wolf can change this independently, for example on damage.
    #[serde(skip)]
    sitting: bool,
    collar_color: u8,
    #[serde(rename = "quark:PetTime")]
    last_pet: i64,
    is_blue: bool,
    #[serde(rename = "IsSlep")]
    resting: bool,
    #[serde(rename = "ticksUntilICanSleep")]
    sleep_delay: i32,
    #[serde(rename = "OhLawdHeComin")]
    potato_timer: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    mouth_item: Option<ByteArray>,
}

impl State {
    fn new(host: &Host, world: World<'_>, mob: Entity<'_>, fox: bool) -> Self {
        Self {
            sitting: host.mobs.ordered_to_sit(mob),
            collar_color: if fox { 1 } else { 14 },
            is_blue: fox
                && mob.view().is_some_and(|v| {
                    world.in_biome(block(v.position), "minecraft:soul_sand_valley") == Some(true)
                }),
            ..Self::default()
        }
    }

    fn read(host: &Host, mob: Entity<'_>) -> Option<Self> {
        Self::decode(host, mob, &host.mobs.state(mob)?)
    }

    fn decode(host: &Host, mob: Entity<'_>, data: &[u8]) -> Option<Self> {
        let mut state: Self = fastnbt::from_bytes(data).ok()?;
        state.sitting = host.mobs.ordered_to_sit(mob);
        Some(state)
    }

    fn save(&self, host: &Host, mob: Entity<'_>) -> bool {
        fastnbt::to_bytes(self).is_ok_and(|data| host.mobs.set_state(mob, &data))
    }

    fn wake(&mut self) {
        self.resting = false;
        self.sleep_delay = 100;
    }

    fn mouth(&self) -> Option<Vec<u8>> {
        self.mouth_item
            .as_ref()
            .map(|data| data.iter().map(|b| *b as u8).collect())
    }
}

fn block([x, y, z]: [f64; 3]) -> Pos {
    Pos {
        x: x.floor() as i32,
        y: y.floor() as i32,
        z: z.floor() as i32,
    }
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let mobs = mobs::require()?;
    for ext in [
        MobsExtension::PetsSeats,
        MobsExtension::AgeAndBreeding,
        MobsExtension::LogicalBreeding,
        MobsExtension::CarrierBreeding,
        MobsExtension::OffspringInitialization,
    ] {
        mobs.require_extension(ext)?;
    }
    mobs.require_native_pet_state()?;
    mobs::require_health()?.require_attributes()?;
    mob_ai::require_goals()?;
    for ext in [
        EntitiesExtension::WorldRandom,
        EntitiesExtension::Player,
        EntitiesExtension::Players,
        EntitiesExtension::WaterContact,
        EntitiesExtension::Senses,
        EntitiesExtension::DisplayName,
        EntitiesExtension::NativeMotion,
    ] {
        entities::require()?.require_extension(ext)?;
    }
    for ext in [
        WorldExtension::GameTime,
        WorldExtension::Surface,
        WorldExtension::Raycast,
        WorldExtension::BlockSolid,
        WorldExtension::Dimension,
    ] {
        content::require()?.require_extension(ext)?;
    }
    moddedmc_api::stacks::require_inspection()?;
    moddedmc_api::interaction::require_mob_hand_transaction()?;
    if module_enabled("foxhounds.json") {
        mob_ai::require_target_veto()?.require_active_filter()?;
        mobs::require_environment()?;
        entities::require()?.require_extension(EntitiesExtension::DamageAccepted)?;
        player_damage::require()?.require_source()?;
        containers::require()?.require_furnace_heat()?;
    }
    model::require()
}

pub(super) fn register(
    reg: &mut Registry<'_>,
    kind: &'static str,
    config: &Value,
) -> Result<(), RegistrationError> {
    let invalid = RegistrationError::InvalidDefinition;
    let host = HOST.get().ok_or(invalid)?;
    let fox = kind == FOXHOUND;
    shared::register(reg, kind)?;
    host.mobs.on_spawn_context(reg, kind, spawned)?;
    host.mobs.on_bred(reg, kind, offspring)?;
    let goals = mob_ai::require_goals().map_err(|_| invalid)?;
    let follow = NativeGoal::FollowOwner {
        speed: 1.,
        start: 10.,
        stop: 2.,
    };
    let look = NativeGoal::LookAt {
        target: "minecraft:player",
        range: 8.,
    };
    goals.add(reg, kind, 1, NativeGoal::Swim)?;
    goals.add(reg, kind, 2, NativeGoal::SitWhenOrderedTo)?;
    behavior::register(reg, host, kind)?;
    if fox {
        FOXHOUNDS
            .set(Foxhounds {
                tame_chance: config["tameChance"].as_f64().unwrap_or(0.05),
                speed_up_furnaces: config["foxhoundsSpeedUpFurnaces"].as_bool().unwrap_or(true),
                pettable: module_enabled("pat-the-dogs.json"),
            })
            .map_err(|_| RegistrationError::DuplicateId)?;
        mobs::require_environment()
            .map_err(|_| invalid)?
            .set_fire_immune(reg, kind)?;
        player_damage::require()
            .map_err(|_| invalid)?
            .on_pre_damage_with_source(reg, veto_bite)?;
        for (priority, goal) in [
            (3, NativeGoal::LeapAtTarget { motion: 0.4 }),
            (
                4,
                NativeGoal::MeleeAttack {
                    speed: 1.,
                    long_memory: true,
                },
            ),
            (9, follow),
            (13, look),
            (14, NativeGoal::LookAround),
            (1, NativeGoal::OwnerHurtByTarget),
            (
                2,
                NativeGoal::Revenge {
                    alert_others: false,
                },
            ),
            (3, NativeGoal::OwnerHurtTarget),
            (4, NativeGoal::Revenge { alert_others: true }),
            (
                5,
                NativeGoal::UntamedTarget {
                    target: "",
                    check_visibility: false,
                },
            ),
            (
                6,
                NativeGoal::UntamedTarget {
                    target: "minecraft:player",
                    check_visibility: false,
                },
            ),
        ] {
            goals.add(reg, kind, priority, goal)?;
        }
        host.effects.mob_sounds(
            reg,
            kind,
            "",
            "quark:entity.foxhound.hurt",
            "quark:entity.foxhound.death",
            "minecraft:entity.wolf.step",
        )?;
    } else {
        IGNORE_SKYLIGHT
            .set(config["ignoreAreasWithSkylight"].as_bool().unwrap_or(false))
            .map_err(|_| RegistrationError::DuplicateId)?;
        goals.add(reg, kind, 6, follow)?;
        host.ai
            .add_vanilla_tempt(reg, kind, "minecraft:bone", 7, 1., false)?;
        goals.add(reg, kind, 10, look)?;
        goals.add(reg, kind, 10, NativeGoal::LookAround)?;
        host.effects.mob_sounds(
            reg,
            kind,
            "",
            "quark:entity.shiba.hurt",
            "quark:entity.shiba.death",
            "quark:entity.shiba.step",
        )?;
        let group = &config["spawnConfig"];
        if let Some(biomes) = Biomes::load(&group["biomes"], &["#minecraft:is_mountain"], false) {
            shared::add_pool(
                reg,
                kind,
                SpawnCategory::Creature,
                group,
                &biomes.spawn_expression(None),
                [40, 1, 3],
            )?;
        }
    }
    host.mobs
        .add_carrier_breeding_goal(reg, kind, if fox { 5 } else { 8 }, 1.)?;
    host.ai.add_navigation_goal(
        reg,
        kind,
        native_goal_kind::WATER_AVOIDING_WANDER,
        if fox { 11 } else { 9 },
        1.,
    )
}

fn spawned(world: World<'_>, mob: Entity<'_>, _: u32, _: SpawnRandom<'_>) {
    let Some(host) = HOST.get() else { return };
    let fox = host.mobs.kind(mob) == Some(FOXHOUND);
    let state = State::new(host, world, mob, fox);
    state.save(host, mob);
    model::show(host, world, mob, &state, fox);
}

fn offspring(world: World<'_>, parent: Entity<'_>, _: Entity<'_>, baby: Entity<'_>) {
    let Some(host) = HOST.get() else { return };
    let fox = host.mobs.kind(parent) == Some(FOXHOUND);
    let mut state = State::new(host, world, baby, fox);
    state.is_blue = fox && State::read(host, parent).is_some_and(|s| s.is_blue);
    if let Some(owner) = host.mobs.pet_owner(parent) {
        tame(host, baby, owner, false, fox);
    }
    state.save(host, baby);
    model::show(host, world, baby, &state, fox);
}

fn tame(host: &Host, mob: Entity<'_>, owner: [u8; 16], sitting: bool, fox: bool) -> bool {
    if !host.mobs.update_native_pet(mob, owner, sitting) {
        return false;
    }
    host.mobs.make_persistent(mob);
    restore_health(mob, fox, true);
    true
}

fn restore_health(mob: Entity<'_>, fox: bool, fill: bool) {
    let Ok(health) = mobs::require_health() else {
        return;
    };
    let max = if fox { FOXHOUND_HEALTH } else { SHIBA_HEALTH };
    health.set_attribute(mob, HEALTH, f64::from(max));
    if fill {
        health.set(mob, max);
    }
}

pub(super) fn prey(world: World<'_>, candidate: Entity<'_>) -> bool {
    match candidate.type_id().trim_start_matches("minecraft:") {
        "player" => world.difficulty() != Some(Difficulty::Peaceful),
        "sheep" | "rabbit" => true,
        _ => false,
    }
}

fn resists(host: &Host, victim: Entity<'_>) -> bool {
    host.effects.has_effect(victim, FIRE_RESISTANCE) == Some(true)
        || victim
            .attribute_value("minecraft:burning_time")
            .is_some_and(|time| time <= 0.)
}

fn veto_bite(world: World<'_>, victim: Player<'_>, source: DamageSource<'_>) -> bool {
    let (Some(host), Some(attacker)) = (HOST.get(), source.direct) else {
        return false;
    };
    source.damage_type == "minecraft:mob_attack"
        && host.mobs.kind(attacker) == Some(FOXHOUND)
        && (world.difficulty() == Some(Difficulty::Peaceful)
            || victim.with_entity_context(|_, entity| resists(host, entity)) == Some(true))
}

pub(super) fn strike(host: &Host, victim: Entity<'_>) {
    if !resists(host, victim) {
        host.mobs.set_on_fire(victim, 100);
    }
}

pub(super) fn wake(host: &Host, mob: Entity<'_>) {
    if let Some(mut state) = State::read(host, mob) {
        state.wake();
        state.save(host, mob);
    }
}

pub(super) fn tick(host: &Host, world: World<'_>, mob: Entity<'_>) {
    if mob.flags() & ENTITY_ALIVE == 0 {
        return;
    }
    let fox = host.mobs.kind(mob) == Some(FOXHOUND);
    let Some(data) = host.mobs.state(mob) else {
        return;
    };
    let mut state: State = if data.is_empty() {
        // A wolf from the earlier catalogue-only release has no logical payload.
        let initial = State::new(host, world, mob, fox);
        initial.save(host, mob);
        initial
    } else if let Some(state) = State::decode(host, mob, &data) {
        state
    } else {
        return;
    };
    let Some(view) = mob.view() else { return };
    behavior::tick(host, world, mob, &mut state, fox, view.position);
    model::animate(host, world, mob, &state, fox, view);
}

pub(super) fn death(world: World<'_>, mob: Entity<'_>) {
    behavior::remove(world, mob.id());
    model::remove(world, mob.id());
}
