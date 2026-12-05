use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    items::{Item, ItemDefaults},
};

use crate::worldroot::compound;

struct Food {
    name: &'static str,
    display: &'static str,
    carrier: &'static str,
    nutrition: i32,
    saturation_modifier: f32,
    max_stack_size: i32,
    player_edible: bool,
    effects: &'static [Effect],
}

struct Potion {
    name: &'static str,
    display: &'static str,
    effects: &'static [Effect],
}

struct Effect(&'static str, i32, i32);

// ModItems and ModPotions in the 0.9.88 release.
const FOODS: &[Food] = &[
    Food {
        name: "raw_moop",
        display: "Raw Moop",
        carrier: "minecraft:cod",
        nutrition: 2,
        saturation_modifier: 0.1,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "cooked_moop",
        display: "Cooked Moop",
        carrier: "minecraft:cooked_cod",
        nutrition: 5,
        saturation_modifier: 0.6,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "raw_mossback",
        display: "Raw Mossback",
        carrier: "minecraft:rabbit",
        nutrition: 4,
        saturation_modifier: 0.3,
        max_stack_size: 64,
        player_edible: true,
        effects: &[
            Effect("minecraft:poison", 200, 0),
            Effect("minecraft:nausea", 200, 0),
            Effect("minecraft:blindness", 200, 0),
        ],
    },
    Food {
        name: "cooked_mossback",
        display: "Cooked Mossback",
        carrier: "minecraft:cooked_rabbit",
        nutrition: 8,
        saturation_modifier: 0.5,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "hearty_dragon_meal",
        display: "Hearty Dragon Meal",
        carrier: "minecraft:cooked_chicken",
        nutrition: 10,
        saturation_modifier: 1.2,
        max_stack_size: 16,
        player_edible: false,
        effects: &[],
    },
];

const POTIONS: &[Potion] = &[
    Potion {
        name: "potion_of_tideguard",
        display: "Potion of Tideguard",
        effects: &[
            Effect("minecraft:water_breathing", 1200, 0),
            Effect("minecraft:dolphins_grace", 1200, 0),
        ],
    },
    Potion {
        name: "potion_of_searing",
        display: "Potion of Searing",
        effects: &[
            Effect("minecraft:strength", 9600, 2),
            Effect("minecraft:fire_resistance", 9600, 0),
        ],
    },
];

pub fn names() -> impl Iterator<Item = (&'static str, &'static str)> {
    FOODS
        .iter()
        .map(|food| (food.name, food.display))
        .chain(POTIONS.iter().map(|potion| (potion.name, potion.display)))
}

fn effects(values: &[Effect]) -> Value {
    Value::List(
        values
            .iter()
            .map(|&Effect(id, duration, amplifier)| {
                compound([
                    ("id", Value::String(id.into())),
                    ("duration", Value::Int(duration)),
                    ("amplifier", Value::Int(amplifier)),
                    ("ambient", Value::Byte(0)),
                    ("show_particles", Value::Byte(1)),
                    ("show_icon", Value::Byte(1)),
                ])
            })
            .collect(),
    )
}

fn food_defaults(food: &Food) -> (&str, Value) {
    let mut components = std::collections::HashMap::from([
        (
            "minecraft:max_stack_size".to_owned(),
            Value::Int(food.max_stack_size),
        ),
        (
            "minecraft:food".to_owned(),
            compound([
                ("nutrition", Value::Int(food.nutrition)),
                (
                    "saturation",
                    Value::Float(food.nutrition as f32 * food.saturation_modifier * 2.0),
                ),
            ]),
        ),
    ]);
    // HeartyDragonMealItem.use always fails in 0.9.88. Keep its food
    // metadata, but avoid inheriting a vanilla consumable from the carrier.
    let carrier = if food.player_edible {
        let consumable_effects = if food.effects.is_empty() {
            Vec::new()
        } else {
            vec![compound([
                ("type", Value::String("apply_effects".into())),
                ("probability", Value::Float(1.0)),
                ("effects", effects(food.effects)),
            ])]
        };
        components.insert(
            "minecraft:consumable".into(),
            compound([
                ("consume_seconds", Value::Float(1.6)),
                ("animation", Value::String("eat".into())),
                ("has_consume_particles", Value::Byte(1)),
                ("on_consume_effects", Value::List(consumable_effects)),
            ]),
        );
        food.carrier
    } else {
        "minecraft:paper"
    };
    (carrier, Value::Compound(components))
}

fn potion_defaults(potion: &Potion) -> Value {
    compound([
        ("minecraft:max_stack_size", Value::Int(1)),
        (
            "minecraft:consumable",
            compound([
                ("consume_seconds", Value::Float(1.6)),
                ("animation", Value::String("drink".into())),
                ("has_consume_particles", Value::Byte(0)),
                (
                    "sound",
                    Value::String("minecraft:entity.generic.drink".into()),
                ),
            ]),
        ),
        (
            "minecraft:potion_contents",
            compound([("custom_effects", effects(potion.effects))]),
        ),
    ])
}

pub fn register(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for food in FOODS {
        let (carrier, components) = food_defaults(food);
        add(
            defaults,
            registry,
            food.name,
            food.display,
            carrier,
            food.carrier,
            components,
        )?;
    }
    for potion in POTIONS {
        // FixedPotionItem in 0.9.88 consumes the item without leaving a bottle.
        add(
            defaults,
            registry,
            potion.name,
            potion.display,
            "minecraft:paper",
            "minecraft:potion",
            potion_defaults(potion),
        )?;
    }
    Ok(())
}

fn add(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
    name: &str,
    display_name: &str,
    carrier: &str,
    fallback: &str,
    components: Value,
) -> Result<(), RegistrationError> {
    let model = if cfg!(feature = "original-assets") {
        format!("saintsdragons:item/{name}")
    } else {
        format!(
            "minecraft:item/{}",
            fallback.trim_start_matches("minecraft:")
        )
    };
    let stack = fastnbt::to_bytes(&compound([
        ("id", Value::String(carrier.into())),
        ("components", components),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults.add_item(
        registry,
        &Item {
            id: &format!("saintsdragons:{name}"),
            display_name,
            carrier,
            model: &model,
        },
        &stack,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_potions_drink_without_food_particles_or_a_bottle() {
        for potion in POTIONS {
            let Value::Compound(components) = potion_defaults(potion) else {
                panic!("expected potion components");
            };
            assert_eq!(components["minecraft:max_stack_size"], Value::Int(1));
            assert!(!components.contains_key("minecraft:use_remainder"));
            let Value::Compound(consumable) = &components["minecraft:consumable"] else {
                panic!("expected consumable");
            };
            assert_eq!(consumable["animation"], Value::String("drink".into()));
            assert_eq!(consumable["has_consume_particles"], Value::Byte(0));
            assert_eq!(consumable["consume_seconds"], Value::Float(1.6));
            assert_eq!(
                components["minecraft:potion_contents"],
                compound([("custom_effects", effects(potion.effects))])
            );
        }
    }

    #[test]
    fn released_food_tags_include_all_eight_dragon_diets_and_raw_moop() {
        let diets: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/saintsdragons/tags/item/dragon_foods.json"
        ))
        .unwrap();
        assert_eq!(
            diets["values"],
            serde_json::json!([
                "#saintsdragons:foods/atroxiia",
                "#saintsdragons:foods/cindervane",
                "#saintsdragons:foods/ignivorus",
                "#saintsdragons:foods/nulljaw",
                "#saintsdragons:foods/raevyx",
                "#saintsdragons:foods/stegonaut",
                "#saintsdragons:foods/varasuchus",
                "#saintsdragons:foods/volitans"
            ])
        );
        let fish: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/minecraft/tags/item/fishes.json"
        ))
        .unwrap();
        assert_eq!(
            fish["values"],
            serde_json::json!(["saintsdragons:raw_moop"])
        );
    }

    #[test]
    fn hearty_meal_is_dragon_food_not_a_player_consumable() {
        for food in FOODS {
            let (carrier, Value::Compound(components)) = food_defaults(food) else {
                panic!("expected item components");
            };
            if food.name == "hearty_dragon_meal" {
                assert_eq!(carrier, "minecraft:paper");
                assert_eq!(components["minecraft:max_stack_size"], Value::Int(16));
                assert!(components.contains_key("minecraft:food"));
                assert!(!components.contains_key("minecraft:consumable"));
            } else {
                assert_eq!(carrier, food.carrier);
                assert!(components.contains_key("minecraft:consumable"));
            }
        }
    }
}
