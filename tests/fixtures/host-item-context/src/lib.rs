use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    items::{self, Item},
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        items::require()?;
        items::require_defaults()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let defaults = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:paper",
            "components": {
                "minecraft:max_stack_size": 1i32,
                "minecraft:equippable": {"slot": "head", "equip_sound": "minecraft:item.armor.equip_generic"}
            }
        }))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        items::require_defaults()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_item(
                reg,
                &Item {
                    id: "abi_context:hat",
                    display_name: "Context fixture hat",
                    carrier: "minecraft:paper",
                    model: "abi_context:item/icon",
                },
                &defaults,
            )?;
        let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        for (id, model) in [
            ("abi_context:head_reference", "abi_context:block/head"),
            ("abi_context:gui_reference", "abi_context:item/icon"),
            ("abi_context:invalid", "abi_context:item/icon"),
        ] {
            items.add_item(
                reg,
                &Item {
                    id,
                    display_name: "Context fixture reference",
                    carrier: "minecraft:paper",
                    model,
                },
            )?;
        }
        Ok(())
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_context");
