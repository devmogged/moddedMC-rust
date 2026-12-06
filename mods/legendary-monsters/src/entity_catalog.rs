//! Entity identities and default bounds from Legendary Monsters 2.2.4 ModEntities.

use moddedmc_api::{RegistrationError, Registry, mobs::Mob};

use crate::{ENTITIES, MOB_AI, MOBS};

struct Encounter {
    carrier: &'static str,
    attributes: &'static [(&'static str, f64)],
}

pub struct EntityType {
    pub id: &'static str,
    pub width: f32,
    pub height: f32,
    encounter: Option<Encounter>,
}

impl EntityType {
    const fn catalogued(id: &'static str, width: f32, height: f32) -> Self {
        Self {
            id,
            width,
            height,
            encounter: None,
        }
    }

    const fn encounter(
        id: &'static str,
        width: f32,
        height: f32,
        carrier: &'static str,
        attributes: &'static [(&'static str, f64)],
    ) -> Self {
        Self {
            id,
            width,
            height,
            encounter: Some(Encounter {
                carrier,
                attributes,
            }),
        }
    }
}

const TYPES: &[EntityType] = &[
    EntityType::catalogued("legendary_monsters:ambusher", 1.5, 1.5),
    EntityType::encounter(
        "legendary_monsters:ancient_guardian",
        1.5,
        2.25,
        "minecraft:iron_golem",
        &[
            ("minecraft:max_health", 170.0),
            ("minecraft:knockback_resistance", 1.0),
            ("minecraft:follow_range", 30.0),
            ("minecraft:armor", 13.0),
            ("minecraft:movement_speed", 0.0),
            ("minecraft:attack_knockback", 1.0),
            ("minecraft:attack_damage", 20.0),
        ],
    ),
    EntityType::catalogued("legendary_monsters:annihilation_beam", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:annihilation_geyser", 2.5, 3.0),
    EntityType::catalogued(
        "legendary_monsters:annihilation_ground_nuke_strike",
        3.5,
        3.0,
    ),
    EntityType::catalogued("legendary_monsters:annihilation_portal", 2.0, 1.5),
    EntityType::encounter(
        "legendary_monsters:annihilation_pursuer",
        1.5,
        5.0,
        "minecraft:wither_skeleton",
        &[
            ("minecraft:max_health", 210.0),
            ("minecraft:knockback_resistance", 1.0),
            ("minecraft:follow_range", 30.0),
            ("minecraft:armor", 13.0),
            ("minecraft:armor_toughness", 4.0),
            ("minecraft:movement_speed", 0.1_f32 as f64),
            ("minecraft:attack_knockback", 0.5),
            ("minecraft:attack_damage", 10.0),
            ("minecraft:step_height", 1.5),
        ],
    ),
    EntityType::encounter(
        "legendary_monsters:beheaded_knight",
        1.5,
        4.0,
        "minecraft:wither_skeleton",
        &[
            ("minecraft:max_health", 195.0),
            ("minecraft:knockback_resistance", 1.0),
            ("minecraft:follow_range", 30.0),
            ("minecraft:armor", 14.0),
            ("minecraft:armor_toughness", 4.0),
            ("minecraft:movement_speed", 0.1_f32 as f64),
            ("minecraft:attack_knockback", 0.5),
            ("minecraft:attack_damage", 10.0),
        ],
    ),
    EntityType::catalogued("legendary_monsters:big_shulker_bullet", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:bomb", 0.5, 0.5),
    EntityType::catalogued("legendary_monsters:bomber", 0.5, 1.0),
    EntityType::catalogued("legendary_monsters:camera_shake", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:chorus_bomb", 0.5, 0.5),
    EntityType::catalogued("legendary_monsters:chorus_breath", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:chorus_energy_bullet", 1.5, 3.0),
    EntityType::catalogued("legendary_monsters:chorusling", 1.0, 2.5),
    EntityType::catalogued("legendary_monsters:cloud", 1.0, 1.0),
    EntityType::encounter(
        "legendary_monsters:cloud_golem",
        1.5,
        2.5,
        "minecraft:iron_golem",
        &[
            ("minecraft:max_health", 350.0),
            ("minecraft:knockback_resistance", 1.0),
            ("minecraft:follow_range", 90.0),
            ("minecraft:armor", 10.0),
            ("minecraft:movement_speed", 0.1_f32 as f64),
            ("minecraft:attack_knockback", 1.0),
            ("minecraft:attack_damage", 0.0),
            ("minecraft:step_height", 2.0),
        ],
    ),
    EntityType::catalogued("legendary_monsters:dimensional_bomb", 2.0, 2.0),
    EntityType::catalogued("legendary_monsters:dune_sentinel", 1.25, 4.0),
    EntityType::catalogued("legendary_monsters:dynamic_camera_zoom", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:electric_burst", 1.0, 4.0),
    EntityType::encounter(
        "legendary_monsters:endersent",
        1.0,
        6.0,
        "minecraft:enderman",
        &[
            ("minecraft:max_health", 200.0),
            ("minecraft:knockback_resistance", 1.0),
            ("minecraft:follow_range", 30.0),
            ("minecraft:armor", 10.0),
            ("minecraft:movement_speed", 0.1_f32 as f64),
            ("minecraft:attack_knockback", 0.5),
            ("minecraft:attack_damage", 16.0),
        ],
    ),
    EntityType::catalogued("legendary_monsters:energy_beam", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:energy_disc", 2.0, 2.0),
    EntityType::catalogued("legendary_monsters:energy_explosion", 2.25, 3.0),
    EntityType::catalogued("legendary_monsters:energy_laser", 0.5, 0.5),
    EntityType::catalogued("legendary_monsters:falling_cloud", 1.5, 1.5),
    EntityType::catalogued("legendary_monsters:falling_cloud_small", 1.5, 1.5),
    EntityType::catalogued("legendary_monsters:falling_soul_blade", 1.0, 3.0),
    EntityType::catalogued("legendary_monsters:fire_breath", 0.75, 0.5),
    EntityType::catalogued("legendary_monsters:fire_pillar", 0.75, 0.5),
    EntityType::encounter(
        "legendary_monsters:flame_drifter",
        1.5,
        1.5,
        "minecraft:blaze",
        &[
            ("minecraft:max_health", 60.0),
            ("minecraft:knockback_resistance", 1.0),
            ("minecraft:follow_range", 20.0),
            ("minecraft:armor", 8.0),
            ("minecraft:movement_speed", 0.1_f32 as f64),
            ("minecraft:attack_knockback", 0.5),
            ("minecraft:attack_damage", 10.0),
            ("minecraft:step_height", 1.5),
        ],
    ),
    EntityType::catalogued("legendary_monsters:flame_rocket", 1.5, 1.5),
    EntityType::catalogued("legendary_monsters:flameborn_guard", 1.0, 3.0),
    EntityType::catalogued("legendary_monsters:flameborn_warrior", 1.0, 3.0),
    EntityType::catalogued("legendary_monsters:flying_armor", 1.5, 1.5),
    EntityType::catalogued("legendary_monsters:fractured", 1.0, 2.0),
    EntityType::catalogued("legendary_monsters:fractured_apostle", 1.25, 2.0),
    EntityType::encounter(
        "legendary_monsters:frostbitten_golem",
        1.5,
        2.5,
        "minecraft:iron_golem",
        &[
            ("minecraft:max_health", 220.0),
            ("minecraft:knockback_resistance", 1.0),
            ("minecraft:follow_range", 30.0),
            ("minecraft:armor", 10.0),
            ("minecraft:movement_speed", 0.1_f32 as f64),
            ("minecraft:attack_knockback", 1.0),
            ("minecraft:attack_damage", 16.0),
        ],
    ),
    EntityType::catalogued("legendary_monsters:golden_halbert", 0.5, 0.5),
    EntityType::catalogued("legendary_monsters:gravity_big_shulker_bullet", 1.5, 1.5),
    EntityType::catalogued("legendary_monsters:green_flame_strike", 1.0, 2.0),
    EntityType::catalogued("legendary_monsters:guard", 1.0, 2.5),
    EntityType::catalogued("legendary_monsters:haunted_guard", 1.0, 2.5),
    EntityType::catalogued("legendary_monsters:haunted_knight", 1.0, 2.5),
    EntityType::encounter(
        "legendary_monsters:hovering_hurricane",
        1.0,
        2.0,
        "minecraft:breeze",
        &[
            ("minecraft:max_health", 30.0),
            ("minecraft:knockback_resistance", 1.0),
            ("minecraft:follow_range", 20.0),
            ("minecraft:armor", 5.0),
            ("minecraft:movement_speed", 0.1_f32 as f64),
            ("minecraft:attack_knockback", 0.5),
            ("minecraft:attack_damage", 6.0),
        ],
    ),
    EntityType::catalogued("legendary_monsters:ice_spike", 0.6, 1.95),
    EntityType::catalogued("legendary_monsters:knights_armor", 1.0, 2.5),
    EntityType::encounter(
        "legendary_monsters:lava_eater",
        2.0,
        1.75,
        "minecraft:iron_golem",
        &[
            ("minecraft:max_health", 170.0),
            ("minecraft:knockback_resistance", 1.0),
            ("minecraft:follow_range", 30.0),
            ("minecraft:armor", 15.0),
            ("minecraft:movement_speed", 0.1_f32 as f64),
            ("minecraft:attack_knockback", 0.5),
            ("minecraft:attack_damage", 11.0),
        ],
    ),
    EntityType::catalogued("legendary_monsters:lightning_beam", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:lightning_strike", 1.0, 4.0),
    EntityType::catalogued("legendary_monsters:lm_falling_block", 0.98, 0.98),
    EntityType::catalogued("legendary_monsters:mossy_golem", 1.0, 1.2),
    EntityType::encounter(
        "legendary_monsters:overgrown_colossus",
        2.0,
        2.6,
        "minecraft:iron_golem",
        &[
            ("minecraft:max_health", 170.0),
            ("minecraft:knockback_resistance", 1.0),
            ("minecraft:follow_range", 30.0),
            ("minecraft:armor", 10.0),
            ("minecraft:movement_speed", 0.1_f32 as f64),
            ("minecraft:attack_knockback", 1.5),
            ("minecraft:attack_damage", 14.0),
        ],
    ),
    EntityType::catalogued("legendary_monsters:player_tornado", 1.5, 3.0),
    EntityType::catalogued("legendary_monsters:poison_shockwave", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:poison_shockwave_spawner", 1.0, 1.0),
    EntityType::encounter(
        "legendary_monsters:posessed_paladin",
        1.0,
        3.0,
        "minecraft:wither_skeleton",
        &[
            ("minecraft:max_health", 400.0),
            ("minecraft:knockback_resistance", 1.0),
            ("minecraft:follow_range", 80.0),
            ("minecraft:armor", 12.0),
            ("minecraft:armor_toughness", 3.0),
            ("minecraft:movement_speed", 0.1_f32 as f64),
            ("minecraft:attack_knockback", 1.0),
            ("minecraft:attack_damage", 15.0),
            ("minecraft:step_height", 2.0),
        ],
    ),
    EntityType::catalogued("legendary_monsters:resurrected_javelin", 1.0, 1.0),
    EntityType::encounter(
        "legendary_monsters:resurrected_knight",
        1.25,
        3.0,
        "minecraft:wither_skeleton",
        &[
            ("minecraft:max_health", 190.0),
            ("minecraft:knockback_resistance", 1.0),
            ("minecraft:follow_range", 30.0),
            ("minecraft:armor", 12.0),
            ("minecraft:armor_toughness", 2.0),
            ("minecraft:movement_speed", 0.1_f32 as f64),
            ("minecraft:attack_knockback", 0.5),
            ("minecraft:attack_damage", 10.0),
        ],
    ),
    EntityType::catalogued("legendary_monsters:shockwave", 1.0, 1.0),
    EntityType::catalogued("legendary_monsters:shockwave_spawner", 1.0, 1.0),
    EntityType::encounter(
        "legendary_monsters:shulker_mimic",
        1.5,
        2.5,
        "minecraft:iron_golem",
        &[
            ("minecraft:max_health", 200.0),
            ("minecraft:knockback_resistance", 1.0),
            ("minecraft:follow_range", 30.0),
            ("minecraft:armor", 15.0),
            ("minecraft:movement_speed", 0.1_f32 as f64),
            ("minecraft:attack_knockback", 0.5),
            ("minecraft:attack_damage", 12.0),
            ("minecraft:step_height", 2.0),
        ],
    ),
    EntityType::encounter(
        "legendary_monsters:skeletosaurus",
        3.0,
        3.5,
        "minecraft:ravager",
        &[
            ("minecraft:max_health", 200.0),
            ("minecraft:knockback_resistance", 1.0),
            ("minecraft:follow_range", 30.0),
            ("minecraft:armor", 15.0),
            ("minecraft:movement_speed", 0.1_f32 as f64),
            ("minecraft:attack_knockback", 0.5),
            ("minecraft:attack_damage", 13.0),
        ],
    ),
    EntityType::catalogued("legendary_monsters:skeloraptor", 1.25, 2.6),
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
    EntityType::catalogued("legendary_monsters:spiky_bug", 0.7, 0.5),
    EntityType::encounter(
        "legendary_monsters:stratling",
        1.0,
        2.0,
        "minecraft:breeze",
        &[
            ("minecraft:max_health", 30.0),
            ("minecraft:knockback_resistance", 0.0),
            ("minecraft:follow_range", 20.0),
            ("minecraft:armor", 5.0),
            ("minecraft:movement_speed", 0.1_f32 as f64),
            ("minecraft:attack_knockback", 0.5),
            ("minecraft:attack_damage", 6.0),
        ],
    ),
    EntityType::encounter(
        "legendary_monsters:the_obliterator",
        3.0,
        5.0,
        "minecraft:iron_golem",
        &[
            ("minecraft:max_health", 550.0),
            ("minecraft:knockback_resistance", 1.0),
            ("minecraft:follow_range", 60.0),
            ("minecraft:armor", 14.0),
            ("minecraft:armor_toughness", 4.0),
            ("minecraft:movement_speed", 0.12_f32 as f64),
            ("minecraft:attack_knockback", 0.5),
            ("minecraft:attack_damage", 6.0),
            ("minecraft:step_height", 2.0),
        ],
    ),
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
    EntityType::catalogued("legendary_monsters:wandering_eye", 1.0, 1.75),
    EntityType::catalogued("legendary_monsters:warped_fungussus", 1.0, 2.5),
    EntityType::encounter(
        "legendary_monsters:withered_abomination",
        3.0,
        2.5,
        "minecraft:iron_golem",
        &[
            ("minecraft:max_health", 190.0),
            ("minecraft:knockback_resistance", 1.0),
            ("minecraft:follow_range", 30.0),
            ("minecraft:armor", 12.0),
            ("minecraft:movement_speed", 0.1_f32 as f64),
            ("minecraft:attack_knockback", 1.0),
            ("minecraft:attack_damage", 15.0),
        ],
    ),
];

pub fn dimensions(id: &str) -> Option<[f32; 2]> {
    let i = TYPES.binary_search_by_key(&id, |entry| entry.id).ok()?;
    let entry = &TYPES[i];
    Some([entry.width, entry.height])
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let mobs = MOBS.get().ok_or(missing)?;
    let entities = ENTITIES.get().ok_or(missing)?;
    let ai = MOB_AI.get().ok_or(missing)?;
    for entry in TYPES {
        let Some(encounter) = &entry.encounter else {
            continue;
        };
        mobs.add_mob(
            registry,
            &Mob {
                id: entry.id,
                carrier: encounter.carrier,
                attributes: encounter.attributes,
            },
        )?;
        entities.mob_geometry(
            registry,
            entry.id,
            [entry.width, entry.height, entry.height * 0.85],
            false,
            "",
        )?;
        // Release-specific actions are installed by each encounter's own port.
        ai.replace_goals(registry, entry.id)?;
    }
    Ok(())
}
