//! Server options and the common slot list from CuriosConfig.
use std::{io::ErrorKind, sync::OnceLock};

use serde::Deserialize;

use crate::{release_settings::JsonMenu as Menu, slots::SlotEntry};

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Config {
    pub menu: Menu,
    keep_curios: KeepCurios,
    slots: Vec<String>,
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
        if !config.menu.valid() {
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

#[cfg(test)]
mod generated_menu_tests {
    use super::*;

    #[test]
    fn generated_menu_preserves_defaults_and_outer_admission() -> Result<(), serde_json::Error> {
        let default: Config = serde_json::from_str("{}")?;
        assert_eq!(default.menu.minimum_columns, 1);
        assert_eq!(default.menu.max_slots_per_page, 48);
        assert!(default.menu.valid());
        let selected: Config = serde_json::from_str(
            r#"{"menu":{"minimumColumns":8,"maxSlotsPerPage":1},"keepCurios":"ON"}"#,
        )?;
        assert_eq!(selected.menu.minimum_columns, 8);
        assert_eq!(selected.menu.max_slots_per_page, 1);
        assert!(selected.menu.valid());
        assert!(selected.keep(false));
        let bad_bounds: Config =
            serde_json::from_str(r#"{"menu":{"minimumColumns":9},"keepCurios":"ON"}"#)?;
        assert!(!bad_bounds.menu.valid());
        assert!(bad_bounds.keep(false)); // The existing reader resets only this menu.
        for bad in [
            r#"{"menu":{"minimumColumns":true}}"#,
            r#"{"menu":{"unknown":1}}"#,
            r#"{"menu":{"minimumColumns":1,"minimumColumns":2}}"#,
        ] {
            assert!(serde_json::from_str::<Config>(bad).is_err());
        }
        Ok(())
    }
}
