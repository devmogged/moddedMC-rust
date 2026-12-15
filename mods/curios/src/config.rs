//! Server options and the common slot list from CuriosConfig.
use std::{io::ErrorKind, sync::OnceLock};

use serde::Deserialize;

use crate::{release_settings, slots::SlotEntry};

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Config {
    pub menu: Menu,
    keep_curios: KeepCurios,
    slots: Vec<String>,
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Menu {
    pub minimum_columns: usize,
    pub max_slots_per_page: usize,
}

impl Default for Menu {
    fn default() -> Self {
        Self {
            minimum_columns: release_settings::MINIMUM_COLUMNS,
            max_slots_per_page: release_settings::MAX_SLOTS_PER_PAGE,
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
enum KeepCurios {
    #[default]
    Default,
    On,
    Off,
}

impl Config {
    pub fn keep(&self, gamerule: bool) -> bool {
        match self.keep_curios {
            KeepCurios::Default => gamerule,
            KeepCurios::On => true,
            KeepCurios::Off => false,
        }
    }

    pub fn entries(&self) -> impl Iterator<Item = (String, SlotEntry)> + '_ {
        self.slots.iter().filter_map(|line| {
            let slot = SlotEntry::from_config(line);
            if slot.is_none() {
                moddedmc_api::warn("Curios: ignoring invalid slot entry in curios.json");
            }
            slot
        })
    }

    fn read() -> Self {
        let bytes = match std::fs::read(moddedmc_api::data_dir().join("curios.json")) {
            Ok(bytes) => bytes,
            Err(err) => {
                if err.kind() != ErrorKind::NotFound {
                    moddedmc_api::warn(
                        "Curios: unable to read curios.json, using release defaults",
                    );
                }
                return Self::default();
            }
        };
        let Ok(mut config) = serde_json::from_slice::<Self>(&bytes) else {
            moddedmc_api::warn("Curios: invalid curios.json, using release defaults");
            return Self::default();
        };
        if !(1..=8).contains(&config.menu.minimum_columns)
            || !(1..=48).contains(&config.menu.max_slots_per_page)
        {
            moddedmc_api::warn("Curios: invalid menu bounds, using release menu defaults");
            config.menu = Menu::default();
        }
        config
    }
}

pub(crate) fn get() -> &'static Config {
    static CONFIG: OnceLock<Config> = OnceLock::new();
    CONFIG.get_or_init(Config::read)
}
