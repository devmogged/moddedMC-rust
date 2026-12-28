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

// ModItems and ModPotions in the 1.0.0c release.
const FOODS: &[Food] = &[
    Food {
        name: "raw_atroxiia_flesh",
        display: "Raw Atroxiia Flesh",
        carrier: "minecraft:beef",
        nutrition: 3,
        saturation_modifier: 0.3,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "cooked_atroxiia_flesh",
        display: "Cooked Atroxiia Flesh",
        carrier: "minecraft:cooked_beef",
        nutrition: 8,
        saturation_modifier: 0.8,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "raw_cindervane_meat",
        display: "Raw Cindervane Meat",
        carrier: "minecraft:beef",
        nutrition: 2,
        saturation_modifier: 0.3,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "cooked_cindervane_meat",
        display: "Cooked Cindervane Meat",
        carrier: "minecraft:cooked_beef",
        nutrition: 6,
        saturation_modifier: 0.6,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "raw_hakuguma_meat",
        display: "Raw Hakuguma Meat",
        carrier: "minecraft:beef",
        nutrition: 3,
        saturation_modifier: 0.3,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "cooked_hakuguma_meat",
        display: "Cooked Hakuguma Meat",
        carrier: "minecraft:cooked_beef",
        nutrition: 8,
        saturation_modifier: 0.9,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "raw_ignivorus_meat",
        display: "Raw Ignivorus Meat",
        carrier: "minecraft:beef",
        nutrition: 4,
        saturation_modifier: 0.3,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "cooked_ignivorus_meat",
        display: "Cooked Ignivorus Meat",
        carrier: "minecraft:cooked_beef",
        nutrition: 10,
        saturation_modifier: 0.9,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "raw_nulljaw_meat",
        display: "Raw Nulljaw Meat",
        carrier: "minecraft:beef",
        nutrition: 2,
        saturation_modifier: 0.2,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "cooked_nulljaw_meat",
        display: "Cooked Nulljaw Meat",
        carrier: "minecraft:cooked_beef",
        nutrition: 5,
        saturation_modifier: 0.6,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "raw_raevyx_meat",
        display: "Raw Raevyx Meat",
        carrier: "minecraft:beef",
        nutrition: 3,
        saturation_modifier: 0.3,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "cooked_raevyx_meat",
        display: "Cooked Raevyx Meat",
        carrier: "minecraft:cooked_beef",
        nutrition: 8,
        saturation_modifier: 0.8,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "raw_stegonaut_meat",
        display: "Raw Stegonaut Meat",
        carrier: "minecraft:beef",
        nutrition: 3,
        saturation_modifier: 0.3,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "cooked_stegonaut_meat",
        display: "Cooked Stegonaut Meat",
        carrier: "minecraft:cooked_beef",
        nutrition: 8,
        saturation_modifier: 0.8,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "raw_varasuchus_ribs",
        display: "Raw Varasuchus Ribs",
        carrier: "minecraft:beef",
        nutrition: 4,
        saturation_modifier: 0.3,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "cooked_varasuchus_ribs",
        display: "Cooked Varasuchus Ribs",
        carrier: "minecraft:cooked_beef",
        nutrition: 9,
        saturation_modifier: 0.8,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "raw_volitans_meat",
        display: "Raw Volitans Meat",
        carrier: "minecraft:beef",
        nutrition: 3,
        saturation_modifier: 0.3,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "cooked_volitans_meat",
        display: "Cooked Volitans Meat",
        carrier: "minecraft:cooked_beef",
        nutrition: 7,
        saturation_modifier: 0.7,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "raw_sylvestria_meat",
        display: "Raw Sylvestria Meat",
        carrier: "minecraft:beef",
        nutrition: 3,
        saturation_modifier: 0.3,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "cooked_sylvestria_meat",
        display: "Cooked Sylvestria Meat",
        carrier: "minecraft:cooked_beef",
        nutrition: 7,
        saturation_modifier: 0.7,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
    Food {
        name: "raw_pagif",
        display: "Raw Pagif",
        carrier: "minecraft:cod",
        nutrition: 3,
        saturation_modifier: 0.2,
        max_stack_size: 64,
        player_edible: true,
        effects: &[Effect("minecraft:poison", 200, 0)],
    },
    Food {
        name: "cooked_pagif",
        display: "Cooked Pagif",
        carrier: "minecraft:cooked_cod",
        nutrition: 10,
        saturation_modifier: 0.8,
        max_stack_size: 64,
        player_edible: true,
        effects: &[],
    },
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
        // Every entry in this table is a verified 0.9.88 FixedPotionItem. Other items retain normal stack-selected potion contents.
        if let Ok(policy) = moddedmc_api::items::require_fixed_potion_finish() {
            policy.register(registry, &format!("saintsdragons:{}", potion.name))?;
        }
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

#[test]
fn release_meat_and_pagif_defaults() {
    let find = |name: &str| FOODS.iter().find(|f| f.name == name).unwrap();
    for (id, nutrition, saturation) in [
        ("raw_sylvestria_meat", 3, 1.8_f32),
        ("cooked_sylvestria_meat", 7, 9.8),
        ("raw_pagif", 3, 1.2),
        ("cooked_pagif", 10, 16.0),
        ("cooked_ignivorus_meat", 10, 18.0),
        ("cooked_varasuchus_ribs", 9, 14.4),
    ] {
        let food = find(id);
        let (_, Value::Compound(components)) = food_defaults(food) else {
            panic!()
        };
        let Value::Compound(values) = &components["minecraft:food"] else {
            panic!()
        };
        assert_eq!(values["nutrition"], Value::Int(nutrition));
        let Value::Float(actual) = &values["saturation"] else {
            panic!()
        };
        assert!((*actual - saturation).abs() < 0.0001);
        assert_eq!(components["minecraft:max_stack_size"], Value::Int(64));
        assert!(components.contains_key("minecraft:consumable"));
    }
    assert!(matches!(
        find("raw_pagif").effects,
        [Effect("minecraft:poison", 200, 0)]
    ));
    assert!(find("cooked_pagif").effects.is_empty());
    assert!(!find("hearty_dragon_meal").player_edible);
}
