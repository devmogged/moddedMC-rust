//! ItemGhostlyPickaxe from Alex's Mobs 1.22.9.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    items::{self, Item},
};

pub const ID: &str = "alexsmobs:ghostly_pickaxe";
pub(crate) const CONTENTS: &str = "minecraft:container";

pub fn require() -> Result<(), InterfaceUnavailable> {
    items::require_mining_overflow().map(|_| ())
}

fn compound(fields: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Compound(fields.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

fn text(value: &str) -> Value {
    Value::String(value.into())
}

fn defaults() -> Result<Vec<u8>, RegistrationError> {
    // Keep the iron tier's harvest restrictions, but use the release's speed.
    let tool = compound([
        (
            "rules",
            Value::List(vec![
                compound([
                    ("blocks", text("#minecraft:incorrect_for_iron_tool")),
                    ("correct_for_drops", Value::Byte(0)),
                ]),
                compound([
                    ("blocks", text("#minecraft:mineable/pickaxe")),
                    ("speed", Value::Float(20.)),
                    ("correct_for_drops", Value::Byte(1)),
                ]),
            ]),
        ),
        ("default_mining_speed", Value::Float(1.)),
        ("damage_per_block", Value::Int(1)),
    ]);
    let data = super::MobNbt::from([
        ("id".into(), text("minecraft:iron_pickaxe")),
        (
            "components".into(),
            compound([
                ("minecraft:max_damage", Value::Int(700)),
                ("minecraft:max_stack_size", Value::Int(1)),
                ("minecraft:damage", Value::Int(0)),
                ("minecraft:tool", tool),
                (
                    "minecraft:repairable",
                    compound([("items", text("minecraft:phantom_membrane"))]),
                ),
            ]),
        ),
    ]);
    fastnbt::to_bytes(&data).map_err(|_| RegistrationError::InvalidDefinition)
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    interaction::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_player_mined_loot(reg, ID, collect_loot)?;
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            reg,
            &Item {
                id: ID,
                display_name: "Ghostly Pickaxe",
                carrier: "minecraft:iron_pickaxe",
                model: "minecraft:item/iron_pickaxe",
            },
            &defaults()?,
        )?;
    items::require_mining_overflow()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register(reg, ID, 9)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ghostly_pickaxe_preserves_iron_harvest_tier_and_source_speed() {
        let data: super::super::MobNbt = fastnbt::from_bytes(&defaults().unwrap()).unwrap();
        assert_eq!(data["id"], text("minecraft:iron_pickaxe"));
        let Value::Compound(c) = &data["components"] else {
            panic!("components")
        };
        assert_eq!(c["minecraft:max_damage"], Value::Int(700));
        assert_eq!(c["minecraft:max_stack_size"], Value::Int(1));
        assert_eq!(
            c["minecraft:repairable"],
            compound([("items", text("minecraft:phantom_membrane"))])
        );
        let Value::Compound(tool) = &c["minecraft:tool"] else {
            panic!("tool")
        };
        let Value::List(rules) = &tool["rules"] else {
            panic!("rules")
        };
        assert_eq!(
            rules[0],
            compound([
                ("blocks", text("#minecraft:incorrect_for_iron_tool")),
                ("correct_for_drops", Value::Byte(0)),
            ])
        );
        assert_eq!(
            rules[1],
            compound([
                ("blocks", text("#minecraft:mineable/pickaxe")),
                ("speed", Value::Float(20.)),
                ("correct_for_drops", Value::Byte(1)),
            ])
        );
    }
}
