//! Quark 4.1-490 MonsterBoxBlockEntity and MonsterBoxModule.
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos,
    abi::{self, ContentEvent},
    container_loot::{self, ContainerLoot},
    content::{Content, Difficulty, World, WorldExtension, state_properties},
    effects::{self, Effects, SOUND_BLOCKS},
    entities::{self, Entities, EntitiesExtension, EntityChange},
    living_death::{self, Death},
    mobs::{self, Mobs, MobsExtension},
    worldgen_features::{self, Features},
};

use crate::{CONTENT, item_id};

mod generation;
pub(crate) use generation::{TAG, generate, register};

pub(crate) const ID: &str = "quark:monster_box";
const SPAWNS: &str = "quark:misc/monster_box_spawns";
const LOOT: &str = "quark:misc/monster_box";
const MARKER: &str = "quark:monster_box_spawned";
const GROWL: &str = "quark:block.monster_box.growl";
const BREAK_TICKS: u8 = 41;
const SPECTATOR: i32 = 3;

struct Host {
    mobs: Mobs,
    effects: Effects,
    entities: Entities,
    loot: ContainerLoot,
    features: Features,
    states: state_properties::StateProperties,
    config: Config,
}

struct Config {
    range_sq: f64,
    min_mobs: i32,
    max_mobs: i32,
    extra_loot: bool,
    chance: f64,
    min_y: i32,
    max_y: i32,
    search: i32,
    dimensions: Vec<String>,
}

