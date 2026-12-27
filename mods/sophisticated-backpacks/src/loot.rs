//! Released chest injection: one mutually exclusive weighted roll per target.
use moddedmc_api::container_loot::LootTableAppend;
use std::sync::Mutex;

use crate::release_settings::JsonLootConfig as Config;

const TARGETS: &[&str] = &[
    "spawn_bonus_chest",
    "simple_dungeon",
    "abandoned_mineshaft",
    "desert_pyramid",
    "shipwreck_treasure",
    "woodland_mansion",
    "nether_bridge",
    "bastion_treasure",
    "end_city_treasure",
];

static CONFIG: Mutex<Option<(u64, Config)>> = Mutex::new(None);

fn enabled() -> bool {
    let generation = moddedmc_api::resources::require().map_or(0, |r| r.generation());
    let mut config = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((current, value)) = *config
        && current == generation
    {
        return value.chest_loot_enabled;
    }
    let path = moddedmc_api::data_dir().join("loot.json");
    let value = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<Config>(&bytes).unwrap_or_else(|error| {
            moddedmc_api::warn(&format!(
                "Backpacks: invalid loot.json: {error}; using release defaults"
            ));
            Config::default()
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Config::default(),
        Err(error) => {
            moddedmc_api::warn(&format!(
                "Backpacks: cannot read loot.json: {error}; using release defaults"
            ));
            Config::default()
        }
    };
    *config = Some((generation, value));
    value.chest_loot_enabled
}

fn target(key: &str) -> Option<&str> {
    let chest = key.strip_prefix("minecraft:chests/")?;
    TARGETS.contains(&chest).then_some(chest)
}

pub(crate) fn tables(key: &str) -> Vec<LootTableAppend> {
    let Some(chest) = target(key) else {
        return Vec::new();
    };
    if !enabled() {
        return Vec::new();
    }
    vec![LootTableAppend {
        table: format!("sophisticatedbackpacks:inject/chests/{chest}"),
        inherit_modifiers: false,
    }]
}

#[cfg(test)]
mod generated_loot_config_tests {
    use super::*;

    #[test]
    fn generated_loot_config_retains_reload_input_behavior() -> Result<(), serde_json::Error> {
        let default: Config = serde_json::from_str("{}")?;
        assert!(default.chest_loot_enabled);
        let selected: Config = serde_json::from_str(r#"{"chestLootEnabled":false,"other":1}"#)?;
        assert!(!selected.chest_loot_enabled);
        assert!(serde_json::from_str::<Config>(r#"{"chestLootEnabled":1}"#).is_err());
        assert!(
            serde_json::from_str::<Config>(
                r#"{"chestLootEnabled":true,"chestLootEnabled":false}"#
            )
            .is_err()
        );
        Ok(())
    }
}
