use moddedmc_api::{RegistrationError, Registry, villager_trades, wandering_trades};

// 10.18 data/magistuarmory/villager_trade/wandering_trader/*.json;
// data/minecraft/tags/villager_trade/wandering_trader/common.json.
const DECORATION_OFFERS: &[(&str, u8, i32)] = &[
    ("antlers_decoration", 1, 5),
    ("bear_decoration", 1, 5),
    ("bullhorns_decoration", 1, 5),
    ("crown_decoration", 10, 1),
    ("demon_horns_decoration", 1, 5),
    ("dragon_decoration", 1, 5),
    ("duck_decoration", 1, 5),
    ("gazelle_horns_decoration", 1, 5),
    ("griffin_decoration", 1, 5),
    ("horse_decoration", 1, 5),
    ("lily_decoration", 1, 5),
    ("lion_decoration", 1, 5),
    ("minicrown_decoration", 8, 1),
    ("unicorn_decoration", 1, 5),
];

// 10.18 data/magistuarmory/villager_trade/shepherd/*.json;
// data/minecraft/tags/villager_trade/shepherd/level_1.json.
fn shepherd_offer(result: &str) -> villager_trades::Trade<'_> {
    villager_trades::Trade {
        profession: "shepherd",
        level: 1,
        cost: "minecraft:emerald",
        cost_count: 1,
        result,
        result_count: 1,
        max_uses: 7,
        xp: 0,
        price_multiplier: 1.0,
    }
}

fn decoration_offer(result: &str, cost_count: u8, max_uses: i32) -> wandering_trades::Trade<'_> {
    wandering_trades::Trade {
        pool: wandering_trades::Pool::Common,
        cost: "minecraft:emerald",
        cost_count,
        result,
        result_count: 1,
        max_uses,
        xp: 0,
        price_multiplier: 1.0,
    }
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let shepherd = villager_trades::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let wandering =
        wandering_trades::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for path in crate::heraldry::PATTERN_ITEMS {
        let id = format!("magistuarmory:{path}");
        if crate::config::item_enabled(&id) {
            shepherd.register(reg, &shepherd_offer(&id))?;
        }
    }
    for &(path, cost, uses) in DECORATION_OFFERS {
        let id = format!("magistuarmory:{path}");
        if crate::config::item_enabled(&id) {
            wandering.register(reg, &decoration_offer(&id, cost, uses))?;
        }
    }
    Ok(())
}
