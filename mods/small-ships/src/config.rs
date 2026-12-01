use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

#[derive(Debug, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    pub wind_enable: bool,
    pub wind_change_interval_min: u32,
    pub wind_change_interval_max: u32,
    pub wind_transition_time: u32,
    pub wind_rain_min_strength: f64,
    pub wind_storm_min_strength: f64,
    pub ship_general_sail_cooldown: u16,
    pub ship_general_cannon_damage: f32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            wind_enable: true,
            wind_change_interval_min: 120,
            wind_change_interval_max: 600,
            wind_transition_time: 45,
            wind_rain_min_strength: 0.4,
            wind_storm_min_strength: 0.7,
            ship_general_sail_cooldown: 30,
            ship_general_cannon_damage: 25.,
        }
    }
}

impl Config {
    fn valid(&self) -> bool {
        self.wind_change_interval_min > 0
            && self.wind_change_interval_min <= self.wind_change_interval_max
            && self.wind_change_interval_max <= i32::MAX as u32 / 20
            && self.wind_transition_time <= i32::MAX as u32 / 20
            && (0. ..=1.).contains(&self.wind_rain_min_strength)
            && (0. ..=1.).contains(&self.wind_storm_min_strength)
            && self.ship_general_sail_cooldown <= 1000
            && (0. ..=100.).contains(&self.ship_general_cannon_damage)
    }
}

static CONFIG: OnceLock<Config> = OnceLock::new();

pub fn get() -> &'static Config {
    CONFIG.get_or_init(Config::default)
}

pub fn load() {
    let path = moddedmc_api::data_dir().join("server.json");
    let config = match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<Config>(&text) {
            Ok(config) if config.valid() => config,
            _ => {
                moddedmc_api::warn("Small Ships: invalid server.json; using released defaults");
                Config::default()
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Config::default(),
        Err(error) => {
            moddedmc_api::warn(&format!("Small Ships: cannot read server.json: {error}"));
            Config::default()
        }
    };
    let _ = CONFIG.set(config);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_configuration_and_validation() {
        let c: Config = serde_json::from_str(
            r#"{"windEnable":false,"shipGeneralSailCooldown":1000,"shipGeneralCannonDamage":40}"#,
        )
        .unwrap();
        assert!(c.valid());
        assert!(!c.wind_enable);
        assert_eq!(c.wind_change_interval_min, 120);
        assert_eq!(c.ship_general_sail_cooldown, 1000);
        assert_eq!(c.ship_general_cannon_damage, 40.);
        for invalid in [
            r#"{"windChangeIntervalMin":601}"#,
            r#"{"windStormMinStrength":1.1}"#,
            r#"{"shipGeneralSailCooldown":1001}"#,
            r#"{"shipGeneralCannonDamage":-1}"#,
        ] {
            assert!(!serde_json::from_str::<Config>(invalid).unwrap().valid());
        }
        assert!(serde_json::from_str::<Config>(r#"{"unknown":1}"#).is_err());
    }
}
