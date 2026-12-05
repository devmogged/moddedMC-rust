//! Release 1.22.9 species and item definitions for the second species pack.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, Block, BlockMaterial, State, World},
    effects,
    entities::{self, Entity},
    interaction::{self, UseItem, UseMob, UseResult},
    items::{self, Item},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};
use std::collections::HashMap;

pub const CROCODILE: &str = "alexsmobs:crocodile";
pub const OCTOPUS: &str = "alexsmobs:mimic_octopus";
pub const BEAR: &str = "alexsmobs:grizzly_bear";
pub const RACCOON: &str = "alexsmobs:raccoon";
pub const CROW: &str = "alexsmobs:crow";
const EGG: &str = "alexsmobs:crocodile_egg";
const BUCKET: &str = "alexsmobs:mimic_octopus_bucket";
const DUST: &str = "alexsmobs:bear_dust";

struct Species {
    id: &'static str,
    carrier: &'static str,
    health: f64,
    attack: f64,
    speed: f64,
    extras: &'static [(&'static str, f64)],
    weight: i32,
    group: (i32, i32),
    biomes: &'static [&'static str],
}

const FORESTS: &[&str] = &[
    "#minecraft:is_forest",
    "#minecraft:is_taiga",
    "minecraft:cherry_grove",
    "terralith:alpine_grove",
    "terralith:blooming_valley",
    "terralith:lavender_forest",
    "terralith:lavender_valley",
    "terralith:moonlight_grove",
    "terralith:moonlight_valley",
    "terralith:sakura_grove",
    "terralith:sakura_valley",
    "terralith:highlands",
    "terralith:shield_clearing",
    "terralith:valley_clearing",
    "terralith:alpine_highlands",
    "terralith:cloud_forest",
    "terralith:forested_highlands",
    "terralith:lush_valley",
    "terralith:shield",
    "terralith:snowy_maple_forest",
    "terralith:snowy_shield",
    "terralith:temperate_highlands",
    "terralith:wintry_forest",
    "terralith:yosemite_lowlands",
    "terralith:bryce_canyon",
    "terralith:skylands_autumn",
    "biomesoplenty:redwood_forest",
    "biomesoplenty:snowblossom_grove",
];
const RACCOON_BIOMES: &[&str] = &[
    "#minecraft:is_forest",
    "#minecraft:is_taiga",
    "minecraft:plains",
    "minecraft:sunflower_plains",
    "minecraft:snowy_plains",
    "minecraft:cherry_grove",
    "terralith:alpine_grove",
    "terralith:birch_taiga",
    "terralith:blooming_valley",
    "terralith:lavender_forest",
    "terralith:lavender_valley",
    "terralith:moonlight_grove",
    "terralith:moonlight_valley",
    "terralith:sakura_grove",
    "terralith:sakura_valley",
    "terralith:cold_shrubland",
    "terralith:highlands",
    "terralith:hot_shrubland",
    "terralith:rocky_shrubland",
    "terralith:shield_clearing",
    "terralith:steppe",
    "terralith:valley_clearing",
    "terralith:temperate_highlands",
    "terralith:skylands_autumn",
    "terralith:mirage_isles",
    "biomesoplenty:redwood_forest",
    "biomesoplenty:snowblossom_grove",
];
const CROW_BIOMES: &[&str] = &[
    "#minecraft:is_forest",
    "#minecraft:is_taiga",
    "minecraft:plains",
    "minecraft:sunflower_plains",
    "minecraft:snowy_plains",
    "terralith:cold_shrubland",
    "terralith:highlands",
    "terralith:hot_shrubland",
    "terralith:rocky_shrubland",
    "terralith:shield_clearing",
    "terralith:steppe",
    "terralith:valley_clearing",
    "terralith:alpine_grove",
    "terralith:birch_taiga",
    "terralith:blooming_valley",
    "terralith:lavender_forest",
    "terralith:lavender_valley",
    "terralith:moonlight_grove",
    "terralith:moonlight_valley",
    "terralith:sakura_grove",
    "terralith:sakura_valley",
    "terralith:alpine_highlands",
    "terralith:forested_highlands",
    "terralith:lush_valley",
    "terralith:shield",
    "terralith:snowy_maple_forest",
    "terralith:temperate_highlands",
    "terralith:wintry_forest",
    "terralith:yosemite_lowlands",
    "terralith:skylands_autumn",
    "terralith:skylands_spring",
    "terralith:skylands_winter",
    "terralith:mirage_isles",
    "terralith:cloud_forest",
    "minecraft:cherry_grove",
    "biomesoplenty:snowblossom_grove",
];

