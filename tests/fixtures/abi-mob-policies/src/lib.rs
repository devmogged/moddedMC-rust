use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    mobs::{self, Mob},
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        mobs::require()?;
        mobs::require_behavior()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let unavailable = RegistrationError::InvalidDefinition;
        let mobs = mobs::require().map_err(|_| unavailable)?;
        let behavior = mobs::require_behavior().map_err(|_| unavailable)?;
        let safe = "abi_mob_policies:sun_safe";
        let burning = "abi_mob_policies:sun_burns";
        let fixed = "abi_mob_policies:fixed_xp";
        for (id, carrier) in [
            (safe, "minecraft:skeleton"),
            (burning, "minecraft:husk"),
            (fixed, "minecraft:skeleton"),
        ] {
            mobs.add_mob(
                reg,
                &Mob {
                    id,
                    carrier,
                    attributes: &[],
                },
            )?;
        }
        behavior.set_experience_reward(reg, fixed, 20)?;
        if let Ok(policies) = mobs::require_policies() {
            policies.set_daylight_burning(reg, safe, false)?;
            policies.set_daylight_burning(reg, burning, true)?;
            policies.set_base_experience_reward(reg, safe, 20)?;
        } else {
            // Run the same scenario on the old interface to exercise the carrier defaults.
            behavior.set_experience_reward(reg, safe, 20)?;
        }
        moddedmc_api::info("abi_mob_policies ready");
        Ok(())
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_mob_policies");
