//! ColorRunesModule's four competing chest-pool entries (Quark 4.1-489/490).
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    container_loot::{self, ContainerLoot, WeightedLootEntry, WeightedLootKind},
};
use serde_json::Value;

use crate::module_enabled;

const CONFIG: &str = "color-runes.json";
const RUNE: &str = "quark:smithing_template_rune";
const TARGETS: [(&str, &str, i32); 4] = [
    ("minecraft:chests/simple_dungeon", "dungeonWeight", 10),
    ("minecraft:chests/nether_bridge", "netherFortressWeight", 8),
    ("minecraft:chests/jungle_temple", "jungleTempleWeight", 8),
    ("minecraft:chests/desert_pyramid", "desertTempleWeight", 8),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry {
    table: &'static str,
    weight: i32,
    quality: i32,
}

fn plan(enabled: bool, config: Option<&Value>) -> Vec<Entry> {
    if !enabled {
        return Vec::new();
    }
    let integer = |key, default| {
        config
            .and_then(|config| config.get(key)?.as_i64())
            .and_then(|number| i32::try_from(number).ok())
            .unwrap_or(default)
    };
    let quality = integer("itemQuality", 0);
    TARGETS
        .into_iter()
        .filter_map(|(table, key, default)| {
            let weight = integer(key, default);
            (weight > 0).then_some(Entry {
                table,
                weight,
                quality,
            })
        })
        .collect()
}

struct Host {
    loot: ContainerLoot,
    entries: Vec<Entry>,
}

static HOST: OnceLock<Host> = OnceLock::new();

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let enabled = module_enabled(CONFIG);
    let config = if enabled {
        std::fs::read_to_string(moddedmc_api::data_dir().join(CONFIG))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    } else {
        None
    };
    let entries = plan(enabled, config.as_ref());
    if !entries.is_empty() {
        let loot = container_loot::require()?;
        loot.require_weighted_entries()?;
        let _ = HOST.set(Host { loot, entries });
    }
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if let Some(host) = HOST.get() {
        for entry in &host.entries {
            host.loot.register_weighted_entry(
                registry,
                entry.table,
                0,
                WeightedLootEntry {
                    kind: WeightedLootKind::Item {
                        id: RUNE,
                        min_count: 1,
                        max_count: 1,
                    },
                    weight: entry.weight,
                    quality: entry.quality,
                },
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Entry, plan};
    use serde_json::json;

    #[test]
    fn release_defaults_target_four_chests() {
        let entries = plan(true, None);
        assert_eq!(
            entries,
            [
                Entry {
                    table: "minecraft:chests/simple_dungeon",
                    weight: 10,
                    quality: 0,
                },
                Entry {
                    table: "minecraft:chests/nether_bridge",
                    weight: 8,
                    quality: 0,
                },
                Entry {
                    table: "minecraft:chests/jungle_temple",
                    weight: 8,
                    quality: 0,
                },
                Entry {
                    table: "minecraft:chests/desert_pyramid",
                    weight: 8,
                    quality: 0,
                },
            ]
        );
        assert!(plan(false, None).is_empty());
    }

    #[test]
    fn nonpositive_weights_do_not_append_and_quality_stays_signed() {
        let config = json!({
            "dungeonWeight": 0,
            "netherFortressWeight": -5,
            "jungleTempleWeight": 4,
            "desertTempleWeight": 6,
            "itemQuality": -3,
        });
        assert_eq!(
            plan(true, Some(&config)),
            [
                Entry {
                    table: "minecraft:chests/jungle_temple",
                    weight: 4,
                    quality: -3,
                },
                Entry {
                    table: "minecraft:chests/desert_pyramid",
                    weight: 6,
                    quality: -3,
                },
            ]
        );
        assert!(plan(false, Some(&config)).is_empty());
        let all_disabled = json!({
            "dungeonWeight": 0,
            "netherFortressWeight": -1,
            "jungleTempleWeight": 0,
            "desertTempleWeight": -9,
        });
        assert!(plan(true, Some(&all_disabled)).is_empty());
    }

    #[test]
    fn malformed_and_out_of_range_numbers_use_per_key_defaults() {
        let config = json!({
            "dungeonWeight": "0",
            "netherFortressWeight": 2147483648i64,
            "jungleTempleWeight": 1.5,
            "desertTempleWeight": 2,
            "itemQuality": -2147483649i64,
            "unrelated": false,
        });
        let entries = plan(true, Some(&config));
        assert_eq!(
            entries.iter().map(|entry| entry.weight).collect::<Vec<_>>(),
            [10, 8, 8, 2]
        );
        assert!(entries.iter().all(|entry| entry.quality == 0));
        let wide = json!({"dungeonWeight": i32::MAX, "itemQuality": i32::MIN});
        let entries = plan(true, Some(&wide));
        assert_eq!(entries[0].weight, i32::MAX);
        assert!(entries.iter().all(|entry| entry.quality == i32::MIN));
    }
}
