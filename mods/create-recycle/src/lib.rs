//! The released mod adds three ordinary 64-stack, common-rarity items.
//! Crushing and reassembly use Create and Minecraft's existing recipe systems.

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    items::{self, Item, Items},
};

static ITEMS: OnceLock<Items> = OnceLock::new();

const MATERIALS: [(&str, &str, &str); 3] = [
    (
        "create_crush_everything:diamond_shard",
        "Diamond Shard",
        "create_crush_everything:item/diamond_shard",
    ),
    (
        "create_crush_everything:netherite_shard",
        "Netherite Shard",
        "create_crush_everything:item/netherite_shard",
    ),
    (
        "create_crush_everything:feather_fluff",
        "Feather Fluff",
        "create_crush_everything:item/feather_fluff",
    ),
];

struct RecycleEverything;

impl Mod for RecycleEverything {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let _ = ITEMS.set(items::require()?);
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let items = ITEMS.get().ok_or(RegistrationError::InvalidDefinition)?;
        for (id, display_name, model) in MATERIALS {
            items.add_item(
                registry,
                &Item {
                    id,
                    display_name,
                    carrier: "minecraft:paper",
                    model,
                },
            )?;
        }
        Ok(())
    }
}

moddedmc_api::export_mod!(RecycleEverything);
