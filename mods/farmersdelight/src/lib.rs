//! Farmer's Delight 1.3.4 crops, food, ingredients and storage crates.
//! Source: ModBlocks and ModItems in vectorwing/FarmersDelight branch 1.21.

mod baking;
mod board;
mod crops;
pub mod cutting;
mod decor;
mod drinks;
pub mod food_values;
mod knives;
mod trades;

use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;

use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::{self, Block, Content, Placement, State},
    items::{self, Item, ItemDefaults, Items},
};

static CONTENT: OnceLock<Content> = OnceLock::new();
static ITEMS: OnceLock<Items> = OnceLock::new();
static ITEM_DEFAULTS: OnceLock<ItemDefaults> = OnceLock::new();

fn place_block(context: Placement<'_>) -> Option<u32> {
    let name = CONTENT.get()?.describe_state(context.state)?;
    match name.split('[').next()? {
        board::ID => board::place(context),
        crops::ropes::ID => crops::ropes::place(context),
        decor::RICE => decor::place_rice(context),
        decor::STRAW => decor::place_straw(context),
        _ => None,
    }
}

const STORAGE_BLOCKS: [(&str, &str, &str); 7] = [
    ("carrot_crate", "Carrot Crate", "minecraft:oak_planks"),
    ("potato_crate", "Potato Crate", "minecraft:oak_planks"),
    ("beetroot_crate", "Beetroot Crate", "minecraft:oak_planks"),
    ("cabbage_crate", "Cabbage Crate", "minecraft:oak_planks"),
    ("tomato_crate", "Tomato Crate", "minecraft:oak_planks"),
    ("onion_crate", "Onion Crate", "minecraft:oak_planks"),
    ("rice_bag", "Rice Bag", "minecraft:white_wool"),
];

const INGREDIENTS: [(&str, &str); 7] = [
    ("straw", "Straw"),
    ("canvas", "Canvas"),
    ("tree_bark", "Tree Bark"),
    ("rice_panicle", "Rice Panicle"),
    ("cabbage_seeds", "Cabbage Seeds"),
    ("tomato_seeds", "Tomato Seeds"),
    ("rotten_tomato", "Rotten Tomato"),
];

fn consume_effect(effect: &food_values::Effect) -> Result<Value, RegistrationError> {
    let id = match effect.id.as_str() {
        "minecraft:confusion" => "minecraft:nausea",
        "minecraft:movement_speed" => "minecraft:speed",
        id => id,
    };
    let duration =
        i32::try_from(effect.duration_ticks).map_err(|_| RegistrationError::InvalidDefinition)?;
    let amplifier =
        i32::try_from(effect.amplifier).map_err(|_| RegistrationError::InvalidDefinition)?;
    let show_particles = effect.show_particles.unwrap_or(true);
    let status = Value::Compound(HashMap::from([
        ("id".into(), Value::String(id.into())),
        ("duration".into(), Value::Int(duration)),
        ("amplifier".into(), Value::Int(amplifier)),
        (
            "ambient".into(),
            Value::Byte(i8::from(effect.ambient.unwrap_or(false))),
        ),
        (
            "show_particles".into(),
            Value::Byte(i8::from(show_particles)),
        ),
        ("show_icon".into(), Value::Byte(i8::from(show_particles))),
    ]));
    Ok(Value::Compound(HashMap::from([
        ("type".into(), Value::String("apply_effects".into())),
        ("probability".into(), Value::Float(effect.chance)),
        ("effects".into(), Value::List(vec![status])),
    ])))
}

