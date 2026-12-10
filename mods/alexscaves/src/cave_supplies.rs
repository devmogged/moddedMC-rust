use fastnbt::{Value, nbt};
use moddedmc_api::{RegistrationError, Registry, items};

use crate::static_materials::{consume_effect, register_item};

struct Food {
    path: &'static str,
    name: &'static str,
    nutrition: i32,
    saturation_modifier: f32,
    duration: f32,
    always: bool,
}

const FOODS: [Food; 8] = [
    Food {
        path: "radgill",
        name: "Radgill",
        nutrition: 2,
        saturation_modifier: 0.2,
        duration: 1.6,
        always: false,
    },
    Food {
        path: "cooked_radgill",
        name: "Cooked Radgill",
        nutrition: 5,
        saturation_modifier: 0.3,
        duration: 1.6,
        always: false,
    },
    Food {
        path: "spelunkie",
        name: "Spelunkie",
        nutrition: 2,
        saturation_modifier: 0.1,
        duration: 0.8,
        always: false,
    },
    Food {
        path: "slam",
        name: "Slam",
        nutrition: 4,
        saturation_modifier: 0.5,
        duration: 1.6,
        always: false,
    },
    Food {
        path: "green_soylent",
        name: "Green Soylent",
        nutrition: 3,
        saturation_modifier: 0.35,
        duration: 1.6,
        always: true,
    },
    Food {
        path: "serene_salad",
        name: "Serene Salad",
        nutrition: 5,
        saturation_modifier: 0.35,
        duration: 1.6,
        always: false,
    },
    Food {
        path: "seething_stew",
        name: "Seething Stew",
        nutrition: 6,
        saturation_modifier: 0.6,
        duration: 1.6,
        always: false,
    },
    Food {
        path: "primordial_soup",
        name: "Primordial Soup",
        nutrition: 6,
        saturation_modifier: 0.6,
        duration: 1.6,
        always: false,
    },
];

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (path, name) in [
        ("guano", "Guano"),
        ("cinder_brick", "Cinder Brick"),
        ("vanilla_ice_cream_scoop", "Vanilla Ice Cream Scoop"),
        ("chocolate_ice_cream_scoop", "Chocolate Ice Cream Scoop"),
        ("sweetberry_ice_cream_scoop", "Sweetberry Ice Cream Scoop"),
    ] {
        register_item(defaults, registry, path, name, nbt!({}))?;
    }
    for (path, name, color) in [
        ("pure_darkness", "Pure Darkness", "dark_red"),
        ("sweet_tooth", "Sweet Tooth", "#ff8acd"),
    ] {
        register_item(
            defaults,
            registry,
            path,
            name,
            nbt!({
                "minecraft:custom_name": {"text": name, "italic": 0i8, "color": color},
            }),
        )?;
    }
    for food in FOODS {
        let drink = food.path == "green_soylent";
        let effects = match food.path {
            "slam" => vec![consume_effect("minecraft:strength", 400, 1.0)],
            "primordial_soup" => vec![consume_effect("minecraft:haste", 800, 1.0)],
            _ => Vec::new(),
        };
        let mut values = nbt!({
            "minecraft:food": {
                "nutrition": food.nutrition,
                "saturation": food.nutrition as f32 * food.saturation_modifier * 2.0,
                "can_always_eat": i8::from(food.always),
            },
            "minecraft:consumable": {
                "animation": if drink { "drink" } else { "eat" },
                "sound": if drink { "minecraft:entity.generic.drink" } else { "minecraft:entity.generic.eat" },
                "consume_seconds": food.duration,
                "has_consume_particles": i8::from(!drink),
                "on_consume_effects": effects,
            },
        });
        if matches!(
            food.path,
            "serene_salad" | "seething_stew" | "primordial_soup"
        ) && let Value::Compound(components) = &mut values
        {
            components.insert("minecraft:max_stack_size".to_owned(), Value::Int(1));
            components.insert(
                "minecraft:use_remainder".to_owned(),
                nbt!({"id": "minecraft:bowl", "count": 1i32}),
            );
        }
        register_item(defaults, registry, food.path, food.name, values)?;
    }
    Ok(())
}
