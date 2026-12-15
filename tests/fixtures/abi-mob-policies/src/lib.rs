use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::World,
    entities::{self, Entity},
    mobs::{self, Mob},
};

struct Fixture;

fn pair(world: World<'_>, parent: Entity<'_>) {
    let (Ok(breeding), Ok(entities), Ok(mobs), Some(view)) = (
        mobs::require_custom_breeding(),
        entities::require(),
        mobs::require(),
        parent.view(),
    ) else {
        return;
    };
    if !mobs.love_ticks(parent).is_some_and(|ticks| ticks > 0) {
        return;
    }
    let min = view.position.map(|x| x - 5.);
    let max = view.position.map(|x| x + 5.);
    for id in entities.entities_in(world, min, max, parent.id()) {
        entities.with_entity(world, id, |mate| {
            if breeding.finish_pair(parent, mate, 3) {
                moddedmc_api::info("abi_mob_policies paired");
            }
        });
    }
}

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
        if let Ok(breeding) = mobs::require_custom_breeding() {
            let layer = "abi_mob_policies:layer";
            for (id, carrier) in [
                (layer, "minecraft:ravager"),
                ("abi_mob_policies:other_layer", "minecraft:ravager"),
                ("abi_mob_policies:no_birth", "minecraft:cow"),
            ] {
                mobs.add_mob(
                    reg,
                    &Mob {
                        id,
                        carrier,
                        attributes: &[],
                    },
                )?;
                breeding.enable(reg, id)?;
            }
            if !matches!(
                mobs.add_carrier_breeding_goal(reg, layer, 1, 1.),
                Err(RegistrationError::DuplicateId)
            ) {
                return Err(unavailable);
            }
            mobs::require_lifecycle()
                .map_err(|_| unavailable)?
                .configure(reg, layer, 0, Some(pair), None)?;
        }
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