// AMEntityRegistry, bakeAttributes, DefaultBiomes, AMConfig and AMWorldRegistry.
// shortcut: the vanilla carriers provide movement and stock-client presentation;
// selective native goals, exact amphibious/flying navigation and age geometry are separate gates.
const SPECIES: &[Species] = &[
    Species {
        id: CROCODILE,
        carrier: "minecraft:wolf",
        health: 30.,
        attack: 10.,
        speed: 0.25,
        extras: &[
            ("minecraft:follow_range", 15.),
            ("minecraft:armor", 8.),
            ("minecraft:knockback_resistance", 0.4_f32 as f64),
        ],
        weight: 20,
        group: (1, 2),
        biomes: &[
            "minecraft:swamp",
            "minecraft:mangrove_swamp",
            "minecraft:river",
            "biomesoplenty:tropic_beach",
            "terralith:orchid_swamp",
            "terralith:red_oasis",
            "terralith:warm_river",
        ],
    },
    Species {
        id: OCTOPUS,
        carrier: "minecraft:cod",
        health: 16.,
        attack: 2.,
        speed: 0.2_f32 as f64,
        extras: &[("minecraft:armor", 0.)],
        weight: 9,
        group: (1, 2),
        biomes: &["minecraft:warm_ocean"],
    },
    Species {
        id: BEAR,
        carrier: "minecraft:polar_bear",
        health: 55.,
        attack: 8.,
        speed: 0.25,
        extras: &[("minecraft:knockback_resistance", 0.6_f32 as f64)],
        weight: 8,
        group: (2, 3),
        biomes: FORESTS,
    },
    Species {
        id: RACCOON,
        carrier: "minecraft:fox",
        health: 9.,
        attack: 2.,
        speed: 0.25,
        extras: &[],
        weight: 10,
        group: (2, 4),
        biomes: RACCOON_BIOMES,
    },
    Species {
        id: CROW,
        carrier: "minecraft:parrot",
        health: 8.,
        attack: 1.,
        speed: 0.2_f32 as f64,
        extras: &[],
        weight: 10,
        group: (3, 5),
        biomes: CROW_BIOMES,
    },
];

pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_fish_buckets()?;
    items::require_defaults()?;
    moddedmc_api::stacks::require_inspection()?;
    content::require()?.require_block_material()?;
    Ok(())
}

