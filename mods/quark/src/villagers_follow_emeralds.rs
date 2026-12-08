use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    mob_ai::{self, MobAiExtension},
};

pub fn require() -> Result<(), InterfaceUnavailable> {
    mob_ai::require()?.require_extension(MobAiExtension::VanillaTempt)
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if !crate::module_enabled("villagers-follow-emeralds.json") {
        return Ok(());
    }
    mob_ai::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_vanilla_tempt(
            registry,
            "minecraft:villager",
            "minecraft:emerald_block",
            2,
            0.6,
            false,
        )
}
