use moddedmc_api::{RegistrationError, Registry, villager_trades};

// VillagerEvents.java:282–329, release 1.15.2.
const OFFERS: [(&str, &str, u8); 6] = [
    ("armorer", "recruits:recruit_shield_block", 15),
    ("weaponsmith", "recruits:recruit_block", 8),
    ("fletcher", "recruits:bowman_block", 10),
    ("fletcher", "recruits:crossbowman_block", 20),
    ("cartographer", "recruits:nomad_block", 30),
    ("butcher", "recruits:horseman_block", 30),
];

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if !crate::config::profession_block_trades() {
        return Ok(());
    }
    let trades = villager_trades::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (profession, result, cost_count) in OFFERS {
        trades.register(
            reg,
            &villager_trades::Trade {
                profession,
                level: 2,
                cost: "minecraft:emerald",
                cost_count,
                result,
                result_count: 1,
                max_uses: 2,
                xp: 20,
                price_multiplier: 0.05,
            },
        )?;
    }
    Ok(())
}