// The SDK installs one interaction callback per library, not per species.
pub(super) fn use_mob(click: &mut UseMob<'_>) -> UseResult {
    if super::pack6h_lasso::interact(click) == UseResult::Success {
        return UseResult::Success;
    }
    match click.mob.and_then(|mob| mobs::require().ok()?.kind(mob)) {
        Some(super::GAZELLE) => super::gazelle_interact(click),
        Some(super::desert::ROADRUNNER | super::desert::RATTLESNAKE) => {
            super::desert::interact(click)
        }
        Some(super::jerboa::JERBOA) => super::jerboa::interact(click),
        Some(super::bald_eagle::KIND) => super::bald_eagle::interact(click),
        Some(super::seagull::KIND) => super::seagull::interact(click),
        Some(super::banana_slug::KIND) => super::banana_slug::interact(click),
        Some(super::blobfish::KIND) => super::blobfish::interact(click),
        Some(super::toucan::KIND) => super::toucan::interact(click),
        Some(super::sugar_glider::KIND) => super::sugar_glider::interact(click),
        Some(super::potoo::KIND) => super::potoo::interact(click),
        Some(super::blue_jay::KIND) => super::blue_jay::interact(click),
        Some(RACCOON) => super::blue_jay::interact_raccoon(click),
        Some(super::triops::KIND) => super::triops::interact(click),
        Some(super::anteater::KIND) => super::anteater::interact(click),
        Some(super::cosmaw::KIND) => super::cosmaw::interact(click),
        Some(super::gelada_monkey::KIND) => super::gelada_monkey::interact(click),
        Some(super::cosmic_cod::KIND) => super::cosmic_cod::interact(click),
        Some(super::flutter::KIND) => super::flutter::interact(click),
        Some(super::maned_wolf::KIND) => super::maned_wolf::interact(click),
        Some(super::rain_frog::KIND) => super::rain_frog::interact(click),
        Some(super::skunk::KIND) => super::skunk::interact(click),
        Some(super::cachalot_whale::KIND) => super::cachalot_whale::interact(click),
        Some(super::caiman::KIND) => super::caiman::interact(click),
        Some(CROCODILE) => super::crocodile::interact(click),
        Some(CROW) => super::crow::interact(click),
        Some(super::stradpole::KIND) => super::stradpole::interact(click),
        Some(super::platypus::KIND) => super::platypus::interact(click),
        Some(super::seal::KIND) => super::seal::interact(click),
        Some(super::terrapin::KIND) => super::terrapin::interact(click),
        Some(super::catfish::KIND) => super::catfish::interact(click),
        Some(super::tasmanian_devil::KIND) => super::tasmanian_devil::interact(click),
        Some(super::spectre::KIND) => super::spectre::interact(click),
        Some(super::shoebill::KIND) => super::shoebill::interact(click),
        Some(super::mantis_shrimp::KIND) => super::mantis_shrimp::interact(click),
        Some(super::mudskipper::KIND) => super::mudskipper::interact(click),
        Some(super::mungus::KIND) => super::mungus::interact(click),
        Some(super::bunfungus::KIND) => super::bunfungus::interact(click),
        Some(super::alligator_snapping_turtle::KIND) => {
            super::alligator_snapping_turtle::interact(click)
        }
        Some(OCTOPUS) => super::mimic_octopus::interact(click),
        Some(super::pack5::KOMODO) => super::pack5::use_pet(click),
        Some(super::snow_leopard::KIND) => super::snow_leopard::interact(click),
        Some(super::tiger::KIND) => super::tiger::interact(click),
        Some(super::bison::KIND) => super::bison::interact(click),
        Some(super::moose::KIND) => super::moose::interact(click),
        Some(super::rhinoceros::KIND) => super::rhinoceros::interact(click),
        Some(super::tusklin::KIND) => super::tusklin::interact(click),
        Some(super::laviathan::KIND) => super::laviathan::interact(click),
        Some(super::froststalker::KIND) => super::froststalker::interact(click),
        Some("alexsmobs:fly" | "alexsmobs:cockroach" | super::insects::ANT) => {
            super::insects::interact(click)
        }
        _ => super::pack3::use_mob(click),
    }
}

fn floor_matches(world: World<'_>, pos: Pos, tag: &str) -> bool {
    let (Ok(content), Ok(tags)) = (content::require(), tags::require()) else {
        return false;
    };
    let mut state = [0];
    world.read(&[pos], &mut state)
        && content.describe_state(state[0]).is_some_and(|state| {
            tags.contains("block", tag, state.split('[').next().unwrap_or(&state))
        })
}

pub fn owns(kind: &str) -> bool {
    SPECIES.iter().any(|s| s.id == kind)
}

// Release isInvulnerableTo overrides. The ordinary native damage rules
// still run for every other damage type.
pub fn immune(kind: &str, damage: &str) -> bool {
    match kind {
        CROCODILE => matches!(damage, "minecraft:drown" | "minecraft:in_wall"),
        BEAR => matches!(damage, "minecraft:sting" | "minecraft:in_wall"),
        CROW => matches!(
            damage,
            "minecraft:in_wall" | "minecraft:fall" | "minecraft:cactus"
        ),
        _ => false,
    }
}

pub fn hurt_sound(world: World<'_>, mob: Entity<'_>, kind: &str) {
    let sound = match kind {
        CROCODILE => "alexsmobs:crocodile_hurt",
        OCTOPUS => "alexsmobs:mimic_octopus_hurt",
        BEAR if mob.flags() & entities::ENTITY_ALIVE == 0 => "alexsmobs:grizzly_bear_die",
        BEAR => "alexsmobs:grizzly_bear_hurt",
        RACCOON => "alexsmobs:raccoon_hurt",
        CROW => "alexsmobs:crow_hurt",
        _ => return,
    };
    super::desert::mob_sound(world, mob, sound, 1.);
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let pos = check.position;
    match check.kind {
        BEAR | RACCOON => {
            (check.kind != BEAR || check.biome != "minecraft:sparse_jungle")
                && floor_matches(
                    world,
                    Pos {
                        y: pos.y - 1,
                        ..pos
                    },
                    "minecraft:animals_spawnable_on",
                )
                && world.raw_brightness(pos, 0).is_some_and(|light| light > 8)
        }
        CROW => world.raw_brightness(pos, 0).is_some_and(|light| light > 8),
        // shortcut: use the vanilla overworld sea level; custom dimensions need a host sea-level read.
        CROCODILE => {
            pos.y < 67
                && floor_matches(
                    world,
                    Pos {
                        y: pos.y - 1,
                        ..pos
                    },
                    "alexsmobs:crocodile_spawns",
                )
        }
        OCTOPUS => {
            let mut floor = pos;
            while floor.y > 1 {
                match world.fluid_id(floor).as_deref() {
                    Some("minecraft:empty") => break,
                    Some(_) => floor.y -= 1,
                    None => return false,
                }
            }
            floor.y < 64 && floor_matches(world, floor, "alexsmobs:mimic_octopus_spawns")
        }
        _ => false,
    }
}

