//! Independent native item owner and optional Creative catalog extension.
use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    items::{self, Item},
};

const VISIBLE: &str = "abi_creative_visibility:visible";
const HIDDEN: &str = "abi_creative_visibility:hidden";

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        items::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        for (id, display_name) in [(VISIBLE, "Visible item"), (HIDDEN, "Hidden item")] {
            items.add_item(
                reg,
                &Item {
                    id,
                    display_name,
                    carrier: "minecraft:paper",
                    model: "minecraft:item/paper",
                },
            )?;
        }
        if items.require_hide_from_creative().is_err() {
            // Run the very same package on the older host as a positive control.
            moddedmc_api::info("abi_creative_visibility legacy catalog fallback");
            return Ok(());
        }
        for id in [
            "minecraft:paper",
            "abi_creative_visibility:missing",
            // The manifest loads Alex's Mobs before this independent owner.
            "alexsmobs:dimensional_carver",
        ] {
            if items.hide_from_creative(reg, id) != Err(RegistrationError::InvalidDefinition) {
                return Err(RegistrationError::InvalidDefinition);
            }
        }
        items.hide_from_creative(reg, HIDDEN)?;
        if items.hide_from_creative(reg, HIDDEN) != Err(RegistrationError::DuplicateId) {
            return Err(RegistrationError::InvalidDefinition);
        }
        moddedmc_api::info("abi_creative_visibility owner and duplicate guards PASS");
        Ok(())
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_creative_visibility");
