use crate::release_item_stack_limits::native_stack_limit;
use fastnbt::{Value, nbt};
use moddedmc_api::{
    RegistrationError, Registry,
    items::{self, Item, ItemDefaults, Items},
};

const PAPER: &str = "minecraft:paper";

// ACItemRegistry and ACFoods in the 2.0.2 source.
const MATERIALS: &[(&str, &str)] = &[
    ("telecore", "Telecore"),
    ("notor_gizmo", "Notor Gizmo"),
    ("heavyweight", "Heavyweight"),
    ("ferrouslime_ball", "Ferrouslimeball"),
    ("pewen_sap", "Pewen Sap"),
    ("amber_curiosity", "Amber Curiosity"),
    ("tough_hide", "Tough Hide"),
    ("sulfur_dust", "Sulfur Dust"),
    ("polymer_plate", "Polymer Plate"),
    ("bioluminesscence", "Bioluminesscence"),
    ("sea_glass_shards", "Sea Glass Shards"),
    ("dark_tatters", "Dark Tatters"),
    ("corrodent_teeth", "Corrodent Teeth"),
    ("shadow_silk", "Shadow Silk"),
    ("marine_snow", "Marine Snow"),
    ("moth_dust", "Moth Dust"),
    ("fertilizer", "Fertilizer"),
    ("occult_gem", "Occult Gem"),
];

struct Food {
    path: &'static str,
    name: &'static str,
    nutrition: i32,
    saturation_modifier: f32,
    fast: bool,
    hunger_chance: f32,
}

const FOODS: &[Food] = &[
    Food {
        path: "trilocaris_tail",
        name: "Raw Trilocaris Tail",
        nutrition: 2,
        saturation_modifier: 0.3,
        fast: false,
        hunger_chance: 0.0,
    },
    Food {
        path: "cooked_trilocaris_tail",
        name: "Cooked Trilocaris Tail",
        nutrition: 5,
        saturation_modifier: 0.5,
        fast: false,
        hunger_chance: 0.0,
    },
    Food {
        path: "pine_nuts",
        name: "Pine Nuts",
        nutrition: 2,
        saturation_modifier: 0.175,
        fast: false,
        hunger_chance: 0.0,
    },
    Food {
        path: "dinosaur_nugget",
        name: "Dinosaur Nugget",
        nutrition: 3,
        saturation_modifier: 0.3,
        fast: true,
        hunger_chance: 0.0,
    },
    Food {
        path: "lanternfish",
        name: "Lanternfish",
        nutrition: 1,
        saturation_modifier: 0.175,
        fast: true,
        hunger_chance: 0.0,
    },
    Food {
        path: "cooked_lanternfish",
        name: "Cooked Lanternfish",
        nutrition: 2,
        saturation_modifier: 0.3,
        fast: true,
        hunger_chance: 0.0,
    },
    Food {
        path: "tripodfish",
        name: "Tripodfish",
        nutrition: 2,
        saturation_modifier: 0.2,
        fast: false,
        hunger_chance: 0.0,
    },
    Food {
        path: "cooked_tripodfish",
        name: "Cooked Tripodfish",
        nutrition: 5,
        saturation_modifier: 0.34,
        fast: false,
        hunger_chance: 0.0,
    },
    Food {
        path: "sea_pig",
        name: "Sea Pig",
        nutrition: 1,
        saturation_modifier: 0.2,
        fast: false,
        hunger_chance: 0.7,
    },
    Food {
        path: "cooked_mussel",
        name: "Cooked Mussel",
        nutrition: 4,
        saturation_modifier: 0.3,
        fast: true,
        hunger_chance: 0.0,
    },
    Food {
        path: "deep_sea_sushi_roll",
        name: "Deep Sea Sushi Roll",
        nutrition: 7,
        saturation_modifier: 0.4,
        fast: false,
        hunger_chance: 0.0,
    },
    Food {
        path: "vesper_wing",
        name: "Vesper Wing",
        nutrition: 3,
        saturation_modifier: 0.2,
        fast: false,
        hunger_chance: 1.0,
    },
];

