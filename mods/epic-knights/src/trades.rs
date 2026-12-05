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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn release_shepherd_level_one_pool() {
        // The level_1 tag lists all 18 pattern items, each with identical terms.
        let expected = [
            "apostolic_cross_pattern",
            "bowl_pattern",
            "bull_pattern",
            "chess_pattern",
            "crusader_cross_pattern",
            "dragon_pattern",
            "eagle_pattern",
            "horse_pattern",
            "lily_pattern",
            "lion1_pattern",
            "lion2_pattern",
            "orthodox_cross_pattern",
            "snake_pattern",
            "sun_pattern",
            "swords_pattern",
            "tower_pattern",
            "tree_pattern",
            "two_headed_eagle_pattern",
        ];
        assert_eq!(crate::heraldry::PATTERN_ITEMS, expected);
        for path in expected {
            let id = format!("magistuarmory:{path}");
            let trade = shepherd_offer(&id);
            assert_eq!((trade.profession, trade.level), ("shepherd", 1));
            assert_eq!((trade.cost, trade.cost_count), ("minecraft:emerald", 1));
            assert_eq!((trade.result, trade.result_count), (id.as_str(), 1));
            assert_eq!(
                (trade.max_uses, trade.xp, trade.price_multiplier),
                (7, 0, 1.0)
            );
        }
    }

    #[test]
    fn release_common_wandering_pool_includes_two_premium_crowns() {
        let ordinary = [
            "antlers_decoration",
            "bear_decoration",
            "bullhorns_decoration",
            "demon_horns_decoration",
            "dragon_decoration",
            "duck_decoration",
            "gazelle_horns_decoration",
            "griffin_decoration",
            "horse_decoration",
            "lily_decoration",
            "lion_decoration",
            "unicorn_decoration",
        ];
        assert_eq!(DECORATION_OFFERS.len(), 14);
        let mut seen = HashSet::new();
        for &(path, cost, uses) in DECORATION_OFFERS {
            assert!(seen.insert(path));
            let id = format!("magistuarmory:{path}");
            let trade = decoration_offer(&id, cost, uses);
            assert!(matches!(trade.pool, wandering_trades::Pool::Common));
            assert_eq!(trade.cost, "minecraft:emerald");
            assert_eq!((trade.result, trade.result_count), (id.as_str(), 1));
            assert_eq!((trade.xp, trade.price_multiplier), (0, 1.0));
            let expected = match path {
                "crown_decoration" => (10, 1),
                "minicrown_decoration" => (8, 1),
                _ => {
                    assert!(ordinary.contains(&path));
                    assert!(crate::catalog::DECORATIONS.contains(&path));
                    (1, 5)
                }
            };
            assert_eq!((trade.cost_count, trade.max_uses), expected);
        }
        for path in ["crown_decoration", "minicrown_decoration"] {
            assert!(seen.contains(path));
            assert!(crate::catalog::ARMOR.iter().any(|armor| armor.id == path));
        }
    }
}
