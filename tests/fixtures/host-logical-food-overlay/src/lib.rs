//! Neutral paper-carried food for a future client overlay comparison.
use std::collections::HashMap;

use fastnbt::{Value, nbt};
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    items::{self, Item},
    stacks::{self, StacksExtension},
};

const SNACK: &str = "abi_food_overlay:snack";
const LOOKALIKE: &str = "abi_food_overlay:lookalike";
const PAPER: &str = "minecraft:paper";
const APPLE: &str = "minecraft:apple";

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        items::require()?;
        items::require_defaults()?;
        stacks::require_inspection()?;
        stacks::require()?.require_extension(StacksExtension::Component)
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let defaults = fastnbt::to_bytes(&nbt!({
            "id": PAPER,
            "count": 1i32,
            "components": {
                "minecraft:food": {
                    "nutrition": 5i32,
                    "saturation": 2.0f32,
                    "can_always_eat": 0i8,
                },
                "minecraft:consumable": {
                    "consume_seconds": 1.6f32,
                    "animation": "eat",
                    "sound": "minecraft:entity.generic.eat",
                    "has_consume_particles": 1i8,
                },
            },
        }))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        items::require_defaults()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_item(reg, &item(SNACK, "Overlay Snack"), &defaults)?;
        items::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_item(reg, &item(LOOKALIKE, "Overlay Lookalike"))?;
        reg.add_command(
            "abi_food_overlay_profiles",
            "Check neutral fixture and stock food",
            0,
        )
    }

    fn command(&self, _tag: u64, _command: Command<'_>) -> i32 {
        i32::from(profiles())
    }
}

const fn item(id: &'static str, name: &'static str) -> Item<'static> {
    Item {
        id,
        display_name: name,
        carrier: PAPER,
        model: "minecraft:item/apple",
    }
}

fn image(id: &str) -> Vec<u8> {
    fastnbt::to_bytes(&nbt!({"id": id, "count": 1i32})).expect("fixture NBT")
}

fn neutral_consumable(bytes: &[u8]) -> bool {
    let Ok(mut wrapper) = fastnbt::from_bytes::<HashMap<String, Value>>(bytes) else {
        return false;
    };
    let Some(Value::Compound(fields)) = wrapper.remove("value") else {
        return false;
    };
    let no_effects = match fields.get("on_consume_effects") {
        None => true,
        Some(Value::List(effects)) => effects.is_empty(),
        _ => false,
    };
    no_effects
        && matches!(fields.get("consume_seconds"), Some(Value::Float(v)) if (*v - 1.6).abs() < 0.0001)
        && matches!(fields.get("animation"), Some(Value::String(v)) if v == "eat")
}

fn profiles() -> bool {
    let stacks = stacks::require().expect("required stacks");
    let inspection = stacks::require_inspection().expect("required inspection");
    let [snack, lookalike, paper, apple] = [SNACK, LOOKALIKE, PAPER, APPLE].map(image);
    if [&snack, &lookalike, &paper, &apple]
        .iter()
        .any(|raw| stacks.info(raw).is_none())
    {
        moddedmc_api::info("abi food overlay profile check failed: unreadable stack");
        return false;
    }
    let food = |raw: &[u8]| {
        inspection
            .food(raw)
            .map(|value| (value.nutrition, value.saturation, value.always_edible))
    };
    let snack_food = food(&snack);
    let lookalike_food = food(&lookalike);
    let paper_food = food(&paper);
    let apple_food = food(&apple);
    let neutral = stacks
        .component(&snack, "minecraft:consumable")
        .is_some_and(|bytes| neutral_consumable(&bytes));
    let nonfoods = lookalike_food.is_none()
        && paper_food.is_none()
        && stacks
            .component(&lookalike, "minecraft:consumable")
            .is_none()
        && stacks.component(&paper, "minecraft:consumable").is_none();
    let passed = snack_food == Some((5, 2.0, false))
        && neutral
        && nonfoods
        && apple_food.is_some_and(|(nutrition, saturation, always)| {
            nutrition == 4 && (saturation - 2.4).abs() < 0.0001 && !always
        });
    moddedmc_api::info(&format!(
        "abi food overlay profiles passed={passed} snack={snack_food:?} lookalike={lookalike_food:?} paper={paper_food:?} apple={apple_food:?} neutral={neutral}"
    ));
    passed
}

moddedmc_api::export_mod!(Fixture, id = "abi_food_overlay");
