use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    native_block_rules::{self, SupportCheck},
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        native_block_rules::require().map(|_| ())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let rules =
            native_block_rules::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        rules.support(
            reg,
            SupportCheck::ConcreteHardening,
            "minecraft:magma_block",
            false,
        )?;
        rules.support(
            reg,
            SupportCheck::FloorCoralMoisture,
            "minecraft:emerald_block",
            true,
        )?;
        rules.sponge_limits(reg, 1, 1)?;
        moddedmc_api::info("abi_native_block_rules ready");
        Ok(())
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_native_block_rules");
