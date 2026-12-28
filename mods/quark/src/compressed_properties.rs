//! The non-visual properties of CompressedBlocksModule in Quark 4.1-489.
use std::{fs, io::ErrorKind, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, block_fire, block_light, items,
};

#[derive(Debug, PartialEq, Eq)]
struct Config {
    enabled: bool,
    blaze_lantern: bool,
    burns_forever: bool,
    charcoal_fuel: i32,
    blaze_fuel: i32,
    stick_fuel: i32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            blaze_lantern: true,
            burns_forever: true,
            charcoal_fuel: 16_000,
            blaze_fuel: 24_000,
            stick_fuel: 900,
        }
    }
}

impl Config {
    fn parse(text: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(text).ok()?;
        let mut config = Self::default();
        for (key, value) in value.as_object()? {
            let ticks = || {
                i32::try_from(value.as_i64()?)
                    .ok()
                    .filter(|ticks| *ticks >= 0)
            };
            match key.as_str() {
                "enabled" => config.enabled = value.as_bool()?,
                "enableBlazeLantern" => config.blaze_lantern = value.as_bool()?,
                "burnsForever" => config.burns_forever = value.as_bool()?,
                "charcoalBlockFuelTime" => config.charcoal_fuel = ticks()?,
                "blazeLanternFuelTime" => config.blaze_fuel = ticks()?,
                "stickBlockFuelTime" => config.stick_fuel = ticks()?,
                _ => return None,
            }
        }
        Some(config)
    }

    fn load() -> Self {
        let path = moddedmc_api::data_dir().join("compressed-blocks.json");
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).unwrap_or_else(|| {
                moddedmc_api::error(
                    "quark: invalid compressed-blocks.json; using release defaults",
                );
                Self::default()
            }),
            Err(err) if err.kind() == ErrorKind::NotFound => Self::default(),
            Err(err) => {
                moddedmc_api::error(&format!(
                    "quark: cannot read compressed-blocks.json: {err}; using release defaults"
                ));
                Self::default()
            }
        }
    }
}

static CONFIG: OnceLock<Config> = OnceLock::new();

pub(crate) fn blaze_lantern_enabled() -> bool {
    let config = CONFIG.get_or_init(Config::load);
    config.enabled && config.blaze_lantern
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    block_fire::require()?;
    block_light::require()?;
    items::require_block_defaults()?;
    items::require_compostability()?;
    CONFIG.get_or_init(Config::load);
    Ok(())
}

// Zeta's flammable blocks override burn chance. Their inherited IZetaBlock
// spread odds are 5 for wood and 30 for wool. Bonded leather/hide use the
// ordinary ZetaBlock wool defaults (30 spread, 60 burn) and ignite by lava.
const FLAMMABLE: &[(&str, u16, u16)] = &[
    ("quark:sugar_cane_block", 5, 200),
    ("quark:cactus_block", 5, 50),
    ("quark:chorus_fruit_block", 5, 10),
    ("quark:stick_block", 5, 300),
    ("quark:golden_apple_crate", 5, 150),
    ("quark:apple_crate", 5, 150),
    ("quark:potato_crate", 5, 150),
    ("quark:carrot_crate", 5, 150),
    ("quark:golden_carrot_crate", 5, 150),
    ("quark:beetroot_crate", 5, 150),
    ("quark:cocoa_beans_sack", 30, 150),
    ("quark:nether_wart_sack", 30, 150),
    ("quark:gunpowder_sack", 30, 150),
    ("quark:berry_sack", 30, 150),
    ("quark:glowberry_sack", 30, 150),
    ("quark:bonded_leather", 30, 60),
    ("quark:bonded_rabbit_hide", 30, 60),
];

const COMPOSTABLE: &[&str] = &[
    "quark:sugar_cane_block",
    "quark:cactus_block",
    "quark:apple_crate",
    "quark:potato_crate",
    "quark:carrot_crate",
    "quark:beetroot_crate",
    "quark:cocoa_beans_sack",
    "quark:nether_wart_sack",
    "quark:berry_sack",
    "quark:glowberry_sack",
];

fn fuel_defaults(ticks: i32) -> Result<Vec<u8>, RegistrationError> {
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper",
        "count": 1i32,
        "components": {"minecraft:cooking_fuel": {"burn_time": ticks}}
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let unavailable = |_| RegistrationError::InvalidDefinition;
    let fire = block_fire::require().map_err(unavailable)?;
    let light = block_light::require().map_err(unavailable)?;
    let fuel = items::require_block_defaults().map_err(unavailable)?;
    let compost = items::require_compostability().map_err(unavailable)?;
    let config = CONFIG.get().ok_or(RegistrationError::InvalidDefinition)?;

    for &(id, spread, burn) in FLAMMABLE {
        fire.set(registry, id, spread, burn, true, false)?;
    }
    for id in ["quark:charcoal_block", "quark:blaze_lantern"] {
        fire.set(registry, id, 0, 0, false, config.burns_forever)?;
    }
    light.set_emission(registry, "quark:glowberry_sack", 14)?;
    light.set_emission(registry, "quark:blaze_lantern", 15)?;
    for &id in COMPOSTABLE {
        compost.register(registry, id, 1.0)?;
    }
    for (id, ticks) in [
        ("quark:charcoal_block", config.charcoal_fuel),
        ("quark:blaze_lantern", config.blaze_fuel),
        ("quark:stick_block", config.stick_fuel),
    ] {
        if ticks == 0 {
            continue;
        }
        let defaults = fuel_defaults(ticks)?;
        fuel.set(registry, id, &defaults)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_nonnegative_fuel_values_preserve_other_settings() {
        let config = Config::parse(
            r#"{"enabled":false,"enableBlazeLantern":false,"burnsForever":false,"charcoalBlockFuelTime":72000,"blazeLanternFuelTime":2147483647,"stickBlockFuelTime":0}"#,
        )
        .unwrap();
        assert_eq!(
            config,
            Config {
                enabled: false,
                blaze_lantern: false,
                burns_forever: false,
                charcoal_fuel: 72_000,
                blaze_fuel: i32::MAX,
                stick_fuel: 0,
            }
        );
        assert_eq!(Config::parse("{}"), Some(Config::default()));
        for field in [
            "charcoalBlockFuelTime",
            "blazeLanternFuelTime",
            "stickBlockFuelTime",
        ] {
            for value in ["-1", "2147483648", "5.5", "null", r#""72000""#] {
                assert!(Config::parse(&format!(r#"{{"{field}":{value}}}"#)).is_none());
            }
        }
    }

    #[test]
    fn fuel_component_keeps_the_exact_signed_int_payload() {
        for ticks in [1, 65_535, 65_536, 72_000, i32::MAX] {
            let bytes = fuel_defaults(ticks).unwrap();
            let value = fastnbt::from_bytes::<fastnbt::Value>(&bytes).unwrap();
            assert_eq!(
                value,
                fastnbt::nbt!({
                    "id": "minecraft:paper",
                    "count": 1i32,
                    "components": {"minecraft:cooking_fuel": {"burn_time": ticks}}
                })
            );
        }
    }
}
