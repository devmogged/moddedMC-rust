//! Ordinary edible items from AMItemRegistry in release 1.22.9.
use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    effects::{self, EffectCategory, EffectInstance},
    entities::Entity,
    items::{self, Item},
};
use std::collections::HashMap;

const STEW: &str = "alexsmobs:mosquito_repellent_stew";
pub(super) const REPELLENT: &str = "alexsmobs:mosquito_repellent";

// Java's FoodProperties saturation modifier is multiplied by nutrition * 2
// when the food is consumed. The modern component stores that absolute value.
const FOODS: &[(&str, &str, &str, i32, f32)] = &[
    (
        "alexsmobs:lobster_tail",
        "Lobster Tail",
        "minecraft:item/cod",
        2,
        0.4,
    ),
    (
        "alexsmobs:cooked_lobster_tail",
        "Cooked Lobster Tail",
        "minecraft:item/cooked_cod",
        6,
        0.65,
    ),
    (
        "alexsmobs:moose_ribs",
        "Moose Ribs",
        "minecraft:item/beef",
        3,
        0.6,
    ),
    (
        "alexsmobs:cooked_moose_ribs",
        "Cooked Moose Ribs",
        "minecraft:item/cooked_beef",
        7,
        0.85,
    ),
    (
        "alexsmobs:shrimp_fried_rice",
        "Shrimp Fried Rice",
        "minecraft:item/mushroom_stew",
        12,
        1.0,
    ),
    (
        "alexsmobs:raw_catfish",
        "Raw Catfish",
        "minecraft:item/cod",
        2,
        0.3,
    ),
    (
        "alexsmobs:cooked_catfish",
        "Cooked Catfish",
        "minecraft:item/cooked_cod",
        5,
        0.5,
    ),
    (
        "alexsmobs:flying_fish",
        "Flying Fish",
        "minecraft:item/salmon",
        3,
        0.4,
    ),
];

fn food_stack(nutrition: i32, modifier: f32) -> HashMap<String, Value> {
    let food = Value::Compound(HashMap::from([
        ("nutrition".into(), Value::Int(nutrition)),
        (
            "saturation".into(),
            Value::Float(nutrition as f32 * modifier * 2.0),
        ),
    ]));
    let consumable = Value::Compound(HashMap::from([
        ("consume_seconds".into(), Value::Float(1.6)),
        ("animation".into(), Value::String("eat".into())),
        ("has_consume_particles".into(), Value::Byte(1)),
    ]));
    HashMap::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        (
            "components".into(),
            Value::Compound(HashMap::from([
                ("minecraft:food".into(), food),
                ("minecraft:consumable".into(), consumable),
            ])),
        ),
    ])
}

pub(super) fn on_consume_effect(id: &str, duration: i32, probability: f32) -> Value {
    let effect = Value::Compound(HashMap::from([
        ("id".into(), Value::String(id.into())),
        ("duration".into(), Value::Int(duration)),
        ("amplifier".into(), Value::Int(0)),
        ("ambient".into(), Value::Byte(0)),
        ("show_particles".into(), Value::Byte(1)),
        ("show_icon".into(), Value::Byte(1)),
    ]));
    Value::List(vec![Value::Compound(HashMap::from([
        ("type".into(), Value::String("apply_effects".into())),
        ("probability".into(), Value::Float(probability)),
        ("effects".into(), Value::List(vec![effect])),
    ]))])
}

fn stew_stack() -> HashMap<String, Value> {
    let mut stack = food_stack(4, 0.3);
    let Some(Value::Compound(components)) = stack.get_mut("components") else {
        unreachable!()
    };
    if let Some(Value::Compound(food)) = components.get_mut("minecraft:food") {
        food.insert("can_always_eat".into(), Value::Byte(1));
    }
    if let Some(Value::Compound(consumable)) = components.get_mut("minecraft:consumable") {
        consumable.insert(
            "on_consume_effects".into(),
            on_consume_effect(REPELLENT, 24000, 1.),
        );
    }
    components.insert("minecraft:max_stack_size".into(), Value::Int(1));
    components.insert(
        "minecraft:use_remainder".into(),
        Value::Compound(HashMap::from([
            ("id".into(), Value::String("minecraft:bowl".into())),
            ("count".into(), Value::Int(1)),
        ])),
    );
    stack
}

