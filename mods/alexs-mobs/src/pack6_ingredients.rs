//! Plain Item(new Item.Properties()) entries owned by pack 6.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    container_loot::{self, LootTableAppend},
    items::{self, Item},
    mob_ai::{self, MobAiExtension},
};

const PIGSHOES_LOOT: &str = "alexsmobs:gameplay/pigshoes";
const LAVA_BOTTLE: &str = "alexsmobs:lava_bottle";
const RABBIT_TEMPT_ITEM: &str = "alexsmobs:mungal_spores";

fn lava_bottle_defaults() -> Result<Vec<u8>, RegistrationError> {
    use fastnbt::Value;
    fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        (
            "components".into(),
            Value::Compound(super::MobNbt::from([(
                "minecraft:max_stack_size".into(),
                Value::Int(1),
            )])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    items::require_defaults()?;
    mob_ai::require()?.require_extension(MobAiExtension::VanillaTempt)?;
    container_loot::require()?.require_tables()
}

fn pigshoes_tables(key: &str) -> Vec<LootTableAppend> {
    if key == "minecraft:gameplay/piglin_bartering" {
        vec![LootTableAppend {
            table: PIGSHOES_LOOT.into(),
            inherit_modifiers: false,
        }]
    } else {
        Vec::new()
    }
}

// Names are the released en_us translations. Models are vanilla placeholders
// until the original assets can be imported locally.
const INGREDIENTS: &[(&str, &str, &str)] = &[
    (
        "alexsmobs:shark_tooth",
        "Shark Tooth",
        "minecraft:item/bone",
    ),
    (
        "alexsmobs:centipede_leg",
        "Cave Centipede Leg",
        "minecraft:item/stick",
    ),
    (
        "alexsmobs:moose_antler",
        "Moose Antler",
        "minecraft:item/bone",
    ),
    (
        "alexsmobs:mimicream",
        "Mimicream",
        "minecraft:item/magma_cream",
    ),
    (
        "alexsmobs:soul_heart",
        "Soul Heart",
        "minecraft:item/ghast_tear",
    ),
    (
        "alexsmobs:spiked_scute",
        "Spiked Scute",
        "minecraft:item/turtle_scute",
    ),
    (
        "alexsmobs:guster_eye",
        "Guster Eye",
        "minecraft:item/ender_eye",
    ),
    (
        "alexsmobs:warped_muscle",
        "Warped Muscle",
        "minecraft:item/warped_fungus",
    ),
    (
        "alexsmobs:hemolymph_sac",
        "Hemolymph Sac",
        "minecraft:item/slime_ball",
    ),
    (
        "alexsmobs:dropbear_claw",
        "Dropbear Claw",
        "minecraft:item/rabbit_foot",
    ),
    (
        "alexsmobs:cachalot_whale_tooth",
        "Cachalot Whale Tooth",
        "minecraft:item/bone",
    ),
    (
        "alexsmobs:falconry_hood",
        "Falconry Hood",
        "minecraft:item/leather_helmet",
    ),
    (
        "alexsmobs:void_worm_mandible",
        "Void Worm Mandible",
        "minecraft:item/bone",
    ),
    (
        "alexsmobs:serrated_shark_tooth",
        "Serrated Shark Tooth",
        "minecraft:item/flint",
    ),
    (
        "alexsmobs:froststalker_horn",
        "Froststalker Horn",
        "minecraft:item/bone",
    ),
    (
        "alexsmobs:rocky_shell",
        "Rocky Shell",
        "minecraft:item/turtle_scute",
    ),
    (
        RABBIT_TEMPT_ITEM,
        "Mungal Spores",
        "minecraft:item/red_mushroom",
    ),
    ("alexsmobs:bison_fur", "Bison Fur", "minecraft:item/leather"),
    (
        "alexsmobs:lost_tentacle",
        "Lost Tentacle",
        "minecraft:item/ink_sac",
    ),
    ("alexsmobs:fish_bones", "Fish Bones", "minecraft:item/bone"),
    (
        "alexsmobs:skreecher_soul",
        "Skreecher Soul",
        "minecraft:item/ghast_tear",
    ),
    (
        "alexsmobs:elastic_tendon",
        "Elastic Tendon",
        "minecraft:item/string",
    ),
    (
        "alexsmobs:banana_slug_slime",
        "Banana Slug Slime",
        "minecraft:item/slime_ball",
    ),
];

const FIREPROOF_INGREDIENTS: &[(&str, &str, &str)] = &[
    (
        "alexsmobs:straddlite",
        "Straddlite",
        "minecraft:item/nether_brick",
    ),
    (
        "alexsmobs:straddle_helmet",
        "Straddlite Tack",
        "minecraft:item/netherite_helmet",
    ),
    (
        "alexsmobs:straddle_saddle",
        "Straddlite Saddle",
        "minecraft:item/saddle",
    ),
];

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    container_loot::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register_tables(reg, pigshoes_tables)?;
    let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for &(id, display_name, model) in INGREDIENTS {
        items.add_item(
            reg,
            &Item {
                id,
                display_name,
                carrier: "minecraft:paper",
                model,
            },
        )?;
    }
    // ServerEvents.java adds a separate priority-3 non-scared goal, not a breeding food.
    if super::config::bunfungus_transformation() {
        mob_ai::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_vanilla_tempt(reg, "minecraft:rabbit", RABBIT_TEMPT_ITEM, 3, 1.0, false)?;
    }
    let defaults = super::straddlite::fireproof_defaults()?;
    let fireproof = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    // Filling glass bottles in source lava and lava-vision brewing require
    // vanilla use-in-air/fluid raycast and custom brewing hooks.
    fireproof.add_item(
        reg,
        &Item {
            id: LAVA_BOTTLE,
            display_name: "Lava Bottle",
            carrier: "minecraft:paper",
            model: "minecraft:item/honey_bottle",
        },
        &lava_bottle_defaults()?,
    )?;
    for &(id, display_name, model) in FIREPROOF_INGREDIENTS {
        fireproof.add_item(
            reg,
            &Item {
                id,
                display_name,
                carrier: "minecraft:paper",
                model,
            },
            &defaults,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fastnbt::Value;
    use serde_json::Value as Json;

    #[test]
    fn rabbit_tempt_item_is_registered_as_plain_mungal_spores() {
        assert!(
            INGREDIENTS
                .iter()
                .any(|(id, name, _)| *id == RABBIT_TEMPT_ITEM && *name == "Mungal Spores")
        );
    }

    #[test]
    fn lava_bottle_is_nonstackable_and_not_fireproof() {
        let defaults: super::super::MobNbt =
            fastnbt::from_bytes(&lava_bottle_defaults().unwrap()).unwrap();
        let Value::Compound(components) = &defaults["components"] else {
            panic!("missing components");
        };
        assert_eq!(components["minecraft:max_stack_size"], Value::Int(1));
        assert!(!components.contains_key("minecraft:damage_resistant"));
    }

    #[test]
    fn hogshoes_append_only_to_piglin_bartering() {
        let tables = pigshoes_tables("minecraft:gameplay/piglin_bartering");
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[0].table, PIGSHOES_LOOT);
        assert!(pigshoes_tables(PIGSHOES_LOOT).is_empty());
        assert!(pigshoes_tables("minecraft:chests/bastion_treasure").is_empty());
        let loot: Json = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/loot_table/gameplay/pigshoes.json"
        ))
        .unwrap();
        assert_eq!(loot["pools"][0]["entries"][0]["name"], "alexsmobs:pigshoes");
        assert!(
            (loot["pools"][0]["conditions"][0]["chance"]
                .as_f64()
                .unwrap()
                - 0.025)
                .abs()
                < 1e-8
        );
    }

    #[test]
    fn straddlite_gear_is_fire_resistant_and_craftable() {
        let defaults: super::super::MobNbt =
            fastnbt::from_bytes(&super::super::straddlite::fireproof_defaults().unwrap()).unwrap();
        let Value::Compound(components) = &defaults["components"] else {
            panic!("missing components")
        };
        let Value::Compound(resistance) = &components["minecraft:damage_resistant"] else {
            panic!("missing resistance")
        };
        assert_eq!(
            resistance["types"],
            Value::String("#minecraft:is_fire".into())
        );
        let tag: Json = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/tags/item/animal_dictionary_ingredient.json"
        ))
        .unwrap();
        assert!(
            tag["values"]
                .as_array()
                .unwrap()
                .iter()
                .any(|id| id == FIREPROOF_INGREDIENTS[0].0)
        );
        for (id, raw, count) in [
            (
                FIREPROOF_INGREDIENTS[1].0,
                include_str!("../resources/data/alexsmobs/recipe/straddle_helmet.json"),
                3,
            ),
            (
                FIREPROOF_INGREDIENTS[2].0,
                include_str!("../resources/data/alexsmobs/recipe/straddle_saddle.json"),
                2,
            ),
            (
                super::super::straddleboard::ITEM,
                include_str!("../resources/data/alexsmobs/recipe/straddleboard.json"),
                4,
            ),
        ] {
            let recipe: Json = serde_json::from_str(raw).unwrap();
            assert_eq!(recipe["result"]["id"], id);
            assert_eq!(recipe["key"]["S"]["item"], FIREPROOF_INGREDIENTS[0].0);
            assert_eq!(
                recipe["pattern"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| row.as_str().unwrap().matches('S').count())
                    .sum::<usize>(),
                count
            );
        }
    }
}
