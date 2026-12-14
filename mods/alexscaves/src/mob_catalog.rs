//! The living entity and spawn egg registry from the 2.0.2 release.

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    entities::Entity,
    mobs::{self, SpawnCheck},
};

pub(crate) fn logical_entity_id(entity: Entity<'_>) -> &'static str {
    mobs::require()
        .ok()
        .and_then(|mobs| mobs.kind(entity))
        .unwrap_or_else(|| entity.registry_id())
}

pub(crate) fn tick(world: World<'_>, mob: Entity<'_>) {
    match mobs::require().ok().and_then(|mobs| mobs.kind(mob)) {
        Some(crate::ferrouslime::ID) => crate::ferrouslime::tick(world, mob),
        Some(crate::sea_pig::ID) => crate::sea_pig::tick(world, mob),
        Some(crate::aquatic_goals::TRILOCARIS) => crate::aquatic_goals::trilocaris_tick(world, mob),
        _ => {}
    }
}

pub(crate) fn move_control(
    world: World<'_>,
    mob: Entity<'_>,
    wanted: Option<mobs::MobMoveTarget>,
) -> bool {
    match logical_entity_id(mob) {
        crate::ferrouslime::ID => crate::ferrouslime::move_control(world, mob, wanted),
        crate::aquatic_life::RADGILL => crate::aquatic_goals::acid_move(world, mob, wanted),
        crate::aquatic_life::SWEETISH => crate::aquatic_goals::vertical_move(mob, wanted, 0.7, 10.),
        _ => false,
    }
}

pub(crate) fn spawn_rule(world: World<'_>, spawn: &SpawnCheck<'_>) -> bool {
    if spawn.kind == crate::ferrouslime::ID {
        world.monster_spawn_dark(spawn.position) == Some(true)
    } else {
        crate::release_spawns::allows(world, spawn)
    }
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    crate::release_goals::require()?;
    crate::release_entities::require()
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    crate::release_entities::register(registry)?;
    // A logical dinosaur must not hunt players like its ravager carrier.
    crate::release_goals::register_replacements(registry)
}
