//! The shipped 2.0.2 Candy Cavity introductions for the available native mobs.
//! Local density uses the biome's native named costs, not substitute weights.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{Content, World, WorldExtension},
    mobs::{self, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};

const BIOME: &str = "alexscaves:candy_cavity";
const CANIAC: &str = crate::caniac::ID;
const GUMBEEPER: &str = crate::gumbeeper::ID;
const CARAMEL_CUBE: &str = crate::caramel_cube::ID;
const GUM_WORM: &str = crate::gum_worm::ID;

const POOL: [Spawn<'static>; 4] = [
    hostile(CANIAC, 100, 1, 1),
    hostile(GUMBEEPER, 100, 1, 2),
    hostile(CARAMEL_CUBE, 40, 2, 3),
    hostile(GUM_WORM, 80, 1, 1),
];

const fn hostile(
    kind: &'static str,
    weight: i32,
    min_count: i32,
    max_count: i32,
) -> Spawn<'static> {
    Spawn {
        kind,
        biomes: BIOME,
        category: SpawnCategory::Monster,
        weight,
        min_count,
        max_count,
        location: SpawnLocation::OnGroundDefaultMob,
        carrier_rules: false,
    }
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::Random)?;
    content.require_extension(WorldExtension::MonsterSpawnDark)?;
    mobs::require()?.require_extension(MobsExtension::NaturalSpawns)
}

pub(crate) fn register(
    registry: &mut Registry<'_>,
    callback: mobs::SpawnRule,
) -> Result<(), RegistrationError> {
    let native = mobs::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for spawn in &POOL {
        native.add_spawn(registry, spawn, callback)?;
    }
    Ok(())
}

pub(crate) fn owns(kind: &str) -> bool {
    matches!(kind, CANIAC | GUMBEEPER | CARAMEL_CUBE | GUM_WORM)
}

pub(crate) fn allows(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    // The original additional draw is made only after vanilla's dark check,
    // never by reducing the biome table's declared weight.
    world.monster_spawn_dark(check.position) == Some(true)
        && match check.kind {
            CANIAC | GUMBEEPER => world.random_int(10) == Some(0),
            GUM_WORM => world.random_int(6) == Some(0),
            CARAMEL_CUBE => true,
            _ => false,
        }
}