pub(crate) fn register(items: Items, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for &(path, name) in MATERIALS {
        items.add_item(
            registry,
            &Item {
                id: &format!("alexscaves:{path}"),
                display_name: name,
                carrier: PAPER,
                model: &format!("alexscaves:item/{path}"),
            },
        )?;
    }
    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for food in FOODS {
        let seconds = if food.fast { 0.8f32 } else { 1.6f32 };
        let effects = if food.hunger_chance > 0.0 {
            vec![consume_effect("minecraft:hunger", 1200, food.hunger_chance)]
        } else {
            Vec::new()
        };
        let nutrition = food.nutrition;
        let saturation = nutrition as f32 * food.saturation_modifier * 2.0;
        let components = nbt!({
            "minecraft:food": {"nutrition": nutrition, "saturation": saturation},
            "minecraft:consumable": {
                "animation": "eat",
                "consume_seconds": seconds,
                "has_consume_particles": 1i8,
                "on_consume_effects": effects,
            },
        });
        register_item(defaults, registry, food.path, food.name, components)?;
    }

    register_item(
        defaults,
        registry,
        "vesper_stew",
        "Vesper Stew",
        nbt!({
            "minecraft:max_stack_size": 1i32,
            "minecraft:food": {"nutrition": 5i32, "saturation": 3.0f32, "can_always_eat": 1i8},
            "minecraft:consumable": {
                "animation": "eat",
                "consume_seconds": 1.6f32,
                "has_consume_particles": 1i8,
                "on_consume_effects": [consume_effect("minecraft:night_vision", 2400, 1.0)],
            },
            "minecraft:use_remainder": {"id": "minecraft:bowl", "count": 1i32},
        }),
    )?;

    for (path, name, components) in [
        ("heavy_bone", "Heavy Bone", nbt!({})),
        (
            "dinosaur_train",
            "Dinosaur Train",
            nbt!({"minecraft:rarity": "uncommon"}),
        ),
        (
            "game_controller",
            "Game Controller",
            nbt!({"minecraft:rarity": "rare"}),
        ),
        (
            "immortal_embryo",
            "Immortal Embryo",
            nbt!({"minecraft:rarity": "epic"}),
        ),
        (
            "ominous_catalyst",
            "Ominous Catalyst",
            nbt!({"minecraft:rarity": "uncommon"}),
        ),
    ] {
        register_item(defaults, registry, path, name, components)?;
    }
    Ok(())
}

pub(crate) fn consume_effect(id: &str, duration: i32, probability: f32) -> Value {
    nbt!({
        "type": "apply_effects",
        "probability": probability,
        "effects": [{
            "id": id,
            "duration": duration,
            "amplifier": 0i32,
            "ambient": 0i8,
            "show_particles": 1i8,
            "show_icon": 1i8,
        }],
    })
}

pub(crate) fn released_fire_component(id: &str) -> Option<(&'static str, Value)> {
    crate::release_tool_properties::FIRE_RESISTANT
        .binary_search(&id)
        .is_ok()
        .then(|| {
            (
                "minecraft:damage_resistant",
                nbt!({"types": "#minecraft:is_fire"}),
            )
        })
}

fn apply_released_stack_limit(id: &str, components: &mut Value) -> Result<(), RegistrationError> {
    if let Some(limit) = native_stack_limit(id) {
        let Value::Compound(parts) = components else {
            return Err(RegistrationError::InvalidDefinition);
        };
        parts.insert("minecraft:max_stack_size".into(), Value::Int(limit));
    }
    Ok(())
}

pub(crate) fn register_item(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
    path: &str,
    name: &str,
    mut components: Value,
) -> Result<(), RegistrationError> {
    let id = format!("alexscaves:{path}");
    apply_released_stack_limit(&id, &mut components)?;
    if let Some((key, value)) = released_fire_component(&id) {
        let Value::Compound(parts) = &mut components else {
            return Err(RegistrationError::InvalidDefinition);
        };
        parts.insert(key.into(), value);
    }
    let stack = fastnbt::to_bytes(&nbt!({
        "id": PAPER,
        "count": 1i32,
        "components": components,
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults
        .add_item(
            registry,
            &Item {
                id: &id,
                display_name: name,
                carrier: PAPER,
                model: &format!("alexscaves:item/{path}"),
            },
            &stack,
        )
        .inspect_err(|err| {
            moddedmc_api::error(&format!("Alex's Caves could not register {path}: {err:?}"))
        })
}

#[cfg(test)]
mod stack_limit_tests {
    use super::*;

    #[test]
    fn released_literal_stack_components_keep_the_existing_values() -> Result<(), RegistrationError>
    {
        let mut bone = nbt!({});
        apply_released_stack_limit("alexscaves:heavy_bone", &mut bone)?;
        assert_eq!(bone, nbt!({"minecraft:max_stack_size": 16i32}));
        let mut train = nbt!({"minecraft:rarity": "uncommon"});
        apply_released_stack_limit("alexscaves:dinosaur_train", &mut train)?;
        assert_eq!(
            train,
            nbt!({"minecraft:max_stack_size": 1i32, "minecraft:rarity": "uncommon"})
        );
        let mut other = nbt!({"minecraft:rarity": "rare"});
        apply_released_stack_limit("alexscaves:game_controller", &mut other)?;
        assert_eq!(other, nbt!({"minecraft:rarity": "rare"}));
        assert_eq!(native_stack_limit("minecraft:paper"), None);
        Ok(())
    }
}
