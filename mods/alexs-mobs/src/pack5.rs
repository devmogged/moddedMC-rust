//! Anaconda, Komodo dragon, warped toad, tarantula hawk and bone serpent
//! from the official 1.22.9 release.
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, World},
    effects,
    items::{self, Item},
    mob_ai,
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};

pub const ANACONDA: &str = "alexsmobs:anaconda";
pub const KOMODO: &str = "alexsmobs:komodo_dragon";
pub const TOAD: &str = "alexsmobs:warped_toad";
pub const HAWK: &str = "alexsmobs:tarantula_hawk";
pub const SERPENT: &str = "alexsmobs:bone_serpent";

const SWAMPS: &[&str] = &[
    "minecraft:swamp",
    "minecraft:mangrove_swamp",
    "terralith:ice_marsh",
    "terralith:orchid_swamp",
    "terralith:amethyst_rainforest",
    "terralith:tropical_jungle",
    "terralith:skylands_summer",
];
const KOMODO_BIOMES: &[&str] = &[
    "minecraft:sparse_jungle",
    "terralith:sandstone_valley",
    "terralith:red_oasis",
    "terralith:skylands_summer",
    "biomesoplenty:tropics",
];
const TOAD_BIOMES: &[&str] = &[
    "minecraft:warped_forest",
    "byg:crimson_gardens",
    "byg:warped_desert",
    "incendium:inverted_forest",
    "incendium:quartz_flats",
];
const HAWK_BIOMES: &[&str] = &[
    "minecraft:desert",
    "terralith:ancient_sands",
    "terralith:desert_canyon",
    "terralith:desert_oasis",
    "terralith:desert_spires",
    "terralith:sandstone_valley",
    "terralith:red_oasis",
];

struct Species {
    kind: &'static str,
    carrier: &'static str,
    attributes: &'static [(&'static str, f64)],
    biomes: &'static [&'static str],
    weight: i32,
    group: (i32, i32),
}

// shortcut: native carriers are provisional until species-sized movement,
// swimming, flying and client rendering are available. The Java attributes
// and spawn pool entries are independent of those carrier visuals.
const SPECIES: &[Species] = &[
    Species {
        kind: ANACONDA,
        carrier: "minecraft:ocelot",
        attributes: &[
            ("minecraft:max_health", 40.),
            ("minecraft:movement_speed", 0.15_f32 as f64),
        ],
        biomes: SWAMPS,
        weight: 12,
        group: (1, 1),
    },
    Species {
        kind: KOMODO,
        carrier: "minecraft:wolf",
        attributes: &[
            ("minecraft:max_health", 30.),
            ("minecraft:armor", 0.),
            ("minecraft:attack_damage", 4.),
            ("minecraft:movement_speed", 0.23_f32 as f64),
        ],
        biomes: KOMODO_BIOMES,
        weight: 16,
        group: (1, 2),
    },
    Species {
        kind: TOAD,
        carrier: "minecraft:frog",
        attributes: &[
            ("minecraft:max_health", 30.),
            ("minecraft:follow_range", 32.),
            ("minecraft:attack_damage", 2.),
            ("minecraft:knockback_resistance", 0.25),
            ("minecraft:movement_speed", 0.2_f32 as f64),
        ],
        biomes: TOAD_BIOMES,
        weight: 30,
        group: (5, 5),
    },
    Species {
        kind: HAWK,
        carrier: "minecraft:bee",
        attributes: &[
            ("minecraft:max_health", 18.),
            ("minecraft:armor", 4.),
            ("minecraft:follow_range", 32.),
            ("minecraft:movement_speed", 0.3_f32 as f64),
            ("minecraft:attack_damage", 5.),
        ],
        biomes: HAWK_BIOMES,
        weight: 6,
        group: (1, 1),
    },
    Species {
        kind: SERPENT,
        carrier: "minecraft:strider",
        attributes: &[
            ("minecraft:max_health", 25.),
            ("minecraft:follow_range", 32.),
            ("minecraft:attack_damage", 5.),
            ("minecraft:movement_speed", 1.45_f32 as f64),
        ],
        biomes: &["#minecraft:is_nether"],
        weight: 8,
        group: (1, 1),
    },
];

pub fn owns(kind: &str) -> bool {
    SPECIES.iter().any(|s| s.kind == kind)
}

fn block_at(world: World<'_>, pos: Pos) -> Option<String> {
    let mut state = [0];
    if !world.read(&[pos], &mut state) {
        return None;
    }
    content::require()
        .ok()?
        .describe_state(state[0])
        .map(|state| state.split('[').next().unwrap_or(&state).to_owned())
}

fn lava(world: World<'_>, pos: Pos) -> bool {
    world
        .fluid_id(pos)
        .is_some_and(|id| matches!(id.as_str(), "minecraft:lava" | "minecraft:flowing_lava"))
}

