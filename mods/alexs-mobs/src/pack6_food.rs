//! Ordinary edible items from AMItemRegistry in release 1.22.9.
use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    items::{self, Item},
};
use std::collections::HashMap;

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
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
