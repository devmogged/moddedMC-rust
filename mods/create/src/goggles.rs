//! Shared Engineer's Goggles item identity. The hover overlay is tracked separately.
use moddedmc_api::{
    RegistrationError, Registry,
    items::{self, Item},
};

pub(crate) const ID: &str = "create:goggles";

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    // The released goggles have no armor attribute or durability and equip in
    // the head slot. The vanilla equippable component supplies the swap behavior.
    let defaults = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper",
        "components": {
            "minecraft:max_stack_size": 1i32,
            "minecraft:equippable": {"slot": "head", "equip_sound": "minecraft:item.armor.equip_generic"}
        }
    })).map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            registry,
            &Item {
                id: ID,
                display_name: "Engineer's Goggles",
                carrier: "minecraft:paper",
                model: "create:item/goggles",
            },
            &defaults,
        )
}
