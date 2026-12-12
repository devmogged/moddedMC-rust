//! Quark 4.1-490 PigLittersModule.
use std::sync::OnceLock;

use moddedmc_api::{InterfaceUnavailable, RegistrationError, Registry, mobs};

struct Config {
    base: [u32; 2],
    bonus: Option<[u32; 2]>,
}

static CONFIG: OnceLock<Config> = OnceLock::new();

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let config = std::fs::read_to_string(moddedmc_api::data_dir().join("pig-litters.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .unwrap_or_default();
    if config["enabled"] == false {
        return Ok(());
    }
    mobs::require_pig_litters()?;
    let count = |key: &str, default: u32| {
        config[key]
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(default)
    };
    let _ = CONFIG.set(Config {
        base: [
            count("minPigLitterSize", 2).max(1),
            count("maxPigLitterSize", 3).max(1),
        ],
        bonus: (config["pigsEatGoldenCarrots"] != false).then(|| {
            [
                count("minGoldenCarrotBoost", 0),
                count("maxGoldenCarrotBoost", 2),
            ]
        }),
    });
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if let Some(config) = CONFIG.get() {
        mobs::require_pig_litters()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .set_litter(registry, config.base, config.bonus)?;
    }
    Ok(())
}
