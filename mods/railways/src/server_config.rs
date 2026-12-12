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

pub(super) static CONFIG: LazyLock<ServerConfig> = LazyLock::new(|| {
    let Ok(file) = fs::File::open("config/railways-server.toml") else {
        return ServerConfig::default();
    };
    let mut text = String::new();
    if file.take(64 * 1024).read_to_string(&mut text).is_err() {
        return ServerConfig::default();
    }
    match toml::from_str::<ServerConfig>(&text) {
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
}
