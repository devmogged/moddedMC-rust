//! Biome-pool spawns for Nulljaw, Barbed Pagif, Moop and Mossback.
//! The other seven species use timed encounters even outside their preferred habitats.

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::World,
    entities::ENTITY_ALIVE,
    mobs::{Mobs, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};

use crate::{CONTENT, ENTITIES, MOBS, TAGS, taming};

const SPAWNS: &[Spawn<'static>] = &[
    // `Nulljaw.canSpawnHere`: monster darkness without the spider's additional floor rule.
    Spawn {
        kind: "saintsdragons:nulljaw",
        biomes: "#saintsdragons:has_nulljaw",
        category: SpawnCategory::Monster,
        weight: 4,
        min_count: 4,
        max_count: 4,
        location: SpawnLocation::Unrestricted,
        carrier_rules: false,
    },
    Spawn {
        kind: crate::barbed_pagif::KIND,
        biomes: "#saintsdragons:has_barbed_pagif",
        category: SpawnCategory::WaterAmbient,
        weight: 2,
        min_count: 1,
        max_count: 2,
        location: SpawnLocation::InWater,
        carrier_rules: true,
    },
    // Moop uses vanilla's surface water animal rule, shared with cod.
    Spawn {
        kind: "saintsdragons:moop",
        biomes: "#saintsdragons:has_moop",
        category: SpawnCategory::WaterAmbient,
        weight: 4,
        min_count: 1,
        max_count: 1,
        location: SpawnLocation::InWater,
        carrier_rules: true,
    },
    Spawn {
        kind: "saintsdragons:mossback",
        biomes: "#saintsdragons:has_mossback",
        category: SpawnCategory::Creature,
        weight: 10,
        min_count: 1,
        max_count: 2,
        location: SpawnLocation::OnGroundDefaultMob,
        carrier_rules: false,
    },
];

/// `DragonEntity` subclasses for population and proximity checks.
pub const DRAGONS: &[&str] = &[
    "saintsdragons:raevyx",
    "saintsdragons:stegonaut",
    "saintsdragons:cindervane",
    "saintsdragons:varasuchus",
    "saintsdragons:ignivorus",
    "saintsdragons:volitans",
    "saintsdragons:nulljaw",
    "saintsdragons:atroxiia",
    "saintsdragons:hakuguma",
    "saintsdragons:sylvestria",
];

const NATURAL_SPAWN_NULLJAW_RADIUS: f64 = 96.0;
const MAX_NEARBY_WILD_NULLJAWS: usize = 4;
const UP: u8 = 1;

pub fn register(registry: &mut Registry<'_>, mobs: Mobs) -> Result<(), RegistrationError> {
    for spawn in SPAWNS {
        if let Some((weight, min_count, max_count)) = crate::config::spawn_settings(
            spawn.kind,
            spawn.weight,
            spawn.min_count,
            spawn.max_count,
        ) {
            let configured = Spawn {
                weight,
                min_count,
                max_count,
                ..*spawn
            };
            mobs.add_spawn(registry, &configured, check)?;
        }
    }
    Ok(())
}

fn check(world: World<'_>, spawn: &SpawnCheck<'_>) -> bool {
    match spawn.kind {
        "saintsdragons:nulljaw" => {
            let above = up(spawn.position);
            spawn.biome == "minecraft:end_barrens"
                && world.monster_spawn_dark(spawn.position) == Some(true)
                && dry(world, spawn.position)
                && dry(world, above)
                && open(world, spawn.position)
                && open(world, above)
                && nulljaw_local_spawn_cap(&dragons_near(
                    world,
                    spawn.position,
                    NATURAL_SPAWN_NULLJAW_RADIUS,
                ))
        }
        "saintsdragons:mossback" => mossback_ground(world, spawn.position),
        // The cod carrier supplies WaterAnimal.checkSurfaceWaterAnimalSpawnRules.
        "saintsdragons:moop" => true,
        crate::barbed_pagif::KIND => {
            spawn.chunk_generation
                || crate::barbed_pagif::room_for_natural_spawn(world, spawn.position)
        }
        _ => false,
    }
}

/// Nulljaw's release allows a candidate when at most four wild Nulljaws are nearby.
fn nulljaw_local_spawn_cap(nearby: &[(&str, bool)]) -> bool {
    nearby
        .iter()
        .filter(|(kind, tamed)| *kind == "saintsdragons:nulljaw" && !tamed)
        .count()
        <= MAX_NEARBY_WILD_NULLJAWS
}

fn up(pos: Pos) -> Pos {
    Pos {
        y: pos.y + 1,
        ..pos
    }
}

fn down(pos: Pos) -> Pos {
    Pos {
        y: pos.y - 1,
        ..pos
    }
}

/// `Animal.checkAnimalSpawnRules`, rather than the wolf's species-specific substrate.
fn mossback_ground(world: World<'_>, pos: Pos) -> bool {
    let (Some(content), Some(tags)) = (CONTENT.get(), TAGS.get()) else {
        return false;
    };
    let mut state = [0];
    world.read(&[down(pos)], &mut state)
        && content.describe_state(state[0]).is_some_and(|state| {
            let id = state.split('[').next().unwrap_or(&state);
            tags.contains("block", "minecraft:animals_spawnable_on", id)
        })
        && world.raw_brightness(pos, 0).is_some_and(|light| light > 8)
}

fn dry(world: World<'_>, pos: Pos) -> bool {
    world.fluid_id(pos).as_deref() == Some("minecraft:empty")
}

fn open(world: World<'_>, pos: Pos) -> bool {
    world
        .collision_shape(pos)
        .is_some_and(|boxes| boxes.is_empty())
}

/// `DragonSpawnRules.hasDryGroundSpawnSpace`.
pub fn dry_ground(world: World<'_>, pos: Pos) -> bool {
    let below = down(pos);
    dry(world, pos)
        && dry(world, below)
        && world.face_sturdy(below, UP)
        && open(world, pos)
        && open(world, up(pos))
}

/// (kind, tamed) of every live dragon intersecting the cube around the block's center.
pub fn dragons_near(world: World<'_>, pos: Pos, radius: f64) -> Vec<(&'static str, bool)> {
    let (Some(entities), Some(mobs)) = (ENTITIES.get(), MOBS.get()) else {
        return Vec::new();
    };
    let center = [pos.x, pos.y, pos.z].map(|c| f64::from(c) + 0.5);
    entities
        .entities_matching(
            world,
            center.map(|c| c - radius),
            center.map(|c| c + radius),
            -1,
            moddedmc_api::entities::ENTITY_HANGING
                | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                | moddedmc_api::abi::ENTITY_NON_LIVING
                | moddedmc_api::abi::ENTITY_IS_PLAYER,
        )
        .into_iter()
        .filter_map(|id| {
            entities.with_entity(world, id, |e| {
                let kind = mobs.kind(e).filter(|k| DRAGONS.contains(k))?;
                if e.flags() & ENTITY_ALIVE == 0 {
                    return None;
                }
                Some((kind, taming::is_tamed(e)))
            })?
        })
        .collect()
}

#[test]
fn biome_pool_contains_only_non_timed_species() {
    assert_eq!(
        SPAWNS.iter().map(|spawn| spawn.kind).collect::<Vec<_>>(),
        [
            "saintsdragons:nulljaw",
            crate::barbed_pagif::KIND,
            "saintsdragons:moop",
            "saintsdragons:mossback",
        ]
    );
}