fn repellent_tick(_: World<'_>, _: Entity<'_>, _: EffectInstance) -> bool {
    true
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for &(id, display_name, model, nutrition, modifier) in FOODS {
        let bytes = fastnbt::to_bytes(&food_stack(nutrition, modifier))
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(
            reg,
            &Item {
                id,
                display_name,
                carrier: "minecraft:paper",
                model,
            },
            &bytes,
        )?;
    }
    effects::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register_custom_effect(
            reg,
            REPELLENT,
            EffectCategory::Beneficial,
            0xcc7e70,
            &[],
            repellent_tick,
        )?;
    defaults.add_item(
        reg,
        &Item {
            id: STEW,
            display_name: "Mosquito Repellent Stew",
            carrier: "minecraft:paper",
            model: "minecraft:item/mushroom_stew",
        },
        &fastnbt::to_bytes(&stew_stack()).map_err(|_| RegistrationError::InvalidDefinition)?,
    )
}

#[cfg(test)]
pub(super) fn assert_consume_effect(
    consumable: &super::MobNbt,
    id: &str,
    duration: i32,
    probability: f32,
) {
    let Value::List(groups) = &consumable["on_consume_effects"] else {
        panic!("on_consume_effects")
    };
    let [Value::Compound(group)] = groups.as_slice() else {
        panic!("apply effects group")
    };
    assert_eq!(group["type"], Value::String("apply_effects".into()));
    assert_eq!(group["probability"], Value::Float(probability));
    let Value::List(effects) = &group["effects"] else {
        panic!("effects")
    };
    assert_eq!(
        effects,
        &[Value::Compound(HashMap::from([
            ("id".into(), Value::String(id.into())),
            ("duration".into(), Value::Int(duration)),
            ("amplifier".into(), Value::Int(0)),
            ("ambient".into(), Value::Byte(0)),
            ("show_particles".into(), Value::Byte(1)),
            ("show_icon".into(), Value::Byte(1)),
        ]))]
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repellent_stew_can_be_eaten_when_full_and_returns_a_bowl() {
        let stack = stew_stack();
        let Value::Compound(c) = &stack["components"] else {
            panic!("components")
        };
        let Value::Compound(food) = &c["minecraft:food"] else {
            panic!("food")
        };
        assert_eq!(food["nutrition"], Value::Int(4));
        assert_eq!(food["can_always_eat"], Value::Byte(1));
        let Value::Float(saturation) = food["saturation"] else {
            panic!("saturation")
        };
        assert!((saturation - 2.4).abs() < 0.00001);
        assert_eq!(c["minecraft:max_stack_size"], Value::Int(1));
        let Value::Compound(remainder) = &c["minecraft:use_remainder"] else {
            panic!("remainder")
        };
        assert_eq!(remainder["id"], Value::String("minecraft:bowl".into()));
        let Value::Compound(consumable) = &c["minecraft:consumable"] else {
            panic!("consumable")
        };
        assert_consume_effect(consumable, "alexsmobs:mosquito_repellent", 24000, 1.);
        let recipe: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/recipe/mosquito_repellent_stew.json"
        ))
        .unwrap();
        assert_eq!(recipe["result"]["id"], STEW);
        assert_eq!(
            recipe["ingredients"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|i| i["item"] == "alexsmobs:triops_eggs")
                .count(),
            2
        );
    }

    #[test]
    fn food_components_preserve_source_nutrition_and_absolute_saturation() {
        let expected = [
            (2, 1.6),
            (6, 7.8),
            (3, 3.6),
            (7, 11.9),
            (12, 24.0),
            (2, 1.2),
            (5, 5.0),
            (3, 2.4),
        ];
        for ((_, _, _, nutrition, modifier), (hunger, saturation)) in FOODS.iter().zip(expected) {
            let stack = food_stack(*nutrition, *modifier);
            let Value::Compound(components) = &stack["components"] else {
                panic!("missing components")
            };
            let Value::Compound(food) = &components["minecraft:food"] else {
                panic!("missing food")
            };
            assert_eq!(food["nutrition"], Value::Int(hunger));
            let Value::Float(actual) = food["saturation"] else {
                panic!("missing saturation")
            };
            assert!((actual - saturation).abs() < 0.00001);
            assert!(components.contains_key("minecraft:consumable"));
        }
    }
}
