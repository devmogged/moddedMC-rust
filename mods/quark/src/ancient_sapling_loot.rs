//! Ashen saplings compete in the live Sniffer and optional Ancient City loot pools.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    container_loot::{self, WeightedLootEntry, WeightedLootKind},
};

use crate::module_enabled;

const CONFIG: &str = "ancient-wood.json";
const SAPLING: &str = "quark:ancient_sapling";

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    if module_enabled(CONFIG) {
        container_loot::require()?.require_weighted_entries()?;
    }
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if !module_enabled(CONFIG) {
        return Ok(());
    }
    let loot = container_loot::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let config = std::fs::read_to_string(moddedmc_api::data_dir().join(CONFIG))
        .ok()
        .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok());
    let integer = |key, default| {
        config
            .as_ref()
            .and_then(|config| config.get(key)?.as_i64())
            .and_then(|value| i32::try_from(value).ok())
            .unwrap_or(default)
    };
    let append = |registry: &mut Registry<'_>, table, weight, quality| {
        loot.register_weighted_entry(
            registry,
            table,
            0,
            WeightedLootEntry {
                kind: WeightedLootKind::Item {
                    id: SAPLING,
                    min_count: 1,
                    max_count: 1,
                },
                weight,
                quality,
            },
        )
    };
    // The released handler adds one plain sapling entry. Its sniffer weight
    // and quality options are unused by that handler.
    append(registry, "minecraft:gameplay/sniffer_digging", 1, 0)?;
    let weight = integer("ancientCityLootWeight", 0);
    if weight > 0 {
        append(
            registry,
            "minecraft:chests/ancient_city",
            weight,
            integer("ancientCityLootQuality", 1).max(0),
        )?;
    }
    Ok(())
}
