use std::{fs, io::Read, sync::LazyLock};

use serde::Deserialize;

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct ServerConfig {
    pub(super) semaphores: Semaphores,
    pub(super) realism: Realism,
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
