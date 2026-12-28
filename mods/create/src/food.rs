use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    items::{self, Item, ItemDefaults},
};

use crate::release_drink_timing::BUILDERS_TEA;

static DEFAULTS: OnceLock<ItemDefaults> = OnceLock::new();

const FOODS: [(&str, &str, i32, f32); 5] = [
    ("bar_of_chocolate", "Bar of Chocolate", 6, 0.3),
    ("sweet_roll", "Sweet Roll", 6, 0.8),
    (
        "chocolate_glazed_berries",
        "Chocolate Glazed Berries",
        7,
        0.8,
    ),
    ("honeyed_apple", "Honeyed Apple", 8, 0.8),
    ("builders_tea", "Builder's Tea", 1, 0.6),
];

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = DEFAULTS.set(items::require_defaults()?);
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let defaults = DEFAULTS.get().ok_or(RegistrationError::InvalidDefinition)?;
    for (path, display_name, nutrition, modifier) in FOODS {
        let tea = path == "builders_tea";
        let (ticks, animation) = if tea { BUILDERS_TEA } else { (32, "eat") };
        let food = Value::Compound(HashMap::from([
            ("nutrition".into(), Value::Int(nutrition)),
            (
                "saturation".into(),
                Value::Float(nutrition as f32 * modifier * 2.0),
            ),
            ("can_always_eat".into(), Value::Byte(i8::from(tea))),
        ]));
        let mut use_data = HashMap::from([
            (
                "consume_seconds".into(),
                Value::Float(f32::from(ticks) / 20.0),
            ),
            ("animation".into(), Value::String(animation.into())),
            ("has_consume_particles".into(), Value::Byte(i8::from(!tea))),
        ]);
        let mut components = HashMap::from([("minecraft:food".into(), food)]);
        if tea {
            let haste = Value::Compound(HashMap::from([
                ("id".into(), Value::String("minecraft:haste".into())),
                ("duration".into(), Value::Int(3600)),
                ("amplifier".into(), Value::Int(0)),
                ("ambient".into(), Value::Byte(0)),
                ("show_particles".into(), Value::Byte(0)),
                ("show_icon".into(), Value::Byte(0)),
            ]));
            use_data.insert(
                "sound".into(),
                Value::String("minecraft:entity.generic.drink".into()),
            );
            use_data.insert(
                "on_consume_effects".into(),
                Value::List(vec![Value::Compound(HashMap::from([
                    ("type".into(), Value::String("apply_effects".into())),
                    ("probability".into(), Value::Float(1.0)),
                    ("effects".into(), Value::List(vec![haste])),
                ]))]),
            );
            components.insert("minecraft:max_stack_size".into(), Value::Int(16));
            components.insert(
                "minecraft:use_remainder".into(),
                Value::Compound(HashMap::from([
                    ("id".into(), Value::String("minecraft:glass_bottle".into())),
                    ("count".into(), Value::Int(1)),
                ])),
            );
        }
        components.insert("minecraft:consumable".into(), Value::Compound(use_data));
        let carrier = "minecraft:paper";
        let stack = fastnbt::to_bytes(&HashMap::from([
            ("id", Value::String(carrier.into())),
            ("components", Value::Compound(components)),
        ]))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(
            registry,
            &Item {
                id: &format!("create:{path}"),
                display_name,
                carrier,
                model: &format!("create:item/{path}"),
            },
            &stack,
        )?;
    }
    Ok(())
}
