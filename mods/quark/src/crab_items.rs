//! CrabsModule's raw and cooked legs, shell and fisherman offer.

use std::{fs, io::ErrorKind};

use moddedmc_api::{
    RegistrationError, Registry,
    items::{self, Item},
    villager_trades,
};

struct Config {
    enabled: bool,
    enable_brewing: bool,
    add_fisherman_trade: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            enable_brewing: true,
            add_fisherman_trade: true,
        }
    }
}

impl Config {
    fn load() -> Self {
        let file = moddedmc_api::data_dir().join("crabs.json");
        match fs::read_to_string(file) {
            Ok(text) => Self::parse(&text).unwrap_or_else(|| {
                moddedmc_api::error("quark: invalid crabs.json; using release defaults");
                Self::default()
            }),
            Err(error) if error.kind() == ErrorKind::NotFound => Self::default(),
            Err(error) => {
                moddedmc_api::error(&format!("quark: cannot read crabs.json: {error}"));
                Self::default()
            }
        }
    }

    fn parse(text: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(text).ok()?;
        let fields = value.as_object()?;
        let flag = |key| {
            fields
                .get(key)
                .map_or(Some(true), serde_json::Value::as_bool)
        };
        Some(Self {
            enabled: flag("enabled")?,
            enable_brewing: flag("enableBrewing")?,
            add_fisherman_trade: flag("addCrabLegToFishermanTrades")?,
        })
    }
}

const RAW: Item<'static> = Item {
    id: "quark:crab_leg",
    display_name: "Raw Crab Leg",
    carrier: "minecraft:cod",
    model: "quark:item/crab_leg",
};
const COOKED: Item<'static> = Item {
    id: "quark:cooked_crab_leg",
    display_name: "Cooked Crab Leg",
    carrier: "minecraft:cooked_cod",
    model: "quark:item/cooked_crab_leg",
};

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let config = Config::load();
    if !config.enabled {
        return Ok(());
    }
    let unavailable = |_| RegistrationError::InvalidDefinition;
    let defaults = items::require_defaults().map_err(unavailable)?;
    for (item, nutrition, modifier) in [(RAW, 1i32, 0.3f32), (COOKED, 8, 0.8)] {
        let stack = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": item.carrier,
            "components": {
                "minecraft:food": {
                    "nutrition": nutrition,
                    "saturation": nutrition as f32 * modifier * 2.0,
                    "can_always_eat": false
                }
            }
        }))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(registry, &item, &stack)?;
    }
    if config.enable_brewing {
        items::require().map_err(unavailable)?.add_item(
            registry,
            &Item {
                id: "quark:crab_shell",
                display_name: "Crab Shell",
                carrier: "minecraft:paper",
                model: "quark:item/crab_shell",
            },
        )?;
    }
    if config.add_fisherman_trade {
        villager_trades::require().map_err(unavailable)?.register(
            registry,
            &villager_trades::Trade {
                profession: "fisherman",
                level: 4,
                cost: RAW.id,
                cost_count: 4,
                result: "minecraft:emerald",
                result_count: 1,
                max_uses: 12,
                xp: 30,
                price_multiplier: 0.05,
            },
        )?;
    }
    Ok(())
}
