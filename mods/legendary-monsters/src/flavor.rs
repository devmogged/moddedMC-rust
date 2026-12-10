//! Source tooltip text for ordinary Legendary Monsters materials. The 26.3
//! server accepts vanilla Lore string lines; style-only information from the
//! 1.21.1 client mod cannot be preserved until rich lore components are wired.

use std::collections::HashMap as NbtCompound;

use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    items::{Item, ItemDefaults},
};

struct FlavorItem {
    id: &'static str,
    name: &'static str,
    carrier: &'static str,
    lore: &'static str,
}

// Verified against the released item classes and en_us.json. Somber Key
// parts both share SomberKeyPart.appendHoverText; the ancient sandstone shard
// description deliberately mentions the original desert/night drop source.
const FLAVOR_ITEMS: &[FlavorItem] = &[
    FlavorItem {
        id: "ancient_sandstone_shard",
        name: "Ancient Sandstone Shard",
        carrier: "minecraft:brick",
        lore: "§7Obtainable by killing Bombers in the desert, at night",
    },
    FlavorItem {
        id: "corrupted_soul",
        name: "Corrupted Soul",
        carrier: "minecraft:ghast_tear",
        lore: "I am.. free.. I'll face the final battle once again",
    },
    FlavorItem {
        id: "somber_key_ring",
        name: "Somber Key Ring",
        carrier: "minecraft:iron_nugget",
        lore: "Combine with another key part to create Somber Key",
    },
    FlavorItem {
        id: "somber_key_blade",
        name: "Somber Key Blade",
        carrier: "minecraft:iron_ingot",
        lore: "Combine with another key part to create Somber Key",
    },
];

fn defaults(item: &FlavorItem) -> Result<Vec<u8>, RegistrationError> {
    let components = Value::Compound(NbtCompound::from([(
        "minecraft:lore".to_owned(),
        Value::List(vec![Value::String(item.lore.to_owned())]),
    )]));
    let stack = NbtCompound::from([
        ("id".to_owned(), Value::String(item.carrier.to_owned())),
        ("components".to_owned(), components),
    ]);
    fastnbt::to_bytes(&stack).map_err(|_| RegistrationError::InvalidDefinition)
}

pub fn register(
    defaults_table: ItemDefaults,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for item in FLAVOR_ITEMS {
        defaults_table.add_item(
            registry,
            &Item {
                id: &format!("legendary_monsters:{}", item.id),
                display_name: item.name,
                carrier: item.carrier,
                model: &format!("legendary_monsters:item/{}", item.id),
            },
            &defaults(item)?,
        )?;
    }
    Ok(())
}
