//! Released chest injection: one mutually exclusive weighted roll per target.
use moddedmc_api::container_loot::LootTableAppend;
use serde::Deserialize;
use std::sync::Mutex;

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

#[derive(Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    chest_loot_enabled: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            chest_loot_enabled: true,
        }
    }
}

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
mod tests {
    use super::*;
    #[test]
    fn source_weights_and_registered_items() {
        let expected: &[(&str, &[(&str, u64)])] = &[
            ("spawn_bonus_chest", &[("backpack", 100)]),
            (
                "simple_dungeon",
                &[
                    ("backpack", 5),
                    ("copper_backpack", 3),
                    ("pickup_upgrade", 2),
                ],
            ),
            (
                "abandoned_mineshaft",
                &[
                    ("backpack", 7),
                    ("copper_backpack", 5),
                    ("iron_backpack", 3),
                    ("gold_backpack", 1),
                    ("magnet_upgrade", 2),
                ],
            ),
            (
                "desert_pyramid",
                &[
                    ("copper_backpack", 5),
                    ("iron_backpack", 3),
                    ("gold_backpack", 1),
                    ("magnet_upgrade", 2),
                ],
            ),
            (
                "shipwreck_treasure",
                &[
                    ("iron_backpack", 4),
                    ("gold_backpack", 2),
                    ("advanced_magnet_upgrade", 2),
                ],
            ),
            (
                "woodland_mansion",
                &[
                    ("iron_backpack", 4),
                    ("gold_backpack", 2),
                    ("advanced_magnet_upgrade", 2),
                ],
            ),
            (
                "nether_bridge",
                &[
                    ("iron_backpack", 5),
                    ("gold_backpack", 3),
                    ("feeding_upgrade", 2),
                ],
            ),
            (
                "bastion_treasure",
                &[
                    ("iron_backpack", 3),
                    ("gold_backpack", 5),
                    ("feeding_upgrade", 2),
                ],
            ),
            (
                "end_city_treasure",
                &[
                    ("diamond_backpack", 3),
                    ("gold_backpack", 5),
                    ("advanced_magnet_upgrade", 2),
                ],
            ),
        ];
        assert_eq!(TARGETS.len(), expected.len());
        for (name, entries) in expected {
            // The source mineshaft pool deliberately totals 102, not 100.
            let total = if *name == "abandoned_mineshaft" {
                102
            } else {
                100
            };
            assert_eq!(target(&format!("minecraft:chests/{name}")), Some(*name));
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("resources/data/sophisticatedbackpacks/loot_table/inject/chests")
                .join(format!("{name}.json"));
            let data: serde_json::Value =
                serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            let pools = data["pools"].as_array().unwrap();
            assert_eq!(pools.len(), 1);
            assert_eq!(pools[0]["rolls"], 1);
            let entries_json = pools[0]["entries"].as_array().unwrap();
            assert_eq!(
                entries_json
                    .iter()
                    .map(|v| v["weight"].as_u64().unwrap())
                    .sum::<u64>(),
                total
            );
            let actual: Vec<_> = entries_json
                .iter()
                .filter(|v| v["type"] == "minecraft:item")
                .map(|v| {
                    let id = v["name"].as_str().unwrap().strip_prefix(crate::NS).unwrap();
                    assert!(
                        crate::TIERS.iter().any(|tier| tier.0 == id)
                            || crate::UPGRADE_ITEMS.contains(&id)
                    );
                    (id, v["weight"].as_u64().unwrap())
                })
                .collect();
            assert_eq!(&actual, entries);
            assert!(
                entries_json
                    .iter()
                    .all(|v| v["type"] == "minecraft:item" || v["type"] == "minecraft:empty")
            );
            assert_eq!(
                entries_json
                    .iter()
                    .filter(|v| v["type"] == "minecraft:empty")
                    .count(),
                usize::from(entries.iter().map(|e| e.1).sum::<u64>() < 100)
            );
        }
        assert!(target("minecraft:chests/stronghold_corridor").is_none());
        assert!(target("sophisticatedbackpacks:inject/chests/simple_dungeon").is_none());
        assert!(target("other:chests/simple_dungeon").is_none());
    }

    #[test]
    fn default_enabled_and_explicit_opt_out() {
        assert!(Config::default().chest_loot_enabled);
        assert!(
            serde_json::from_str::<Config>("{}")
                .unwrap()
                .chest_loot_enabled
        );
        assert!(
            !serde_json::from_str::<Config>(r#"{"chestLootEnabled":false}"#)
                .unwrap()
                .chest_loot_enabled
        );
        assert!(serde_json::from_str::<Config>(r#"{"chestLootEnabled":0}"#).is_err());
    }
}
