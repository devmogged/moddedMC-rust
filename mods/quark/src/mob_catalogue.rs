//! Released mob identities, spawn pools, and loot tables.
mod caves;
mod stoneling;
pub(crate) use stoneling::{clean_up, use_heart};
mod toretoise;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{Difficulty, World, WorldExtension},
    entities::{self, Entity},
    items::{self, Item},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    resources, tags,
};

use crate::{CONTENT, module_enabled};

const SHIBA: &str = "quark:shiba";
const FOXHOUND: &str = "quark:foxhound";
const WRAITH: &str = "quark:wraith";

const SPAWN_POOLS: &[(&str, &str, &str, [i32; 3])] = &[
    (
        FOXHOUND,
        "spawnConfig",
        "minecraft:nether_wastes|minecraft:basalt_deltas",
        [30, 1, 2],
    ),
    (
        FOXHOUND,
        "lesserSpawnConfig",
        "minecraft:soul_sand_valley",
        [2, 1, 1],
    ),
    (
        WRAITH,
        "spawnConfig",
        "minecraft:soul_sand_valley",
        [5, 1, 3],
    ),
];

struct Species {
    name: &'static str,
    label: &'static str,
    config: &'static str,
    carrier: &'static str,
    width: f32,
    height: f32,
    attributes: &'static [(&'static str, f64)],
}

const SPECIES: &[Species] = &[
    Species {
        name: "crab",
        label: "Crab",
        config: "crabs.json",
        carrier: "frog",
        width: 0.9,
        height: 0.5,
        attributes: &[
            ("minecraft:max_health", 20.0),
            ("minecraft:movement_speed", 0.25),
            ("minecraft:armor", 3.0),
            ("minecraft:armor_toughness", 2.0),
            ("minecraft:knockback_resistance", 0.5),
        ],
    },
    Species {
        name: "stoneling",
        label: "Stoneling",
        config: "stonelings.json",
        carrier: "silverfish",
        width: 0.5,
        height: 0.9,
        attributes: &[
            ("minecraft:max_health", 8.0),
            ("minecraft:knockback_resistance", 1.0),
            ("minecraft:step_height", 1.0),
        ],
    },
    Species {
        name: "wraith",
        label: "Wraith",
        config: "wraiths.json",
        carrier: "zombie",
        width: 0.6,
        height: 1.95,
        attributes: &[
            ("minecraft:max_health", 20.0),
            ("minecraft:follow_range", 35.0),
            ("minecraft:movement_speed", 0.28),
            ("minecraft:attack_damage", 3.0),
            ("minecraft:knockback_resistance", 1.0),
            ("minecraft:armor", 0.0),
            ("minecraft:spawn_reinforcements", 0.0),
        ],
    },
    Species {
        name: "foxhound",
        label: "Foxhound",
        config: "foxhounds.json",
        carrier: "wolf",
        width: 0.8,
        height: 0.8,
        attributes: &[("minecraft:max_health", 8.0)],
    },
    Species {
        name: "shiba",
        label: "Shiba",
        config: "shiba.json",
        carrier: "wolf",
        width: 0.8,
        height: 0.8,
        attributes: &[
            ("minecraft:max_health", 8.0),
            ("minecraft:attack_damage", 4.0),
        ],
    },
    Species {
        name: "toretoise",
        label: "Oretoise",
        config: "toretoises.json",
        carrier: "turtle",
        width: 2.0,
        height: 1.0,
        attributes: &[
            ("minecraft:max_health", 60.0),
            ("minecraft:movement_speed", 0.08),
            ("minecraft:knockback_resistance", 1.0),
            ("minecraft:step_height", 1.0),
        ],
    },
    Species {
        name: "forgotten",
        label: "Forgotten",
        config: "forgotten.json",
        carrier: "skeleton",
        width: 0.7,
        height: 2.4,
        attributes: &[
            ("minecraft:movement_speed", 0.3),
            ("minecraft:max_health", 60.0),
            ("minecraft:knockback_resistance", 1.0),
        ],
    },
];

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    if module_enabled("stonelings.json") || module_enabled("toretoises.json") {
        caves::require()?;
    }
    if module_enabled("stonelings.json") {
        stoneling::require()?;
    }
    if module_enabled("toretoises.json") {
        toretoise::require()?;
    }
    mobs::require()?.require_extension(MobsExtension::NaturalSpawns)?;
    mobs::require_spawn_eggs()?;
    mobs::require_loot()?.require_select_default()?;
    moddedmc_api::content::require()?.require_extension(WorldExtension::MonsterSpawnDark)?;
    entities::require()?.require_extension(entities::EntitiesExtension::MobGeometry)
}