fn food_components(
    profile: &food_values::FoodProfile,
    bowl: bool,
) -> Result<Value, RegistrationError> {
    let nutrition = profile
        .nutrition
        .ok_or(RegistrationError::InvalidDefinition)?;
    let modifier = profile
        .saturation_modifier
        .ok_or(RegistrationError::InvalidDefinition)?;
    // The 1.21.1 builder stores saturation as twice nutrition times its modifier.
    let food = Value::Compound(HashMap::from([
        ("nutrition".into(), Value::Int(nutrition)),
        (
            "saturation".into(),
            Value::Float(nutrition as f32 * modifier * 2.0),
        ),
    ]));
    let consume_seconds = if profile.fast == Some(true) { 0.8 } else { 1.6 };
    let mut consumable = HashMap::from([
        ("consume_seconds".into(), Value::Float(consume_seconds)),
        ("animation".into(), Value::String("eat".into())),
        ("has_consume_particles".into(), Value::Byte(1)),
    ]);
    if !profile.effects.is_empty() {
        let effects = profile
            .effects
            .iter()
            .map(consume_effect)
            .collect::<Result<Vec<_>, _>>()?;
        consumable.insert("on_consume_effects".into(), Value::List(effects));
    }
    let mut components = HashMap::from([
        ("minecraft:food".into(), food),
        ("minecraft:consumable".into(), Value::Compound(consumable)),
    ]);
    if bowl {
        components.insert("minecraft:max_stack_size".into(), Value::Int(16));
        components.insert(
            "minecraft:use_remainder".into(),
            Value::Compound(HashMap::from([
                ("id".into(), Value::String("minecraft:bowl".into())),
                ("count".into(), Value::Int(1)),
            ])),
        );
    }
    Ok(Value::Compound(components))
}

fn register_food(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
    name: &str,
    display_name: &str,
    profile_name: &str,
    bowl: bool,
) -> Result<(), RegistrationError> {
    let profile = food_values::profile(profile_name).ok_or(RegistrationError::InvalidDefinition)?;
    let carrier = "minecraft:paper";
    let stack = Value::Compound(HashMap::from([
        ("id".into(), Value::String(carrier.into())),
        ("components".into(), food_components(profile, bowl)?),
    ]));
    let nbt = fastnbt::to_bytes(&stack).map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults
        .add_item(
            registry,
            &Item {
                id: &format!("farmersdelight:{name}"),
                display_name,
                carrier,
                model: &format!("farmersdelight:item/{name}"),
            },
            &nbt,
        )
        .inspect_err(|err| {
            moddedmc_api::error(&format!(
                "Farmer's Delight could not register {name}: {err:?}"
            ))
        })
}

struct FarmersDelight;

