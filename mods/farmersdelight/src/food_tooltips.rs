//! Release tooltip policy, independent of the actual consumable effects.
use fastnbt::Value;

use crate::{animal_food, food_values::FoodProfile};

fn compound(fields: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Compound(
        fields
            .into_iter()
            .map(|(key, value)| (key.into(), value))
            .collect(),
    )
}

fn text(key: &str, color: &str) -> Value {
    compound([
        ("type", Value::String("text".into())),
        ("key", Value::String(key.into())),
        ("color", Value::String(color.into())),
    ])
}

fn effect(id: &str, duration: i32, amplifier: i32, indent: bool) -> Value {
    let id = match id {
        "minecraft:movement_speed" => "minecraft:speed",
        "minecraft:confusion" => "minecraft:nausea",
        id => id,
    };
    compound([
        ("type", Value::String("effect".into())),
        ("id", Value::String(id.into())),
        ("duration", Value::Int(duration)),
        ("amplifier", Value::Int(amplifier)),
        ("category", Value::String("beneficial".into())),
        ("indent", Value::Byte(i8::from(indent))),
    ])
}

fn marker(rows: Vec<Value>, attributes: bool) -> Value {
    compound([(
        "moddedmc:conditional_tooltip",
        compound([
            ("version", Value::Int(1)),
            ("namespace", Value::String("farmersdelight".into())),
            ("option", Value::String("enableFoodEffectTooltip".into())),
            ("rows", Value::List(rows)),
            ("attributes", Value::Byte(i8::from(attributes))),
        ]),
    )])
}

pub(super) fn drink(path: &str) -> Value {
    marker(
        vec![text(&format!("tooltip.farmersdelight.{path}"), "blue")],
        false,
    )
}

pub(super) fn pet(path: &str, effects: &[(&str, u8)]) -> Value {
    let mut rows = vec![text(
        &format!("tooltip.farmersdelight.{path}.when_feeding"),
        "gray",
    )];
    rows.extend(effects.iter().map(|&(id, amplifier)| {
        effect(id, animal_food::EFFECT_DURATION, i32::from(amplifier), true)
    }));
    marker(rows, false)
}

fn attach(components: &mut Value, data: Value) {
    if let Value::Compound(components) = components {
        components.insert("minecraft:custom_data".into(), data);
    }
}

pub(super) fn food(components: &mut Value, profile: &FoodProfile) {
    match profile.name.as_str() {
        "WHEAT_DOUGH" | "RAW_PASTA" | "CHICKEN_CUTS" | "NETHER_SALAD" => {}
        "DOG_FOOD" => attach(components, pet("dog_food", animal_food::DOG_EFFECTS)),
        _ => profile_effects(components, profile, true),
    }
}

pub(super) fn profile_effects(components: &mut Value, profile: &FoodProfile, attributes: bool) {
    if profile.effects.is_empty() {
        return;
    }
    let rows = profile
        .effects
        .iter()
        .map(|entry| {
            effect(
                &entry.id,
                entry.duration_ticks as i32,
                entry.amplifier as i32,
                false,
            )
        })
        .collect();
    attach(components, marker(rows, attributes));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn release_exclusions_and_visible_effects_are_separate_from_consumption() {
        for name in [
            "WHEAT_DOUGH",
            "RAW_PASTA",
            "CHICKEN_CUTS",
            "NETHER_SALAD",
            "COOKED_RICE",
            "DOG_FOOD",
        ] {
            let profile = crate::food_values::profile(name).expect("release profile");
            let mut components = Value::Compound(HashMap::new());
            food(&mut components, profile);
            let Value::Compound(components) = components else {
                unreachable!()
            };
            assert_eq!(
                components.contains_key("minecraft:custom_data"),
                matches!(name, "COOKED_RICE" | "DOG_FOOD"),
                "{name}",
            );
        }
    }
}