fn floor_tag(world: World<'_>, pos: Pos, tag: &str) -> bool {
    block_at(world, pos)
        .is_some_and(|block| tags::require().is_ok_and(|tags| tags.contains("block", tag, &block)))
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let pos = check.position;
    let floor = Pos {
        y: pos.y - 1,
        ..pos
    };
    let bright = || world.raw_brightness(pos, 0).is_some_and(|light| light > 8);
    match check.kind {
        // shortcut: vanilla overworld sea level is 63; a dimension-specific
        // sea-level query is needed for modded dimension generators.
        ANACONDA => pos.y < 67 && floor_tag(world, floor, "alexsmobs:anaconda_spawns"),
        KOMODO => floor_tag(world, floor, "alexsmobs:komodo_dragon_spawns") && bright(),
        TOAD => lava(world, floor) || world.face_sturdy(floor, 1),
        HAWK => {
            floor_tag(world, floor, "alexsmobs:tarantula_hawk_spawns") && bright()
                || tags::require().is_ok_and(|tags| {
                    tags.contains(
                        "worldgen/biome",
                        "alexsmobs:spawns_nether_tarantula_hawks",
                        check.biome,
                    )
                })
        }
        SERPENT => {
            if super::random(40) != 0
                || tags::require().is_ok_and(|tags| {
                    tags.contains("worldgen/biome", "forge:no_default_monsters", check.biome)
                })
            {
                return false;
            }
            // The release checks for air above the lava column. Limit the
            // search to the loaded world and fail closed on unavailable data.
            for y in pos.y..pos.y.saturating_add(384) {
                let at = Pos { y, ..pos };
                if !lava(world, at) {
                    return block_at(world, at).is_some_and(|id| {
                        matches!(
                            id.as_str(),
                            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                        )
                    });
                }
            }
            false
        }
        _ => false,
    }
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let mobs = mobs::require().map_err(missing)?;
    for species in SPECIES {
        mobs.add_mob(
            reg,
            &Mob {
                id: species.kind,
                carrier: species.carrier,
                attributes: species.attributes,
            },
        )?;
        for biome in species.biomes {
            mobs.add_spawn(
                reg,
                &Spawn {
                    kind: species.kind,
                    biomes: biome,
                    category: if species.kind == SERPENT {
                        SpawnCategory::Monster
                    } else {
                        SpawnCategory::Creature
                    },
                    weight: species.weight,
                    min_count: species.group.0,
                    max_count: species.group.1,
                    location: if species.kind == SERPENT {
                        SpawnLocation::InLava
                    } else {
                        SpawnLocation::OnGround
                    },
                    carrier_rules: false,
                },
                super::spawn_rule,
            )?;
        }
    }
    let items = items::require().map_err(missing)?;
    for (id, display_name, carrier, model) in [
        (
            "alexsmobs:bone_serpent_tooth",
            "Bone Serpent Tooth",
            "minecraft:bone",
            "minecraft:item/bone",
        ),
        (
            "alexsmobs:komodo_spit",
            "Komodo Spit",
            "minecraft:slime_ball",
            "minecraft:item/slime_ball",
        ),
        (
            "alexsmobs:komodo_spit_bottle",
            "Komodo Spit Bottle",
            "minecraft:glass_bottle",
            "minecraft:item/glass_bottle",
        ),
        (
            "alexsmobs:poison_bottle",
            "Poison Bottle",
            "minecraft:glass_bottle",
            "minecraft:item/glass_bottle",
        ),
        (
            "alexsmobs:tarantula_hawk_wing_fragment",
            "Tarantula Hawk Wing Fragment",
            "minecraft:feather",
            "minecraft:item/feather",
        ),
        (
            "alexsmobs:tarantula_hawk_wing",
            "Tarantula Hawk Wing",
            "minecraft:paper",
            "minecraft:item/paper",
        ),
        (
            "alexsmobs:tarantula_hawk_elytra",
            "Tarantula Hawk Elytra",
            "minecraft:elytra",
            "minecraft:item/elytra",
        ),
        (
            "alexsmobs:shed_snake_skin",
            "Shed Snake Skin",
            "minecraft:leather",
            "minecraft:item/leather",
        ),
    ] {
        items.add_item(
            reg,
            &Item {
                id,
                display_name,
                carrier,
                model,
            },
        )?;
    }
    let effects = effects::require().map_err(missing)?;
    items.item_durability(reg, "alexsmobs:tarantula_hawk_elytra", 800)?;
    effects.on_effect(reg, KOMODO, super::effect_veto)?;
    effects.on_effect(reg, SERPENT, super::effect_veto)?;
    let ai = mob_ai::require().map_err(missing)?;
    for kind in [TOAD, SERPENT] {
        ai.on_hurt(reg, kind, super::hurt_veto)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_spawn_pool_defaults() {
        assert_eq!(
            SPECIES
                .iter()
                .map(|s| (s.kind, s.weight, s.group))
                .collect::<Vec<_>>(),
            [
                (ANACONDA, 12, (1, 1)),
                (KOMODO, 16, (1, 2)),
                (TOAD, 30, (5, 5)),
                (HAWK, 6, (1, 1)),
                (SERPENT, 8, (1, 1)),
            ]
        );
        assert!(!HAWK_BIOMES.contains(&"#minecraft:is_badlands"));
        assert!(!KOMODO_BIOMES.contains(&"minecraft:bamboo_jungle"));
    }
}
