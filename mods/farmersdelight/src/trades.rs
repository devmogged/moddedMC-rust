use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, villager_trades, wandering_trades,
};

const EMERALD: &str = "minecraft:emerald";
const PRICE_MULTIPLIER: f32 = 0.05;

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    villager_trades::require()?;
    wandering_trades::require()?;
    Ok(())
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let farmers = villager_trades::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (crop, count, level, xp) in [
        ("farmersdelight:onion", 26, 1, 2),
        ("farmersdelight:tomato", 26, 1, 2),
        ("farmersdelight:cabbage", 16, 2, 5),
        ("farmersdelight:rice", 20, 2, 5),
    ] {
        farmers.register(
            registry,
            &villager_trades::Trade {
                profession: "farmer",
                level,
                cost: crop,
                cost_count: count,
                result: EMERALD,
                result_count: 1,
                max_uses: 16,
                xp,
                price_multiplier: PRICE_MULTIPLIER,
            },
        )?;
    }

    let wanderers =
        wandering_trades::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for plant in [
        "farmersdelight:cabbage_seeds",
        "farmersdelight:tomato_seeds",
        "farmersdelight:rice",
        "farmersdelight:onion",
    ] {
        wanderers.register(
            registry,
            &wandering_trades::Trade {
                pool: wandering_trades::Pool::Common,
                cost: EMERALD,
                cost_count: 1,
                result: plant,
                result_count: 1,
                max_uses: 1,
                xp: 12,
                price_multiplier: PRICE_MULTIPLIER,
            },
        )?;
    }
    Ok(())
}