fn compound(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Compound(
        entries
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect(),
    )
}
fn string(s: &str) -> Value {
    Value::String(s.to_owned())
}

struct Armor {
    id: &'static str,
    name: &'static str,
    carrier: &'static str,
    model: &'static str,
    slot: &'static str,
    durability: i32,
    defense: f64,
    toughness: f64,
    enchantability: i32,
    // Custom repair ingredients are resolved from item tags after the registry is loaded.
    repair: &'static str,
    sound: &'static str,
}
const ARMOR: &[Armor] = &[
    Armor {
        id: "alexsmobs:crocodile_chestplate",
        name: "Crocodile Chestplate",
        carrier: "minecraft:iron_chestplate",
        model: "minecraft:item/iron_chestplate",
        slot: "chest",
        durability: 352,
        defense: 7.,
        toughness: 1.,
        enchantability: 25,
        repair: "#alexsmobs:crocodile_scute_repair",
        sound: "minecraft:item.armor.equip_turtle",
    },
    Armor {
        id: "alexsmobs:frontier_cap",
        name: "Frontier Cap",
        carrier: "minecraft:leather_helmet",
        model: "minecraft:item/leather_helmet",
        slot: "head",
        durability: 187,
        defense: 3.,
        toughness: 2.5,
        enchantability: 21,
        repair: "#alexsmobs:raccoon_tail_repair",
        sound: "minecraft:item.armor.equip_leather",
    },
    Armor {
        id: "alexsmobs:rocky_chestplate",
        name: "Rocky Chestplate",
        carrier: "minecraft:iron_chestplate",
        model: "minecraft:item/iron_chestplate",
        slot: "chest",
        durability: 320,
        defense: 7.,
        toughness: 0.5,
        enchantability: 10,
        repair: "#alexsmobs:rocky_shell_repair",
        sound: "minecraft:item.armor.equip_turtle",
    },
];
fn armor_components(a: &Armor) -> Value {
    let mut attributes = vec![("armor", a.defense), ("armor_toughness", a.toughness)];
    // ItemModArmor.java:77–86. Forge swim speed has no direct 26.3 equivalent;
    // water movement efficiency is the native, bounded swimming benefit.
    if a.id == "alexsmobs:crocodile_chestplate" {
        attributes.push(("water_movement_efficiency", 1.));
    }
    let modifiers = attributes
        .into_iter()
        .map(|(kind, amount)| {
            compound([
                ("type", string(&format!("minecraft:{kind}"))),
                ("id", string(&format!("{}/{kind}", a.id))),
                ("amount", Value::Double(amount)),
                ("operation", string("add_value")),
                ("slot", string(a.slot)),
            ])
        })
        .collect();
    compound([
        ("minecraft:max_damage", Value::Int(a.durability)),
        (
            "minecraft:enchantable",
            compound([("value", Value::Int(a.enchantability))]),
        ),
        (
            "minecraft:repairable",
            compound([("items", string(a.repair))]),
        ),
        ("minecraft:attribute_modifiers", Value::List(modifiers)),
        (
            "minecraft:equippable",
            compound([
                ("slot", string(a.slot)),
                ("equip_sound", string(a.sound)),
                (
                    "asset_id",
                    string(if a.slot == "head" {
                        "minecraft:leather"
                    } else {
                        "minecraft:iron"
                    }),
                ),
            ]),
        ),
    ])
}

