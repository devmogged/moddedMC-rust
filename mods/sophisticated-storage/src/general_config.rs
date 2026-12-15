//! Server settings shared by the controller, limited barrels and packing.
use std::sync::OnceLock;

use crate::release_settings;

#[derive(Clone, Copy)]
pub(crate) struct GeneralConfig {
    pub(crate) controller_range: u32,
    pub(crate) count_dyeing: bool,
    pub(crate) too_many_item_entity_drops: u64,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            controller_range: release_settings::CONTROLLER_RANGE,
            count_dyeing: release_settings::LIMITED_BARREL_COUNT_DYEING_ENABLED,
            too_many_item_entity_drops: release_settings::TOO_MANY_ITEM_ENTITY_DROPS,
        }
    }
}

impl GeneralConfig {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let object = json.as_object()?;
        let defaults = Self::default();
        let controller_range = match object.get("controllerRange") {
            None => defaults.controller_range,
            Some(value) => u32::try_from(value.as_u64()?).ok()?,
        };
        if !(4..=64).contains(&controller_range) {
            return None;
        }
        let count_dyeing = match object.get("limitedBarrelCountDyeingEnabled") {
            None => defaults.count_dyeing,
            Some(value) => value.as_bool()?,
        };
        let too_many_item_entity_drops = match object.get("tooManyItemEntityDrops") {
            None => defaults.too_many_item_entity_drops,
            Some(value) => value.as_u64()?,
        };
        if too_many_item_entity_drops > 1000 {
            return None;
        }
        Some(Self {
            controller_range,
            count_dyeing,
            too_many_item_entity_drops,
        })
    }
}

static CONFIG: OnceLock<GeneralConfig> = OnceLock::new();
static DROP_PACKED: OnceLock<bool> = OnceLock::new();

fn parse_drop_packed(bytes: &[u8]) -> Option<bool> {
    let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    match json.as_object()?.get("dropPacked") {
        None => Some(false),
        Some(value) => value.as_bool(),
    }
}

pub(crate) fn drop_packed() -> bool {
    DROP_PACKED.get().copied().unwrap_or(false)
}

pub(crate) fn configure() {
    DROP_PACKED.get_or_init(
        || match std::fs::read(moddedmc_api::data_dir().join("common.json")) {
            Ok(bytes) => parse_drop_packed(&bytes).unwrap_or_else(|| {
                moddedmc_api::warn("Storage: invalid common.json; using release defaults");
                false
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(_) => {
                moddedmc_api::warn("Storage: cannot read common.json; using release defaults");
                false
            }
        },
    );
    CONFIG.get_or_init(
        || match std::fs::read(moddedmc_api::data_dir().join("general.json")) {
            Ok(bytes) => GeneralConfig::parse(&bytes).unwrap_or_else(|| {
                moddedmc_api::warn("Storage: invalid general.json; using release defaults");
                GeneralConfig::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => GeneralConfig::default(),
            Err(_) => {
                moddedmc_api::warn("Storage: cannot read general.json; using release defaults");
                GeneralConfig::default()
            }
        },
    );
}

pub(crate) fn get() -> GeneralConfig {
    CONFIG.get().copied().unwrap_or_default()
}
