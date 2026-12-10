//! Banner pattern items from Alex's Mobs 1.22.9.
use super::MobNbt;
use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    items::{self, Item},
};

const PATTERNS: &[(&str, &str, &str, &str)] = &[
    (
        "alexsmobs:banner_pattern_bear",
        "Bear Banner Pattern",
        "#alexsmobs:pattern_for_bear",
        "minecraft:item/flower_banner_pattern",
    ),
    (
        "alexsmobs:banner_pattern_australia_0",
        "Banner Pattern (Star Cross)",
        "#alexsmobs:pattern_for_australia_0",
        "minecraft:item/creeper_banner_pattern",
    ),
    (
        "alexsmobs:banner_pattern_australia_1",
        "Banner Pattern (Union Jack Ensign)",
        "#alexsmobs:pattern_for_australia_1",
        "minecraft:item/creeper_banner_pattern",
    ),
    (
        "alexsmobs:banner_pattern_brazil",
        "Banner Pattern (Brazil)",
        "#alexsmobs:pattern_for_brazil",
        "minecraft:item/creeper_banner_pattern",
    ),
    (
        "alexsmobs:banner_pattern_new_mexico",
        "Banner Pattern (Sun Symbol)",
        "#alexsmobs:pattern_for_new_mexico",
        "minecraft:item/creeper_banner_pattern",
    ),
];

fn defaults(tag: &str) -> Result<Vec<u8>, RegistrationError> {
    fastnbt::to_bytes(&MobNbt::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        (
            "components".into(),
            Value::Compound(MobNbt::from([
                ("minecraft:max_stack_size".into(), Value::Int(1)),
                (
                    "minecraft:provides_banner_patterns".into(),
                    Value::String(tag.into()),
                ),
            ])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let items = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for &(id, display_name, tag, model) in PATTERNS {
        items.add_item(
            reg,
            &Item {
                id,
                display_name,
                carrier: "minecraft:paper",
                model,
            },
            &defaults(tag)?,
        )?;
    }
    Ok(())
}
