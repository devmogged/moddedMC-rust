//! Quark 4.1-490 SaferCreaturesModule.onFall.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    mobs::{self, LivingFall},
};

struct Config {
    height_reduction: f32,
    protect_slimes: bool,
}

static CONFIG: OnceLock<Config> = OnceLock::new();

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let config = std::fs::read_to_string(moddedmc_api::data_dir().join("safer-creatures.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .unwrap_or_default();
    if config["enabled"] == false {
        return Ok(());
    }
    mobs::require_living_falls()?;
    let _ = CONFIG.set(Config {
        height_reduction: config["heightReduction"].as_f64().unwrap_or(5.0) as f32,
        protect_slimes: config["enableSlimeFallDamageRemoval"]
            .as_bool()
            .unwrap_or(true),
    });
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if CONFIG.get().is_some() {
        mobs::require_living_falls()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .register(registry, |kind, fall| {
                CONFIG
                    .get()
                    .map_or(fall, |config| config.adjust(kind, fall))
            })?;
    }
    Ok(())
}

impl Config {
    fn adjust(&self, kind: &str, mut fall: LivingFall) -> LivingFall {
        match kind {
            "minecraft:rabbit" => {
                fall.distance = f64::from((fall.distance as f32 - self.height_reduction).max(0.0));
            }
            "minecraft:slime" if self.protect_slimes => {
                if fall.distance as f32 > 2.0 {
                    fall.velocity_y = -2.0;
                }
                fall.distance = 0.0;
            }
            _ => {}
        }
        fall
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slime_motion_changes_only_above_two_blocks() {
        let config = Config {
            height_reduction: 5.0,
            protect_slimes: true,
        };
        let land = |distance| {
            config.adjust(
                "minecraft:slime",
                LivingFall {
                    distance,
                    velocity_y: -0.75,
                },
            )
        };
        let short = land(2.0);
        assert_eq!((short.distance, short.velocity_y), (0.0, -0.75));
        let long = land(2.01);
        assert_eq!((long.distance, long.velocity_y), (0.0, -2.0));
    }
}
