use std::{fs, io::Read, sync::LazyLock};

use serde::Deserialize;

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct ServerConfig {
    pub(super) semaphores: Semaphores,
    pub(super) realism: Realism,
    pub(super) handcar_hunger_multiplier: f32,
    pub(super) switch_placement_range: u16,
    pub(super) strict_coupler: bool,
    pub(super) unlimited_creative_relocation: bool,
    pub(super) max_conductor_vent_length: u32,
    conductors: Option<toml::Value>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            semaphores: Semaphores::default(),
            realism: Realism::default(),
            handcar_hunger_multiplier: 0.01,
            switch_placement_range: 64,
            strict_coupler: false,
            unlimited_creative_relocation: false,
            max_conductor_vent_length: 64,
            conductors: None,
        }
    }
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Semaphores {
    pub(super) simplified_placement: bool,
    pub(super) flip_yellow_order: bool,
}

impl Default for Semaphores {
    fn default() -> Self {
        Self {
            simplified_placement: true,
            flip_yellow_order: false,
        }
    }
}

// A valid released [conductors] value takes precedence over the older flat
// native setting. Ignore invalid nested values without discarding unrelated
// settings or changing the legacy parser and its effective lower bound.
fn parse_config(text: &str) -> Result<ServerConfig, toml::de::Error> {
    let mut config: ServerConfig = toml::from_str(text)?;
    let limit = config
        .conductors
        .take()
        .as_ref()
        .and_then(toml::Value::as_table)
        .and_then(|group| group.get("maxConductorVentLength"))
        .and_then(toml::Value::as_integer)
        .filter(|value| (1..=i64::from(i32::MAX)).contains(value))
        .and_then(|value| u32::try_from(value).ok());
    if let Some(limit) = limit {
        config.max_conductor_vent_length = limit;
    }
    Ok(config)
}

pub(super) static CONFIG: LazyLock<ServerConfig> = LazyLock::new(|| {
    let Ok(file) = fs::File::open("config/railways-server.toml") else {
        return ServerConfig::default();
    };
    let mut text = String::new();
    if file.take(64 * 1024).read_to_string(&mut text).is_err() {
        return ServerConfig::default();
    }
    match parse_config(&text) {
        Ok(config) => config,
        Err(error) => {
            moddedmc_api::warn(&format!("Could not load railways-server.toml: {error}"));
            ServerConfig::default()
        }
    }
});

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Realism {
    pub(super) realistic_fuel_tanks: bool,
    pub(super) realistic_trains: bool,
}

impl Default for Realism {
    fn default() -> Self {
        Self {
            realistic_fuel_tanks: true,
            realistic_trains: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlimited_creative_relocation_is_opt_in() {
        assert!(!ServerConfig::default().unlimited_creative_relocation);
        assert!(
            !toml::from_str::<ServerConfig>("")
                .unwrap()
                .unlimited_creative_relocation
        );
        assert!(
            toml::from_str::<ServerConfig>("unlimitedCreativeRelocation = true")
                .unwrap()
                .unlimited_creative_relocation
        );
    }

    #[test]
    fn conductor_vent_length_accepts_released_and_legacy_settings() {
        for (text, expected) in [
            ("", 64),
            ("maxConductorVentLength = 0", 0),
            ("maxConductorVentLength = 4294967295", u32::MAX),
            ("[conductors]\nmaxConductorVentLength = 1", 1),
            (
                "[conductors]\nmaxConductorVentLength = 2147483647",
                2_147_483_647,
            ),
            (
                "maxConductorVentLength = 31\n[conductors]\nmaxConductorVentLength = 7",
                7,
            ),
            (
                "maxConductorVentLength = 31\n[conductors]\nwhistleRebindRate = 5",
                31,
            ),
        ] {
            assert_eq!(
                parse_config(text).unwrap().max_conductor_vent_length,
                expected,
                "{text}"
            );
        }
    }

    #[test]
    fn invalid_nested_vent_length_keeps_legacy_and_other_settings() {
        for value in [
            "0",
            "-1",
            "2147483648",
            "4294967295",
            "1.0",
            "true",
            "\"8\"",
            "[8]",
        ] {
            let nested = format!("[conductors]\nmaxConductorVentLength = {value}");
            assert_eq!(
                parse_config(&nested).unwrap().max_conductor_vent_length,
                64,
                "{value}"
            );
            let config = parse_config(&format!(
                "maxConductorVentLength = 13\nstrictCoupler = true\n{nested}"
            ))
            .unwrap();
            assert_eq!(config.max_conductor_vent_length, 13, "{value}");
            assert!(config.strict_coupler);
        }
        let config = parse_config("maxConductorVentLength = 12\nconductors = true").unwrap();
        assert_eq!(config.max_conductor_vent_length, 12);
        assert!(parse_config("maxConductorVentLength = -1").is_err());
    }
}
