use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    items::{self, Item},
    mobs::{self, Mob},
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        items::require()?;
        mobs::require()?;
        mobs::require_spawn_eggs()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let mobs = mobs::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        let eggs = mobs::require_spawn_eggs().map_err(|_| RegistrationError::InvalidDefinition)?;
        for (kind, egg) in [
            ("abi_egg:alpha", "abi_egg:alpha_spawn_egg"),
            ("abi_egg:beta", "abi_egg:beta_spawn_egg"),
        ] {
            mobs.add_mob(
                reg,
                &Mob {
                    id: kind,
                    carrier: "minecraft:pig",
                    attributes: &[("minecraft:max_health", 24.0)],
                },
            )?;
            items.add_item(
                reg,
                &Item {
                    id: egg,
                    display_name: "Fixture Spawn Egg",
                    carrier: "minecraft:pig_spawn_egg",
                    model: "minecraft:item/pig_spawn_egg",
                },
            )?;
            eggs.bind(reg, egg, kind)?;
        }
        Ok(())
    }
}

moddedmc_api::export_mod!(Fixture);
