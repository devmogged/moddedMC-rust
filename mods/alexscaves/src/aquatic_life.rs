//! Natural Lanternfish schools in the Abyssal Chasm.

use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    mobs::{self, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};

const LANTERNFISH: &str = "alexscaves:lanternfish";

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let mobs = mobs::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    mobs.add_spawn(
        registry,
        &Spawn {
            kind: LANTERNFISH,
            biomes: "alexscaves:abyssal_chasm",
            category: SpawnCategory::WaterAmbient,
            weight: 100,
            min_count: 15,
            max_count: 20,
            location: SpawnLocation::InWater,
            carrier_rules: false,
        },
        crate::mob_catalog::spawn_rule,
    )
}

pub(crate) fn spawn_rule(world: World<'_>, spawn: &SpawnCheck<'_>) -> bool {
    spawn.kind == LANTERNFISH
        && world
            .sea_level()
            .is_some_and(|level| spawn.position.y < level - 30)
        && world.fluid_id(spawn.position).is_some_and(|fluid| {
            tags::require().is_ok_and(|tags| tags.contains("fluid", "minecraft:water", &fluid))
        })
}