// The SDK has one goal dispatcher per mod, shared by logical and vanilla mobs.
pub(crate) fn register_goals() -> Result<(), RegistrationError> {
    if module_enabled("stonelings.json") || module_enabled("feeding-trough.json") {
        moddedmc_api::mob_ai::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_goal(|phase, key, world, mob| {
                match caves::HOST.get().and_then(|host| host.mobs.kind(mob)) {
                    Some(stoneling::ID) => stoneling::goal(phase, key, world, mob),
                    _ => crate::trough::goal(phase, key, world, mob),
                }
            })?;
    }
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let mobs = mobs::require().map_err(|_| missing)?;
    let eggs = mobs::require_spawn_eggs().map_err(|_| missing)?;
    let entities = entities::require().map_err(|_| missing)?;
    let items = items::require().map_err(|_| missing)?;
    let resources = resources::require().map_err(|_| missing)?;
    for species in SPECIES {
        let id = format!("quark:{}", species.name);
        let egg = format!("{id}_spawn_egg");
        if !module_enabled(species.config) {
            resources.disable_pack_item(reg, &egg)?;
            continue;
        }
        mobs.add_mob(
            reg,
            &Mob {
                id: &id,
                carrier: &format!("minecraft:{}", species.carrier),
                attributes: species.attributes,
            },
        )?;
        entities.mob_geometry(
            reg,
            &id,
            [species.width, species.height, species.height * 0.85],
            false,
            "",
        )?;
        items.add_item(
            reg,
            &Item {
                id: &egg,
                display_name: &format!("{} Spawn Egg", species.label),
                carrier: &format!("minecraft:{}_spawn_egg", species.carrier),
                model: &format!("minecraft:item/{}_spawn_egg", species.carrier),
            },
        )?;
        eggs.bind(reg, &egg, &id)?;
        if id != SHIBA {
            mobs.on_death(reg, &id, select_loot)?;
        }
        if id == stoneling::ID {
            stoneling::register(reg, &crate::world_generation::read(species.config))?;
            continue;
        }
        if id == toretoise::ID {
            toretoise::register(reg, &crate::world_generation::read(species.config))?;
            continue;
        }
        if id != WRAITH && id != FOXHOUND {
            continue;
        }
        let config = std::fs::read_to_string(moddedmc_api::data_dir().join(species.config))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
        for &(kind, name, biomes, defaults) in SPAWN_POOLS {
            if kind != id {
                continue;
            }
            let group = config.as_ref().and_then(|value| value.get(name));
            let setting = |key, default| {
                group
                    .and_then(|value| value.get(key)?.as_i64())
                    .and_then(|value| i32::try_from(value).ok())
                    .unwrap_or(default)
            };
            let weight = setting("spawnWeight", defaults[0]);
            if weight <= 0 {
                continue;
            }
            let min_count = setting("minGroupSize", defaults[1]).clamp(1, 64);
            let max_count = setting("maxGroupSize", defaults[2]).clamp(min_count, 64);
            mobs.add_spawn(
                reg,
                &Spawn {
                    kind,
                    biomes,
                    category: SpawnCategory::Monster,
                    weight,
                    min_count,
                    max_count,
                    location: SpawnLocation::OnGroundDefaultMob,
                    carrier_rules: false,
                },
                can_spawn,
            )?;
        }
    }
    Ok(())
}

fn select_loot(world: World<'_>, entity: Entity<'_>) {
    let Some(kind) = mobs::require().ok().and_then(|api| api.kind(entity)) else {
        return;
    };
    if kind == stoneling::ID {
        stoneling::death(world, entity);
        return;
    }
    if let Some(name) = kind.strip_prefix("quark:")
        && let Ok(loot) = mobs::require_loot()
    {
        loot.select_default(entity, &format!("quark:entities/{name}"));
    }
}

fn can_spawn(world: World<'_>, spawn: &SpawnCheck<'_>) -> bool {
    let pos = spawn.position;
    let floor = Pos {
        y: pos.y - 1,
        ..pos
    };
    let mut state = [0];
    if !world.read(&[floor], &mut state) {
        return false;
    }
    if spawn.kind == stoneling::ID {
        return stoneling::can_spawn(world, spawn, state[0]);
    }
    if spawn.kind == toretoise::ID {
        return toretoise::can_spawn(world, spawn, state[0]);
    }
    let Some((name, tags)) = CONTENT
        .get()
        .and_then(|content| content.describe_state(state[0]))
        .zip(tags::require().ok())
    else {
        return false;
    };
    let block = name.split('[').next().unwrap_or(&name);
    let floor_is = |tag| tags.contains("block", tag, block);
    match spawn.kind {
        FOXHOUND => {
            floor_is("quark:foxhound_spawnable")
                && world
                    .difficulty()
                    .is_some_and(|difficulty| difficulty != Difficulty::Peaceful)
        }
        WRAITH => floor_is("quark:wraith_spawnable") && world.monster_spawn_dark(pos) == Some(true),
        _ => false,
    }
}
