use moddedmc_api::{InterfaceUnavailable, Mod, RegistrationError, Registry, items};

struct Fixture;
impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        items::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        items::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_item(
                reg,
                &items::Item {
                    id: "abi_ray_foreign:token",
                    display_name: "Foreign token",
                    carrier: "minecraft:stick",
                    model: "minecraft:item/stick",
                },
            )
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_ray_foreign");