fn register_items(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let items = items::require().map_err(missing)?;
    for (id, display_name, carrier, model) in [
        (
            "alexsmobs:crocodile_scute",
            "Crocodile Scute",
            "minecraft:turtle_scute",
            "minecraft:item/turtle_scute",
        ),
        (
            "alexsmobs:bear_fur",
            "Bear Fur",
            "minecraft:rabbit_hide",
            "minecraft:item/rabbit_hide",
        ),
        (
            "alexsmobs:raccoon_tail",
            "Raccoon Tail",
            "minecraft:rabbit_foot",
            "minecraft:item/rabbit_foot",
        ),
        (
            "alexsmobs:banner_pattern_bear",
            "Bear Banner Pattern",
            "minecraft:paper",
            "minecraft:item/flower_banner_pattern",
        ),
        (
            BUCKET,
            "Bucket of Mimic Octopus",
            "minecraft:cod_bucket",
            "minecraft:item/cod_bucket",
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
    let defaults = items::require_defaults().map_err(missing)?;
    let dust = fastnbt::to_bytes(&HashMap::from([
        ("id", string("minecraft:paper")),
        (
            "components",
            compound([("minecraft:rarity", string("epic"))]),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults.add_item(
        reg,
        &Item {
            id: DUST,
            display_name: "Bear Dust",
            carrier: "minecraft:paper",
            model: "minecraft:item/glowstone_dust",
        },
        &dust,
    )?;
    for a in ARMOR {
        let bytes = fastnbt::to_bytes(&HashMap::from([
            ("id", string(a.carrier)),
            ("components", armor_components(a)),
        ]))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(
            reg,
            &Item {
                id: a.id,
                display_name: a.name,
                carrier: a.carrier,
                model: a.model,
            },
            &bytes,
        )?;
    }
    Ok(())
}

fn register_egg(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let content = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let props: Vec<_> = (1..=4)
        .flat_map(|eggs| (0..=2).map(move |hatch| format!("eggs={eggs},hatch={hatch}")))
        .collect();
    let physical: Vec<_> = props
        .iter()
        .map(|p| format!("minecraft:turtle_egg[{p}]"))
        .collect();
    let states: Vec<_> = props
        .iter()
        .zip(&physical)
        .map(|(properties, physical)| State {
            properties,
            physical,
            model: "minecraft:block/turtle_egg",
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape: &[],
        })
        .collect();
    // The physical template supplies the egg shape; hatching into an actual baby
    // is deferred until native age-aware spawning can be used.
    content.add_block(
        reg,
        &Block {
            id: EGG,
            display_name: "Crocodile Egg",
            entity: "",
            item_model: "minecraft:item/turtle_egg",
            states: &states,
        },
        None,
    )?;
    content.set_block_material(
        reg,
        EGG,
        &BlockMaterial {
            template: "minecraft:iron_block",
            hardness: Some(0.5),
            map_color: Some("sand"),
        },
    )
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let mobs = mobs::require().map_err(missing)?;
    register_items(reg)?;
    register_egg(reg)?;
    for s in SPECIES {
        let mut attributes = vec![
            ("minecraft:max_health", s.health),
            ("minecraft:attack_damage", s.attack),
            ("minecraft:movement_speed", s.speed),
        ];
        attributes.extend_from_slice(s.extras);
        mobs.add_mob(
            reg,
            &Mob {
                id: s.id,
                carrier: s.carrier,
                attributes: &attributes,
            },
        )?;
        for biome in s.biomes {
            let aquatic = s.id == OCTOPUS;
            mobs.add_spawn(
                reg,
                &Spawn {
                    kind: s.id,
                    biomes: biome,
                    category: if aquatic {
                        SpawnCategory::WaterCreature
                    } else {
                        SpawnCategory::Creature
                    },
                    weight: s.weight,
                    min_count: s.group.0,
                    max_count: s.group.1,
                    location: if aquatic {
                        SpawnLocation::InWater
                    } else {
                        SpawnLocation::OnGround
                    },
                    carrier_rules: false,
                },
                super::spawn_rule,
            )?;
        }
    }
    mobs::require_fish_buckets()
        .map_err(missing)?
        .bind(reg, BUCKET, OCTOPUS)?;
    super::crocodile::register(reg)?;
    super::grizzly::register(reg)?;
    super::raccoon::register(reg)?;
    super::crow::register(reg)?;
    super::mimic_octopus::register(reg)?;
    let interaction = interaction::require().map_err(missing)?;
    for kind in [CROCODILE, CROW, OCTOPUS, RACCOON] {
        interaction.on_use_mob(reg, kind, use_mob)?;
    }
    Ok(())
}

pub fn use_item(context: &mut UseItem<'_>) -> UseResult {
    if context.item == super::cachalot_echo::ITEM {
        return super::cachalot_echo::use_item(context);
    }
    if context.item != DUST {
        return UseResult::Pass;
    }
    let (Some(player), Ok(effects)) = (context.player, effects::require()) else {
        return UseResult::Fail;
    };
    let Some(view) = player.view() else {
        return UseResult::Fail;
    };
    // ItemBearDust.java:25–31 emits a vibration before playing the sound.
    effects.emit_game_event(
        context.world,
        "minecraft:item_interact_start",
        view.position,
        Some(player.id()),
    );
    effects.play_sound(
        context.world,
        view.position,
        "alexsmobs:bear_dust",
        effects::SOUND_PLAYERS,
        0.75,
        0.9 + super::random(10000) as f32 * 0.00002,
    );
    context.cooldown(3);
    if let Ok(mobs) = mobs::require() {
        let _ = mobs.award_stat(player, "minecraft:used", DUST, 1);
    }
    UseResult::Success
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn released_species_damage_immunities() {
        assert!(immune(CROCODILE, "minecraft:drown"));
        assert!(immune(CROCODILE, "minecraft:in_wall"));
        assert!(!immune(CROCODILE, "minecraft:cactus"));
        assert!(immune(BEAR, "minecraft:sting"));
        assert!(!immune(BEAR, "minecraft:drown"));
        assert!(immune(CROW, "minecraft:fall"));
        assert!(immune(CROW, "minecraft:cactus"));
        assert!(!immune(CROW, "minecraft:mob_attack"));
        assert!(!immune(OCTOPUS, "minecraft:drown"));
        assert!(!immune(RACCOON, "minecraft:sting"));
    }
    #[test]
    fn release_spawn_weights_and_groups() {
        assert_eq!(
            SPECIES
                .iter()
                .map(|s| (s.id, s.weight, s.group))
                .collect::<Vec<_>>(),
            vec![
                (CROCODILE, 20, (1, 2)),
                (OCTOPUS, 9, (1, 2)),
                (BEAR, 8, (2, 3)),
                (RACCOON, 10, (2, 4)),
                (CROW, 10, (3, 5))
            ]
        );
    }
    #[test]
    fn armor_defaults_reference_packaged_repair_tags() {
        let ingredients = ["crocodile_scute", "raccoon_tail", "rocky_shell"];
        assert_eq!(ARMOR.len(), ingredients.len());
        for (armor, ingredient) in ARMOR.iter().zip(ingredients) {
            let Value::Compound(components) = armor_components(armor) else {
                panic!("expected armor components")
            };
            let tag = format!("{ingredient}_repair");
            assert_eq!(
                components["minecraft:repairable"],
                compound([("items", string(&format!("#alexsmobs:{tag}")))]),
                "{} must use a tag that can be decoded before custom items are registered",
                armor.id,
            );
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("resources/data/alexsmobs/tags/item")
                .join(format!("{tag}.json"));
            let definition = std::fs::read_to_string(path).expect("packaged repair tag");
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&definition).unwrap(),
                serde_json::json!({"values": [format!("alexsmobs:{ingredient}")]}),
            );
        }
    }

    #[test]
    fn released_armor_defense_toughness_and_durability() {
        for (a, damage, defense, toughness) in [
            (&ARMOR[0], 352, 7., 1.),
            (&ARMOR[1], 187, 3., 2.5),
            (&ARMOR[2], 320, 7., 0.5),
        ] {
            let Value::Compound(c) = armor_components(a) else {
                panic!("components")
            };
            assert_eq!(c["minecraft:max_damage"], Value::Int(damage));
            let Value::List(modifiers) = &c["minecraft:attribute_modifiers"] else {
                panic!("modifiers")
            };
            let amounts = modifiers
                .iter()
                .map(|m| match m {
                    Value::Compound(m) => m["amount"].clone(),
                    _ => panic!("modifier"),
                })
                .collect::<Vec<_>>();
            assert_eq!(
                amounts,
                if a.id == "alexsmobs:crocodile_chestplate" {
                    vec![
                        Value::Double(defense),
                        Value::Double(toughness),
                        Value::Double(1.),
                    ]
                } else {
                    vec![Value::Double(defense), Value::Double(toughness)]
                }
            );
            if a.id == "alexsmobs:crocodile_chestplate" {
                assert_eq!(
                    modifiers[2],
                    compound([
                        ("type", string("minecraft:water_movement_efficiency")),
                        (
                            "id",
                            string("alexsmobs:crocodile_chestplate/water_movement_efficiency")
                        ),
                        ("amount", Value::Double(1.)),
                        ("operation", string("add_value")),
                        ("slot", string("chest")),
                    ])
                );
            }
        }
    }
}
