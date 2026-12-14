//! The living entity and spawn egg registry from the 2.0.2 release.

use std::collections::BTreeMap;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    entities::{self, EntitiesExtension, Entity},
    items::{self, Item},
    mobs::{self, Mob, SpawnCheck},
};
use serde::Deserialize;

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

#[derive(Deserialize)]
struct Species {
    id: String,
    carrier: String,
    dimensions: [f32; 3],
    attributes: BTreeMap<String, f64>,
    egg: Option<Egg>,
}

#[derive(Deserialize)]
struct Egg {
    id: String,
    name: String,
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    crate::release_goals::require()?;
    mobs::require()?;
    mobs::require_spawn_eggs()?;
    entities::require()?.require_extension(EntitiesExtension::MobGeometry)
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let mobs = mobs::require().map_err(missing)?;
    let eggs = mobs::require_spawn_eggs().map_err(missing)?;
    let items = items::require().map_err(missing)?;
    let entities = entities::require().map_err(missing)?;
    let species: Vec<Species> = serde_json::from_str(include_str!("mob_catalog_2_0_2.json"))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    for row in species {
        let attributes: Vec<_> = row
            .attributes
            .iter()
            .map(|(id, &value)| (id.as_str(), value))
            .collect();
        mobs.add_mob(
            registry,
            &Mob {
                id: &row.id,
                carrier: &row.carrier,
                attributes: &attributes,
            },
        )?;
        entities.mob_geometry(registry, &row.id, row.dimensions, false, "")?;
        if let Some(egg) = row.egg {
            if !egg.id.starts_with("alexscaves:") {
                return Err(RegistrationError::InvalidDefinition);
            }
            items.add_item(
                registry,
                &Item {
                    id: &egg.id,
                    display_name: &egg.name,
                    carrier: "minecraft:pig_spawn_egg",
                    // The local legacy asset pack supplies the original two-layer
                    // egg and source colors. A stock carrier is the fallback.
                    model: "minecraft:item/pig_spawn_egg",
                },
            )?;
            eggs.bind(registry, &egg.id, &row.id)?;
        }
    }
    // A logical dinosaur must not hunt players like its ravager carrier.
    crate::release_goals::register_replacements(registry)
}
