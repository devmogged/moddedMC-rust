//! Natural spawns from 0.9.88: the `DragonSpawnRegistry` entries the biome spawner uses with
//! their config defaults, Moop and Mossback, and each species' `canSpawnHere`. Raevyx, Stegonaut
//! and Volitans use the release's custom spawners instead (`spawners`).

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::World,
    entities::ENTITY_ALIVE,
    mobs::{Mobs, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};

use crate::{CONTENT, ENTITIES, MOBS, TAGS, taming};

const SPAWNS: &[Spawn<'static>] = &[
    Spawn {
        kind: "saintsdragons:raevyx",
        biomes: "#saintsdragons:has_raevyx",
        category: SpawnCategory::Creature,
        weight: 6,
        min_count: 1,
        max_count: 2,
        location: SpawnLocation::OnGroundDefaultMob,
        carrier_rules: false,
    },
    Spawn {
        kind: "saintsdragons:stegonaut",
        biomes: "#saintsdragons:has_stegonaut",
        category: SpawnCategory::Creature,
        weight: 7,
        min_count: 1,
        max_count: 4,
        location: SpawnLocation::Unrestricted,
        carrier_rules: false,
    },
    Spawn {
        kind: "saintsdragons:volitans",
        biomes: "#saintsdragons:has_volitans_fallback",
        category: SpawnCategory::Creature,
        weight: 6,
        min_count: 1,
        max_count: 1,
        location: SpawnLocation::OnGroundDefaultMob,
        carrier_rules: false,
    },
    Spawn {
        kind: "saintsdragons:cindervane",
        biomes: "#saintsdragons:has_cindervane",
        category: SpawnCategory::Creature,
        weight: 8,
        min_count: 1,
        max_count: 2,
        location: SpawnLocation::OnGroundDefaultMob,
        carrier_rules: false,
    },
    Spawn {
        kind: "saintsdragons:atroxiia",
        biomes: "#saintsdragons:has_atroxiia",
        category: SpawnCategory::Creature,
        weight: 6,
        min_count: 1,
        max_count: 1,
        location: SpawnLocation::OnGroundDefaultMob,
        carrier_rules: false,
    },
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

/// `DragonEntity` subclasses, for the density limit.
pub const DRAGONS: &[&str] = &[
    "saintsdragons:raevyx",
    "saintsdragons:stegonaut",
    "saintsdragons:cindervane",
    "saintsdragons:varasuchus",
    "saintsdragons:ignivorus",
    "saintsdragons:volitans",
    "saintsdragons:nulljaw",
    "saintsdragons:atroxiia",
];

/// `DragonSpawnRules`.
const MIN_COMPETING_CREATURE_WEIGHT: i64 = 5;
const SAME_SPECIES_RADIUS: f64 = 96.0;
const ANY_DRAGON_RADIUS: f64 = 160.0;
const SAME_SPECIES_LIMIT: usize = 1;
const TOTAL_DRAGON_LIMIT: usize = 3;
const CINDERVANE_SAME_SPECIES_RADIUS: f64 = 64.0;
const CINDERVANE_ANY_DRAGON_RADIUS: f64 = 128.0;
const CINDERVANE_SAME_SPECIES_LIMIT: usize = 2;
const CINDERVANE_TOTAL_DRAGON_LIMIT: usize = 4;
const NATURAL_SPAWN_NULLJAW_RADIUS: f64 = 96.0;
const MAX_NEARBY_WILD_NULLJAWS: usize = 4;
const UP: u8 = 1;

pub fn register(registry: &mut Registry<'_>, mobs: Mobs) -> Result<(), RegistrationError> {
    for spawn in SPAWNS {
        if matches!(
            spawn.kind,
            "saintsdragons:raevyx" | "saintsdragons:stegonaut" | "saintsdragons:volitans"
        ) && crate::config::custom_spawning(spawn.kind)
        {
            continue;
        }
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
        "saintsdragons:cindervane" => {
            spawn.biome != "minecraft:snowy_slopes"
                && (i64::from(spawn.vanilla_weight) >= MIN_COMPETING_CREATURE_WEIGHT
                    || MOBS.get().is_some_and(|mobs| {
                        mobs.spawn_pool_weight(
                            world,
                            spawn.position,
                            SpawnCategory::Creature,
                            "saintsdragons",
                        )
                        .is_some_and(|weight| weight >= MIN_COMPETING_CREATURE_WEIGHT)
                    }))
                && dry_ground(world, spawn.position)
                && natural_density(world, spawn)
        }
        "saintsdragons:atroxiia" => {
            dry_ground(world, spawn.position) && natural_density(world, spawn)
        }
        "saintsdragons:raevyx" => {
            raevyx_spawn_space(world, spawn.position, true) && natural_density(world, spawn)
        }
        "saintsdragons:stegonaut" => {
            stegonaut_spawn_space(world, spawn.position) && natural_density(world, spawn)
        }
        "saintsdragons:volitans" => {
            // The ON_GROUND placement already checks the same vanilla spawn floor
            // as TamableAnimal.checkMobSpawnRules for this non-fire-immune type.
            let below = down(spawn.position);
            dry(world, spawn.position) && dry(world, below) && world.face_sturdy(below, UP)
        }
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
        _ => false,
    }
}

/// Raevyx.canSpawnHere: the storm gate applies only to natural wild spawns with
/// the custom spawner enabled, never to EVENT pack members or the fallback pool.
pub fn raevyx_spawn_space(world: World<'_>, pos: Pos, natural: bool) -> bool {
    storm_gate(
        crate::config::custom_spawning("saintsdragons:raevyx"),
        natural,
        || crate::raevyx_weather::allows_wild_spawns(world),
    ) && dry_ground(world, pos)
}

fn storm_gate(custom: bool, natural: bool, storm: impl FnOnce() -> bool) -> bool {
    !custom || !natural || storm()
}

/// Stegonaut.canSpawnHere: the custom spawner additionally requires cave cover.
pub fn stegonaut_spawn_space(world: World<'_>, pos: Pos) -> bool {
    dry_ground(world, pos)
        && (!crate::config::custom_spawning("saintsdragons:stegonaut") || !world.can_see_sky(pos))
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

/// Java skips the density limit off the server thread, which is where chunk generation spawns
/// run.
fn natural_density(world: World<'_>, spawn: &SpawnCheck<'_>) -> bool {
    spawn.chunk_generation || density(world, spawn.kind, spawn.position)
}

/// `DragonSpawnRules.passesNearbyDragonDensityCheck` for a natural spawn: same-species
/// dragons and wild dragons of any species in cubes around it.
pub fn density(world: World<'_>, kind: &str, pos: Pos) -> bool {
    let cindervane = kind == "saintsdragons:cindervane";
    let (same_radius, any_radius, same_limit, total_limit) = if cindervane {
        (
            CINDERVANE_SAME_SPECIES_RADIUS,
            CINDERVANE_ANY_DRAGON_RADIUS,
            CINDERVANE_SAME_SPECIES_LIMIT,
            CINDERVANE_TOTAL_DRAGON_LIMIT,
        )
    } else {
        (
            SAME_SPECIES_RADIUS,
            ANY_DRAGON_RADIUS,
            SAME_SPECIES_LIMIT,
            TOTAL_DRAGON_LIMIT,
        )
    };
    // Java counts tamed ones of the same species too, except for Cindervane.
    let same = dragons_near(world, pos, same_radius)
        .iter()
        .filter(|(k, tamed)| *k == kind && !(cindervane && *tamed))
        .count();
    if same >= same_limit {
        return false;
    }
    let wild = dragons_near(world, pos, any_radius)
        .iter()
        .filter(|(_, tamed)| !tamed)
        .count();
    wild < total_limit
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
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raevyx_storm_is_required_only_for_custom_natural_spawns() {
        assert!(!storm_gate(true, true, || false));
        assert!(storm_gate(true, true, || true));
        assert!(storm_gate(true, false, || panic!("event ignores storm")));
        assert!(storm_gate(false, true, || panic!("fallback ignores storm")));
    }

    #[test]
    fn biome_pool_uses_java_placements_and_only_moop_uses_carrier_rules() {
        for spawn in SPAWNS {
            let expected = match spawn.kind {
                "saintsdragons:stegonaut" | "saintsdragons:nulljaw" => SpawnLocation::Unrestricted,
                "saintsdragons:moop" => SpawnLocation::InWater,
                _ => SpawnLocation::OnGroundDefaultMob,
            };
            assert_eq!(
                std::mem::discriminant(&spawn.location),
                std::mem::discriminant(&expected)
            );
            assert_eq!(spawn.carrier_rules, spawn.kind == "saintsdragons:moop");
        }
        // Varasuchus and Ignivorus have Java placement registrations but no
        // natural biome pool entries; do not invent natural spawns for them.
        assert!(!SPAWNS.iter().any(|s| matches!(
            s.kind,
            "saintsdragons:varasuchus" | "saintsdragons:ignivorus"
        )));
    }

    #[test]
    fn nulljaw_cap_counts_only_wild_nulljaws_and_is_inclusive() {
        let wild = ("saintsdragons:nulljaw", false);
        let mut nearby = vec![wild; 4];
        nearby.push(("saintsdragons:nulljaw", true));
        nearby.push(("saintsdragons:atroxiia", false));
        assert!(nulljaw_local_spawn_cap(&nearby));
        nearby.push(wild);
        assert!(!nulljaw_local_spawn_cap(&nearby));
    }
}
