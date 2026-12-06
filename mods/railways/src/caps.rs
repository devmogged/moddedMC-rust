//! Wearable Conductor's Caps and their sequenced assembly intermediates.
use moddedmc_api::{
    RegistrationError, Registry,
    items::{Item, ItemDefaults, Items},
};

pub(super) const COLORS: &[(&str, &str)] = &[
    ("white", "White"),
    ("orange", "Orange"),
    ("magenta", "Magenta"),
    ("light_blue", "Light Blue"),
    ("yellow", "Yellow"),
    ("lime", "Lime"),
    ("pink", "Pink"),
    ("gray", "Gray"),
    ("light_gray", "Light Gray"),
    ("cyan", "Cyan"),
    ("purple", "Purple"),
    ("blue", "Blue"),
    ("brown", "Brown"),
    ("green", "Green"),
    ("red", "Red"),
    ("black", "Black"),
];

pub fn register(
    items: Items,
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    // Without an equipment asset, the client uses the released item's head transform.
    let helmet = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper",
        "count": 1i32,
        "components": {
            "minecraft:max_stack_size": 1i32,
            "minecraft:equippable": {
                "slot": "head",
                "equip_sound": "minecraft:item.armor.equip_leather",
            },
        }
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)?;

    for &(color, name) in COLORS {
        let cap = format!("{color}_conductor_cap");
        let incomplete = format!("{color}_incomplete_conductor_cap");
        items.add_item(
            registry,
            &Item {
                id: &format!("railways:{incomplete}"),
                display_name: &format!("Incomplete {name} Conductor's Cap"),
                carrier: "minecraft:paper",
                model: &format!("railways:item/{incomplete}"),
            },
        )?;
        defaults.add_item(
            registry,
            &Item {
                id: &format!("railways:{cap}"),
                display_name: &format!("{name} Conductor's Cap"),
                carrier: "minecraft:paper",
                model: &format!("railways:item/worn/{cap}"),
            },
            &helmet,
        )?;
    }
    Ok(())
}