impl Config {
    fn load() -> Self {
        let json = std::fs::read_to_string(moddedmc_api::data_dir().join("monster-box.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .unwrap_or_default();
        let int = |key: &str, default| {
            json[key]
                .as_i64()
                .and_then(|v| i32::try_from(v).ok())
                .unwrap_or(default)
        };
        let dimensions = json["dimensions"]["dimensions"]
            .as_array()
            .or_else(|| json["dimensions"].as_array())
            .map(|ids| {
                ids.iter()
                    .filter_map(|id| id.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_else(|| vec![String::from("minecraft:overworld")]);
        Self {
            range_sq: json["activationRange"].as_f64().unwrap_or(2.5).powi(2),
            min_mobs: int("minMobCount", 5).clamp(0, 256),
            max_mobs: int("maxMobCount", 8).clamp(0, 256),
            extra_loot: json["enableExtraLootTable"] != false,
            chance: json["chancePerChunk"]
                .as_f64()
                .unwrap_or(0.2)
                .clamp(0., 256.),
            min_y: int("minY", -50),
            max_y: int("maxY", 0),
            search: int("searchRange", 15),
            dimensions,
        }
    }
}

static HOST: OnceLock<Host> = OnceLock::new();
static STATE: OnceLock<u32> = OnceLock::new();

// Java's breakProgress is transient. A replacement or unload cancels a countdown.
#[derive(Default)]
struct Progress {
    incarnation: u64,
    ticks: u8,
}

type Timers = HashMap<(usize, Pos), Progress>;
static TIMERS: OnceLock<Mutex<Timers>> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    if !crate::module_enabled("monster-box.json") {
        return Ok(());
    }
    content.require_active_entity_tick_end()?;
    for ext in [
        WorldExtension::MobWorldQueries,
        WorldExtension::Random,
        WorldExtension::RandomDistributions,
        WorldExtension::Destroy,
        WorldExtension::ContentEntityTransaction,
    ] {
        content.require_extension(ext)?;
    }
    let config = Config::load();
    if config.extra_loot {
        living_death::require()?;
    }
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::SpawnContext)?;
    let entities = entities::require()?;
    for ext in [
        EntitiesExtension::Movement,
        EntitiesExtension::Players,
        EntitiesExtension::Player,
        EntitiesExtension::Data,
        EntitiesExtension::CombatEffects,
    ] {
        entities.require_extension(ext)?;
    }
    let effects = effects::require()?;
    effects.require_game_events()?;
    let loot = container_loot::require()?;
    loot.require_luck_rolls()?;
    let features = worldgen_features::require()?;
    let _ = HOST.set(Host {
        mobs,
        effects,
        entities,
        loot,
        features,
        states: state_properties::require()?,
        config,
    });
    Ok(())
}

pub(crate) fn active() -> bool {
    HOST.get().is_some()
}

pub(crate) fn extra_loot() -> bool {
    HOST.get().is_some_and(|host| host.config.extra_loot)
}

pub(crate) fn is_box(state: u32) -> bool {
    if !active() {
        return false;
    }
    if STATE.get().is_none()
        && let Some(id) = CONTENT.get().and_then(|c| c.state(ID))
    {
        let _ = STATE.set(id);
    }
    STATE.get() == Some(&state)
}

pub(crate) fn forget_removed(world: World<'_>, events: &[ContentEvent]) {
    let Some(timers) = TIMERS.get() else { return };
    let mut timers = timers.lock().unwrap_or_else(PoisonError::into_inner);
    if !timers.is_empty() {
        for event in events {
            if event.reason == abi::UNLOADED
                || (is_box(event.previous) && event.previous != event.state)
            {
                timers.remove(&(world.id(), event.position));
            }
        }
    }
}

fn player_near(host: &Host, world: World<'_>, center: [f64; 3]) -> bool {
    host.entities.players(world).into_iter().any(|id| {
        host.entities.with_entity(world, id, |actor| {
            let Some(view) = actor.view() else {
                return false;
            };
            view.position
                .into_iter()
                .zip(center)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f64>()
                < host.config.range_sq
                && host
                    .mobs
                    .game_mode(actor)
                    .is_some_and(|mode| mode != SPECTATOR)
        }) == Some(true)
    })
}

pub(crate) fn tick(world: World<'_>, pos: Pos, state: u32, incarnation: u64) {
    let Some(host) = HOST.get() else { return };
    if matches!(world.difficulty(), None | Some(Difficulty::Peaceful)) {
        return;
    }
    let key = (world.id(), pos);
    let timers = TIMERS.get_or_init(Mutex::default);
    let progress = timers
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
        .filter(|timer| timer.incarnation == incarnation)
        .map_or(0, |timer| timer.ticks);
    let particle = if progress == 0 {
        "minecraft:flame"
    } else {
        "minecraft:large_smoke"
    };
    let at = [pos.x, pos.y, pos.z].map(|base| f64::from(base) + rand::random::<f64>());
    host.effects.particles(world, particle, at, [0.; 3], 0., 1);
    if progress == 0 {
        if !player_near(host, world, pos.center()) {
            return;
        }
        host.effects
            .play_sound(world, pos.center(), GROWL, SOUND_BLOCKS, 0.5, 1.);
    }
    if progress + 1 < BREAK_TICKS {
        timers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                key,
                Progress {
                    incarnation,
                    ticks: progress + 1,
                },
            );
        return;
    }
    timers
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&key);
    if world
        .entity_snapshot(pos)
        .is_some_and(|snapshot| snapshot.state == state && snapshot.incarnation == incarnation)
        && world.destroy(pos, false)
    {
        spawn_mobs(host, world, pos);
    }
}

fn spawn_mobs(host: &Host, world: World<'_>, pos: Pos) {
    let config = &host.config;
    let count = config.min_mobs
        + world
            .random_int((config.max_mobs - config.min_mobs + 1).max(1))
            .unwrap_or(0);
    let marker = fastnbt::to_bytes(&fastnbt::nbt!({"spawned": 1i8})).ok();
    for _ in 0..count {
        let Some(eggs) = host.loot.roll_with_luck(world, SPAWNS, 0., rand::random()) else {
            continue;
        };
        for egg in eggs {
            let Some(item) = item_id(&egg) else { continue };
            let Some(kind) = item.strip_suffix("_spawn_egg") else {
                continue;
            };
            let Some(id) = host.mobs.spawn_with_reason(
                world,
                kind,
                pos.center(),
                abi::vanilla_spawn_reason::SPAWNER,
            ) else {
                continue;
            };
            host.entities.with_entity(world, id, |mob| {
                let motion = std::array::from_fn(|_| {
                    (f64::from(world.random_float().unwrap_or(0.5)) - 0.5) * 0.4
                });
                mob.change(&EntityChange {
                    mask: entities::SET_MOTION,
                    motion,
                    ..Default::default()
                });
                if let Some(marker) = &marker {
                    mob.set_data(MARKER, marker);
                }
            });
        }
    }
    host.effects
        .emit_game_event(world, "minecraft:entity_place", pos.center(), None);
}

pub(crate) fn drops(death: &Death<'_>) -> Vec<Vec<u8>> {
    let Some(host) = HOST.get() else {
        return Vec::new();
    };
    if !host.config.extra_loot
        || death.victim.data(MARKER).is_none()
        || host
            .mobs
            .boolean_gamerule(death.world, "minecraft:mob_drops")
            != Some(true)
    {
        return Vec::new();
    }
    let Some(credit) = host.mobs.kill_credit(death.victim) else {
        return Vec::new();
    };
    let Some(luck) = host
        .entities
        .with_entity(death.world, credit, |attacker| {
            attacker.as_player()?;
            Some(attacker.attribute_value("minecraft:luck").unwrap_or(0.) as f32)
        })
        .flatten()
    else {
        return Vec::new();
    };
    host.loot
        .roll_with_luck(death.world, LOOT, luck, rand::random())
        .unwrap_or_default()
}
