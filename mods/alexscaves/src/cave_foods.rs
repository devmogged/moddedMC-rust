use fastnbt::{Value, nbt};
use moddedmc_api::{RegistrationError, Registry, items};

use crate::{
    cave_gear::melee_modifier,
    release_drink_timing::HOT_CHOCOLATE,
    static_materials::{consume_effect, register_item},
};

struct Food {
    path: &'static str,
    name: &'static str,
    nutrition: i32,
    saturation: f32,
    stack: i32,
    remainder: &'static str,
}

const FOODS: &[Food] = &[
    Food {
        path: "purple_soda_bottle",
        name: "Purple Soda Bottle",
        nutrition: 2,
        saturation: 0.1,
        stack: 16,
        remainder: "minecraft:glass_bottle",
    },
    Food {
        path: "hot_chocolate_bottle",
        name: "Hot Chocolate Bottle",
        nutrition: 4,
        saturation: 0.25,
        stack: 16,
        remainder: "minecraft:glass_bottle",
    },
    Food {
        path: "sundae",
        name: "Sundae",
        nutrition: 12,
        saturation: 0.35,
        stack: 1,
        remainder: "minecraft:bowl",
    },
    Food {
        path: "darkened_apple",
        name: "Darkened Apple",
        nutrition: 4,
        saturation: 0.35,
        stack: 64,
        remainder: "",
    },
    Food {
        path: "sharpened_candy_cane",
        name: "Sharpened Candy Cane",
        nutrition: 2,
        saturation: 0.1,
        stack: 64,
        remainder: "",
    },
    Food {
        path: "jelly_bean",
        name: "Jelly Bean",
        nutrition: 1,
        saturation: 0.05,
        stack: 16,
        remainder: "",
    },
    Food {
        path: "alex_meal",
        name: "Alex Meal",
        nutrition: 40,
        saturation: 5.0,
        stack: 1,
        remainder: "",
    },
    Food {
        path: "stinky_fish",
        name: "Stinky Fish",
        nutrition: 1,
        saturation: 0.1,
        stack: 64,
        remainder: "",
    },
];

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    let rest_reset =
        items::require_rest_reset_finish().map_err(|_| RegistrationError::InvalidDefinition)?;
    for food in FOODS {
        let (ticks, animation) = match food.path {
            "hot_chocolate_bottle" => HOT_CHOCOLATE,
            "purple_soda_bottle" => (32, "drink"),
            _ => (32, "eat"),
        };
        let drink = animation == "drink";
        // DrinkableBottledItem's released explicit use starts even at full hunger.
        let always = matches!(food.path, "hot_chocolate_bottle" | "darkened_apple");
        let effects = if food.path == "alex_meal" {
            vec![
                consume_effect("minecraft:nausea", 200, 1.0),
                consume_effect("minecraft:bad_omen", 48_000, 1.0),
            ]
        } else {
            Vec::new()
        };
        let Value::Compound(mut components) = nbt!({
            "minecraft:max_stack_size": food.stack,
            "minecraft:food": {
                "nutrition": food.nutrition,
                "saturation": 2.0 * food.nutrition as f32 * food.saturation,
                "can_always_eat": i8::from(always),
            },
            "minecraft:consumable": {
                "animation": animation,
                "sound": if drink { "minecraft:entity.generic.drink" } else { "minecraft:entity.generic.eat" },
                "consume_seconds": f32::from(ticks) / 20.0,
                "has_consume_particles": i8::from(!drink),
                "on_consume_effects": effects,
            },
        }) else {
            return Err(RegistrationError::InvalidDefinition);
        };
        if !food.remainder.is_empty() {
            components.insert(
                "minecraft:use_remainder".to_owned(),
                nbt!({"id": food.remainder, "count": 1i32}),
            );
        }
        if food.path == "stinky_fish" {
            components.insert(
                "minecraft:rarity".to_owned(),
                Value::String("rare".to_owned()),
            );
        }
        let color = match food.path {
            "darkened_apple" => "dark_red",
            "sundae" => "#ff8acd",
            _ => "",
        };
        if !color.is_empty() {
            components.insert(
                "minecraft:custom_name".to_owned(),
                nbt!({"text": food.name, "color": color, "italic": 0i8}),
            );
        }
        if food.path == "sharpened_candy_cane" {
            let id = "alexscaves:sharpened_candy_cane";
            components.insert(
                "minecraft:attribute_modifiers".to_owned(),
                Value::List(vec![
                    melee_modifier(id, "attack_damage", 3.0),
                    melee_modifier(id, "attack_speed", 4.0),
                ]),
            );
        }
        register_item(
            defaults,
            registry,
            food.path,
            food.name,
            Value::Compound(components),
        )?;
        if food.path == "hot_chocolate_bottle" {
            rest_reset.register(registry, "alexscaves:hot_chocolate_bottle")?;
        }
    }
    Ok(())
}
