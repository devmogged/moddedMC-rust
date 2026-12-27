use std::{fs, io::ErrorKind, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    native_block_rules::{self, SupportCheck},
};
use serde_json::Value;

use crate::release_settings::JsonImprovedSponges;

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
    if sponge.enabled {
        let (distance, blocks) = sponge.limits();
        rules.sponge_limits(registry, distance, blocks)?;
    }
    Ok(())
}

pub(crate) fn place_on_water() -> bool {
    let config = sponge_config();
    config.enabled && config.settings.enable_placing_on_water
}

struct SpongeConfig {
    enabled: bool,
    settings: JsonImprovedSponges,
}

impl SpongeConfig {
    fn from_value(value: &Value) -> Self {
        Self {
            enabled: value.get("enabled").and_then(Value::as_bool) != Some(false),
            settings: JsonImprovedSponges::read_value(value),
        }
    }

    fn limits(&self) -> (u8, u16) {
        (
            self.settings
                .maximum_crawl_distance
                .clamp(i64::from(VANILLA_CRAWL_DISTANCE), i64::from(u8::MAX)) as u8,
            self.settings
                .maximum_water_drain
                .clamp(i64::from(VANILLA_DRAIN_LIMIT), i64::from(u16::MAX)) as u16,
        )
    }
}

fn sponge_config() -> &'static SpongeConfig {
    static CONFIG: OnceLock<SpongeConfig> = OnceLock::new();
    CONFIG.get_or_init(|| SpongeConfig::from_value(&read_sponge_config()))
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

#[cfg(test)]
mod generated_sponge_tests {
    use super::*;
    use crate::release_settings::{
        ENABLE_PLACING_ON_WATER, MAXIMUM_CRAWL_DISTANCE, MAXIMUM_WATER_DRAIN,
    };

    #[test]
    fn generated_sponge_preserves_per_field_fallback_signed_clamps_and_enabled() {
        for value in [
            Value::Null,
            serde_json::json!({}),
            serde_json::json!([]),
            serde_json::json!({"enabled": false, "enablePlacingOnWater": true}),
            serde_json::json!({"enabled": "false", "enablePlacingOnWater": false}),
            serde_json::json!({"maximumCrawlDistance": -8, "maximumWaterDrain": -1}),
            serde_json::json!({"maximumCrawlDistance": 500, "maximumWaterDrain": 100_000}),
            serde_json::json!({"maximumCrawlDistance": 6, "maximumWaterDrain": 65535}),
            serde_json::json!({"maximumCrawlDistance": 12.0, "maximumWaterDrain": "99"}),
            serde_json::json!({"maximumCrawlDistance": u64::MAX, "maximumWaterDrain": null}),
            serde_json::json!({"enablePlacingOnWater": 1, "unrelated": true}),
        ] {
            let enabled = value.get("enabled").and_then(Value::as_bool) != Some(false);
            let distance = value
                .get("maximumCrawlDistance")
                .and_then(Value::as_i64)
                .unwrap_or(i64::from(MAXIMUM_CRAWL_DISTANCE))
                .clamp(i64::from(VANILLA_CRAWL_DISTANCE), i64::from(u8::MAX))
                as u8;
            let blocks = value
                .get("maximumWaterDrain")
                .and_then(Value::as_i64)
                .unwrap_or(i64::from(MAXIMUM_WATER_DRAIN))
                .clamp(i64::from(VANILLA_DRAIN_LIMIT), i64::from(u16::MAX))
                as u16;
            let place = enabled
                && value
                    .get("enablePlacingOnWater")
                    .and_then(Value::as_bool)
                    .unwrap_or(ENABLE_PLACING_ON_WATER);
            let actual = SpongeConfig::from_value(&value);
            assert_eq!(actual.enabled, enabled);
            assert_eq!(actual.limits(), (distance, blocks));
            assert_eq!(
                actual.enabled && actual.settings.enable_placing_on_water,
                place
            );
        }
    }
}
