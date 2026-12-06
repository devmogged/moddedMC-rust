//! Released mob identities, baseline attributes, dimensions and spawn eggs.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, entities,
    items::{self, Item},
    mobs::{self, Mob},
    resources,
};

use crate::module_enabled;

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
        label: "Toretoise",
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
    mobs::require()?;
    mobs::require_spawn_eggs()?;
    entities::require()?.require_extension(entities::EntitiesExtension::MobGeometry)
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
    }
    Ok(())
}
