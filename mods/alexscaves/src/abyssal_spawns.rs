//! The three Abyssal Chasm Deep One spawns share the released inherited rule.
//! Hullbreaker uses the generated biome pool and water/sea-level predicate.

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{Content, Difficulty, World, WorldExtension},
    mobs::{self, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};

const BIOME: &str = "alexscaves:abyssal_chasm";
const DEEP_ONE: &str = "alexscaves:deep_one";
const KNIGHT: &str = "alexscaves:deep_one_knight";
const MAGE: &str = "alexscaves:deep_one_mage";
const DEPTH: i32 = 80;
const CHANCE: i32 = 110;
const POOL: [Spawn<'static>; 3] = [entry(DEEP_ONE, 8), entry(KNIGHT, 4), entry(MAGE, 2)];

const fn entry(kind: &'static str, weight: i32) -> Spawn<'static> {
    Spawn {
        kind,
        biomes: BIOME,
        category: SpawnCategory::Monster,
        weight,
        min_count: 1,
        max_count: 1,
        location: SpawnLocation::InWater,
        carrier_rules: false,
    }
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::NaturalSpawns)?;
    tags::require()?;
    for capability in [
        WorldExtension::FluidId,
        WorldExtension::MonsterSpawnDark,
        WorldExtension::MobWorldQueries,
        WorldExtension::Random,
    ] {
        content.require_extension(capability)?;
    }
    Ok(())
}

pub(crate) fn register(
    reg: &mut Registry<'_>,
    rule: mobs::SpawnRule,
) -> Result<(), RegistrationError> {
    let mobs = mobs::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for entry in &POOL {
        mobs.add_spawn(reg, entry, rule)?;
    }
    Ok(())
}

pub(crate) fn owns(kind: &str) -> bool {
    matches!(kind, DEEP_ONE | KNIGHT | MAGE)
}

pub(crate) fn allows(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let Ok(tags) = tags::require() else {
        return false;
    };
    let pos = check.position;
    let water = |pos| {
        world
            .fluid_id(pos)
            .is_some_and(|id| tags.contains("fluid", "minecraft:water", &id))
    };

    // The released inherited natural rule exits before drawing if the block
    // below lacks tagged water. Its spawner-only exemption is not a natural spawn.
    if !water(Pos {
        y: pos.y.saturating_sub(1),
        ..pos
    }) {
        return false;
    }
    let habitat = world
        .difficulty()
        .is_some_and(|d| d != Difficulty::Peaceful)
        && world.monster_spawn_dark(pos) == Some(true)
        && water(pos);
    // Keep the random roll after the light check, even on a rejected habitat,
    // in the same order as the shared released DeepOneBaseEntity predicate.
    world.random_int(CHANCE) == Some(0)
        && world
            .sea_level()
            .is_some_and(|sea| pos.y < sea.saturating_sub(DEPTH))
        && habitat
}
