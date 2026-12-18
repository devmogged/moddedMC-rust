use std::{fs, io::ErrorKind, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    native_block_rules::{self, SupportCheck},
};
use serde_json::Value;

use crate::release_settings::{
    ENABLE_PLACING_ON_WATER, MAXIMUM_CRAWL_DISTANCE, MAXIMUM_WATER_DRAIN,
};

const SPONGE_CONFIG: &str = "improved-sponges.json";
const VANILLA_DRAIN_LIMIT: u16 = 64;
const VANILLA_CRAWL_DISTANCE: u8 = 6;

pub fn require() -> Result<(), InterfaceUnavailable> {
    native_block_rules::require_survival().map(|_| ())
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let rules =
        native_block_rules::require_survival().map_err(|_| RegistrationError::InvalidDefinition)?;
    if crate::module_enabled("magma-keeps-concrete-powder.json") {
        rules.support(
            registry,
            SupportCheck::ConcreteHardening,
            "minecraft:magma_block",
            false,
        )?;
    }
    if crate::module_enabled("coral-on-cactus.json") {
        for check in [
            SupportCheck::FloorCoralMoisture,
            SupportCheck::FloorCoralSurvival,
        ] {
            rules.support(registry, check, "minecraft:cactus", true)?;
        }
    }
    let sponge = sponge_config();
    if sponge.get("enabled").and_then(Value::as_bool) != Some(false) {
        let distance = sponge
            .get("maximumCrawlDistance")
            .and_then(Value::as_i64)
            .unwrap_or(i64::from(MAXIMUM_CRAWL_DISTANCE))
            .clamp(i64::from(VANILLA_CRAWL_DISTANCE), i64::from(u8::MAX));
        let blocks = sponge
            .get("maximumWaterDrain")
            .and_then(Value::as_i64)
            .unwrap_or(i64::from(MAXIMUM_WATER_DRAIN))
            .clamp(i64::from(VANILLA_DRAIN_LIMIT), i64::from(u16::MAX));
        rules.sponge_limits(registry, distance as u8, blocks as u16)?;
    }
    Ok(())
}

pub(crate) fn place_on_water() -> bool {
    let config = sponge_config();
    config.get("enabled").and_then(Value::as_bool) != Some(false)
        && config
            .get("enablePlacingOnWater")
            .and_then(Value::as_bool)
            .unwrap_or(ENABLE_PLACING_ON_WATER)
}

fn sponge_config() -> &'static Value {
    static CONFIG: OnceLock<Value> = OnceLock::new();
    CONFIG.get_or_init(read_sponge_config)
}

fn read_sponge_config() -> Value {
    match fs::read_to_string(moddedmc_api::data_dir().join(SPONGE_CONFIG)) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .ok()
            .filter(Value::is_object)
            .unwrap_or_else(|| {
                moddedmc_api::error(&format!(
                    "quark: invalid {SPONGE_CONFIG}; using release defaults"
                ));
                Value::Null
            }),
        Err(error) if error.kind() == ErrorKind::NotFound => Value::Null,
        Err(error) => {
            moddedmc_api::error(&format!(
                "quark: cannot read {SPONGE_CONFIG}: {error}; using release defaults"
            ));
            Value::Null
        }
    }
}
