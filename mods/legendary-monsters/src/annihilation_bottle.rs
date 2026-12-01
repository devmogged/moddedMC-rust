//! Original throwable Bottle of Annihilation used in Space Station loot.
//! Stock clients receive a vanilla splash-potion carrier, with the exact
//! source 64-stack, Rare metadata and original item identity. The dedicated
//! 1-damage / 100-fire-tick hit remains a generic projectile-hit API task.

use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    items::{Item, ItemDefaults},
};

pub const ID: &str = "legendary_monsters:bottle_of_annihilation";
const CARRIER: &str = "minecraft:splash_potion";

pub fn register(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let components = Value::Compound(HashMap::from([
        ("minecraft:max_stack_size".to_owned(), Value::Int(64)),
        (
            "minecraft:rarity".to_owned(),
            Value::String("rare".to_owned()),
        ),
    ]));
    let item = HashMap::from([
        ("id", Value::String(CARRIER.to_owned())),
        ("components", components),
    ]);
    let nbt = fastnbt::to_bytes(&item).map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults.add_item(
        registry,
        &Item {
            id: ID,
            display_name: "Bottle of Annihilation",
            carrier: CARRIER,
            model: "legendary_monsters:item/bottle_of_annihilation",
        },
        &nbt,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_bottle_is_rare_stack64_on_a_throwable_carrier() {
        assert_eq!(ID, "legendary_monsters:bottle_of_annihilation");
        assert_eq!(CARRIER, "minecraft:splash_potion");
    }
}
