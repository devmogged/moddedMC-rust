//! Entity identities and default bounds from Legendary Monsters 2.2.4 ModEntities.

use crate::{MOB_AI, release_entities, wilds};
use moddedmc_api::{RegistrationError, Registry};

struct EntityType {
    id: &'static str,
    width: f32,
    height: f32,
}

impl EntityType {
    const fn catalogued(id: &'static str, width: f32, height: f32) -> Self {
        Self { id, width, height }
    }
}

const TYPES: &[EntityType] = &[
    EntityType::catalogued("legendary_monsters:annihilation_beam", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:annihilation_geyser", 2.5, 3.0),
    EntityType::catalogued(
        "legendary_monsters:annihilation_ground_nuke_strike",
        3.5,
        3.0,
    ),
    EntityType::catalogued("legendary_monsters:annihilation_portal", 2.0, 1.5),
    EntityType::catalogued("legendary_monsters:big_shulker_bullet", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:bomb", 0.5, 0.5),
    EntityType::catalogued("legendary_monsters:camera_shake", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:chorus_bomb", 0.5, 0.5),
    EntityType::catalogued("legendary_monsters:chorus_breath", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:chorus_energy_bullet", 1.5, 3.0),
    EntityType::catalogued("legendary_monsters:cloud", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:dimensional_bomb", 2.0, 2.0),
    EntityType::catalogued("legendary_monsters:dynamic_camera_zoom", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:electric_burst", 1.0, 4.0),
    EntityType::catalogued("legendary_monsters:energy_beam", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:energy_disc", 2.0, 2.0),
    EntityType::catalogued("legendary_monsters:energy_explosion", 2.25, 3.0),
    EntityType::catalogued("legendary_monsters:energy_laser", 0.5, 0.5),
    EntityType::catalogued("legendary_monsters:falling_cloud", 1.5, 1.5),
    EntityType::catalogued("legendary_monsters:falling_cloud_small", 1.5, 1.5),
    EntityType::catalogued("legendary_monsters:falling_soul_blade", 1.0, 3.0),
    EntityType::catalogued("legendary_monsters:fire_breath", 0.75, 0.5),
    EntityType::catalogued("legendary_monsters:fire_pillar", 0.75, 0.5),
    EntityType::catalogued("legendary_monsters:flame_rocket", 1.5, 1.5),
    EntityType::catalogued("legendary_monsters:flying_armor", 1.5, 1.5),
    EntityType::catalogued("legendary_monsters:golden_halbert", 0.5, 0.5),
    EntityType::catalogued("legendary_monsters:gravity_big_shulker_bullet", 1.5, 1.5),
    EntityType::catalogued("legendary_monsters:green_flame_strike", 1.0, 2.0),
    EntityType::catalogued("legendary_monsters:ice_spike", 0.6, 1.95),
    EntityType::catalogued("legendary_monsters:lightning_beam", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:lightning_strike", 1.0, 4.0),
    EntityType::catalogued("legendary_monsters:lm_falling_block", 0.98, 0.98),
    EntityType::catalogued("legendary_monsters:player_tornado", 1.5, 3.0),
    EntityType::catalogued("legendary_monsters:poison_shockwave", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:poison_shockwave_spawner", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:resurrected_javelin", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:shockwave", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:shockwave_spawner", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:small_cloud", 1.5, 3.0),
    EntityType::catalogued("legendary_monsters:small_dimensional_bomb", 0.5, 0.5),
    EntityType::catalogued("legendary_monsters:soul_arm", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:soul_javelin", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:soul_pillar", 1.0, 3.0),
    EntityType::catalogued("legendary_monsters:soul_pillar_explosion", 1.0, 3.0),
    EntityType::catalogued("legendary_monsters:soul_shield", 1.75, 2.75),
    EntityType::catalogued("legendary_monsters:soul_strike", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:soul_trident", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:spear", 0.5, 0.5),
    EntityType::catalogued("legendary_monsters:the_obliterator_clone", 2.0, 2.5),
    EntityType::catalogued("legendary_monsters:the_obliterator_clone_armed", 2.0, 2.5),
    EntityType::catalogued("legendary_monsters:thrown_annihilation_bottle", 0.25, 0.25),
    EntityType::catalogued("legendary_monsters:thrown_entity", 1.5, 1.5),
    EntityType::catalogued("legendary_monsters:thrown_phantom_dagger", 0.75, 0.75),
    EntityType::catalogued("legendary_monsters:thrown_resurrected_knight", 1.5, 1.5),
    EntityType::catalogued("legendary_monsters:thunder_cloud", 1.5, 3.0),
    EntityType::catalogued("legendary_monsters:tornado", 1.5, 3.0),
    EntityType::catalogued("legendary_monsters:tracking_bomb", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:underground_soul_blade", 1.0, 3.0),
];

pub fn dimensions(id: &str) -> Option<[f32; 2]> {
    if let Some(row) = release_entities::SPECIES
        .iter()
        .find(|row| row.mob.id == id)
    {
        let [width, height, _] = row.dimensions;
        return Some([width, height]);
    }
    let i = TYPES.binary_search_by_key(&id, |entry| entry.id).ok()?;
    let entry = &TYPES[i];
    Some([entry.width, entry.height])
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    release_entities::register(registry)?;
    let ai = MOB_AI.get().ok_or(RegistrationError::InvalidDefinition)?;
    for row in release_entities::SPECIES {
        // Only Bomber keeps the carrier's swelling, ignition and explosion goals.
        if row.mob.id != wilds::BOMBER {
            ai.replace_goals(registry, row.mob.id)?;
        }
    }
    Ok(())
}
