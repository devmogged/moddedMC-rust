use std::{fs, io::ErrorKind, sync::OnceLock};

use moddedmc_api::RegistrationError;
use serde::Deserialize;

static CONFIG: OnceLock<Common> = OnceLock::new();

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct Common {
    pub settings: Settings,
    pub farming: Farming,
    pub overrides: Overrides,
    pub debug: DebugSettings,
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Settings {
    #[serde(rename = "enableFarmerFDTrades")]
    pub enable_farmer_fd_trades: bool,
    #[serde(rename = "enableWanderingTraderFDTrades")]
    pub enable_wandering_trader_fd_trades: bool,
    pub enable_rope_reeling: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enable_farmer_fd_trades: true,
            enable_wandering_trader_fd_trades: true,
            enable_rope_reeling: true,
        }
    }
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Farming {
    pub rich_soil_boost_chance: f64,
    pub enable_tomato_vine_climbing_tagged_ropes: bool,
    pub default_tomato_vine_rope: String,
}

impl Default for Farming {
    fn default() -> Self {
        Self {
            rich_soil_boost_chance: 0.2,
            enable_tomato_vine_climbing_tagged_ropes: true,
            default_tomato_vine_rope: "farmersdelight:rope".into(),
        }
    }
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Overrides {
    pub enable_cutting_board_dispenser_behavior: bool,
}

impl Default for Overrides {
    fn default() -> Self {
        Self {
            enable_cutting_board_dispenser_behavior: true,
        }
    }
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct DebugSettings {
    pub enable_tomato_rope_permanence: bool,
}

impl Default for DebugSettings {
    fn default() -> Self {
        Self {
            enable_tomato_rope_permanence: true,
        }
    }
}

pub(crate) fn load() -> Result<(), RegistrationError> {
    let result = match fs::read_to_string(moddedmc_api::data_dir().join("common.json")) {
        Ok(text) => serde_json::from_str(&text).map_err(|error| error.to_string()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Common::default()),
        Err(error) => Err(error.to_string()),
    };
    let config = result.map_err(|error| {
        moddedmc_api::error(&format!("farmersdelight: invalid common.json: {error}"));
        RegistrationError::InvalidDefinition
    })?;
    if !(0.0..=1.0).contains(&config.farming.rich_soil_boost_chance) {
        moddedmc_api::error("farmersdelight: richSoilBoostChance must be between 0 and 1");
        return Err(RegistrationError::InvalidDefinition);
    }
    CONFIG
        .set(config)
        .map_err(|_| RegistrationError::InvalidDefinition)
}

pub(crate) fn get() -> &'static Common {
    CONFIG.get_or_init(Common::default)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_defaults_and_partial_overrides() {
        let default: Common = serde_json::from_str("{}").unwrap();
        assert!(default.settings.enable_rope_reeling);
        assert!(default.settings.enable_farmer_fd_trades);
        assert!(default.settings.enable_wandering_trader_fd_trades);
        assert_eq!(default.farming.rich_soil_boost_chance, 0.2);
        assert!(default.farming.enable_tomato_vine_climbing_tagged_ropes);
        assert_eq!(
            default.farming.default_tomato_vine_rope,
            "farmersdelight:rope"
        );
        assert!(default.overrides.enable_cutting_board_dispenser_behavior);
        assert!(default.debug.enable_tomato_rope_permanence);

        let custom: Common = serde_json::from_str(include_str!(
            "../../../tests/fixtures/farmersdelight-rope-config/common.json"
        ))
        .unwrap();
        assert!(!custom.settings.enable_rope_reeling);
        assert!(!custom.farming.enable_tomato_vine_climbing_tagged_ropes);
        assert_eq!(
            custom.farming.default_tomato_vine_rope,
            "minecraft:iron_bars"
        );
        assert!(!custom.overrides.enable_cutting_board_dispenser_behavior);
        assert!(!custom.debug.enable_tomato_rope_permanence);
    }

    #[test]
    fn trade_flags_and_boost_are_independent() {
        let farmer_off: Common = serde_json::from_str(include_str!(
            "../../../tests/fixtures/farmersdelight-trade-soil-config/farmer-off.json"
        ))
        .unwrap();
        assert!(!farmer_off.settings.enable_farmer_fd_trades);
        assert!(farmer_off.settings.enable_wandering_trader_fd_trades);
        assert_eq!(farmer_off.farming.rich_soil_boost_chance, 0.0);
        let wanderer_off: Common = serde_json::from_str(include_str!(
            "../../../tests/fixtures/farmersdelight-trade-soil-config/wanderer-off.json"
        ))
        .unwrap();
        assert!(wanderer_off.settings.enable_farmer_fd_trades);
        assert!(!wanderer_off.settings.enable_wandering_trader_fd_trades);
        assert_eq!(wanderer_off.farming.rich_soil_boost_chance, 1.0);
    }
}