impl Mod for FarmersDelight {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let content = content::require()?;
        let _ = CONTENT.set(content);
        let _ = ITEMS.set(items::require()?);
        let _ = ITEM_DEFAULTS.set(items::require_defaults()?);
        crops::start(content)?;
        board::start(content)?;
        decor::start()?;
        drinks::start()?;
        baking::start()?;
        trades::start()?;
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let content = CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?;
        let items = ITEMS.get().ok_or(RegistrationError::InvalidDefinition)?;
        for (name, display_name) in INGREDIENTS {
            let id = format!("farmersdelight:{name}");
            let model = format!("farmersdelight:item/{name}");
            items.add_item(
                registry,
                &Item {
                    id: &id,
                    display_name,
                    carrier: "minecraft:iron_ingot",
                    model: &model,
                },
            )?;
        }
        let defaults = *ITEM_DEFAULTS
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?;
        for (name, display_name, profile) in [
            ("cabbage", "Cabbage", "CABBAGE"),
            ("tomato", "Tomato", "TOMATO"),
            ("onion", "Onion", "ONION"),
            ("fried_egg", "Fried Egg", "FRIED_EGG"),
            ("egg_sandwich", "Egg Sandwich", "EGG_SANDWICH"),
            ("honey_cookie", "Honey Cookie", "COOKIES"),
            ("sweet_berry_cookie", "Sweet Berry Cookie", "COOKIES"),
            ("pie_crust", "Pie Crust", "PIE_CRUST"),
            ("pumpkin_slice", "Pumpkin Slice", "PUMPKIN_SLICE"),
            ("cabbage_leaf", "Cabbage Leaf", "CABBAGE_LEAF"),
            ("minced_beef", "Minced Beef", "MINCED_BEEF"),
            ("beef_patty", "Beef Patty", "BEEF_PATTY"),
            ("chicken_cuts", "Raw Chicken Cuts", "CHICKEN_CUTS"),
            (
                "cooked_chicken_cuts",
                "Cooked Chicken Cuts",
                "COOKED_CHICKEN_CUTS",
            ),
            ("bacon", "Raw Bacon", "BACON"),
            ("cooked_bacon", "Cooked Bacon", "COOKED_BACON"),
            ("cod_slice", "Raw Cod Slice", "COD_SLICE"),
            ("cooked_cod_slice", "Cooked Cod Slice", "COOKED_COD_SLICE"),
            ("salmon_slice", "Raw Salmon Slice", "SALMON_SLICE"),
            (
                "cooked_salmon_slice",
                "Cooked Salmon Slice",
                "COOKED_SALMON_SLICE",
            ),
            ("mutton_chops", "Raw Mutton Chops", "MUTTON_CHOPS"),
            (
                "cooked_mutton_chops",
                "Cooked Mutton Chops",
                "COOKED_MUTTON_CHOPS",
            ),
            ("ham", "Ham", "HAM"),
            ("smoked_ham", "Smoked Ham", "SMOKED_HAM"),
            ("raw_pasta", "Raw Pasta", "RAW_PASTA"),
            ("cake_slice", "Slice of Cake", "CAKE_SLICE"),
            ("apple_pie_slice", "Slice of Apple Pie", "PIE_SLICE"),
            (
                "sweet_berry_cheesecake_slice",
                "Slice of Sweet Berry Cheesecake",
                "PIE_SLICE",
            ),
            ("chocolate_pie_slice", "Slice of Chocolate Pie", "PIE_SLICE"),
            ("pumpkin_pie_slice", "Slice of Pumpkin Pie", "PIE_SLICE"),
            ("kelp_roll_slice", "Kelp Roll Slice", "KELP_ROLL_SLICE"),
        ] {
            register_food(defaults, registry, name, display_name, profile, false)?;
        }
        register_food(
            defaults,
            registry,
            "nether_salad",
            "Nether Salad",
            "NETHER_SALAD",
            true,
        )?;
        for (name, display_name, physical) in STORAGE_BLOCKS {
            let id = format!("farmersdelight:{name}");
            let model = format!("farmersdelight:block/{name}");
            let item_model = format!("farmersdelight:item/{name}");
            content.add_block(
                registry,
                &Block {
                    id: &id,
                    display_name,
                    entity: "",
                    item_model: &item_model,
                    states: &[State {
                        properties: "",
                        physical,
                        model: &model,
                        rotating_model: "",
                        x: 0,
                        y: 0,
                        orientation: [0.0, 0.0, 0.0, 1.0],
                        shape: &[],
                    }],
                },
                None,
            )?;
        }
        knives::register(defaults, registry)?;
        drinks::register(defaults, registry)?;
        baking::register(registry)?;
        board::register(*content, registry)?;
        crops::register(*content, registry)?;
        decor::register(*content, registry)?;
        trades::register(registry)
    }
}

moddedmc_api::export_mod!(FarmersDelight);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nether_salad_encodes_the_released_nausea_effect() -> Result<(), RegistrationError> {
        let invalid = RegistrationError::InvalidDefinition;
        let profile = food_values::profile("NETHER_SALAD").ok_or(invalid)?;
        let Value::Compound(components) = food_components(profile, true)? else {
            return Err(invalid);
        };
        let Some(Value::Compound(consumable)) = components.get("minecraft:consumable") else {
            return Err(invalid);
        };
        let nausea = Value::Compound(HashMap::from([
            ("id".into(), Value::String("minecraft:nausea".into())),
            ("duration".into(), Value::Int(240)),
            ("amplifier".into(), Value::Int(0)),
            ("ambient".into(), Value::Byte(0)),
            ("show_particles".into(), Value::Byte(1)),
            ("show_icon".into(), Value::Byte(1)),
        ]));
        let effect = Value::Compound(HashMap::from([
            ("type".into(), Value::String("apply_effects".into())),
            ("probability".into(), Value::Float(0.3)),
            ("effects".into(), Value::List(vec![nausea])),
        ]));
        assert_eq!(
            consumable.get("on_consume_effects"),
            Some(&Value::List(vec![effect]))
        );
        assert_eq!(
            components.get("minecraft:max_stack_size"),
            Some(&Value::Int(16))
        );
        Ok(())
    }
}
