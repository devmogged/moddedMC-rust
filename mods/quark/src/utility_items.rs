//! Vanilla item changes from Quark's UtilityRecipesModule.

use std::{fs, io::ErrorKind};

use moddedmc_api::{RegistrationError, Registry, items};

struct Config {
    compostable_toxins: bool,
    effective_dragon_breath: bool,
    torches_burn: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            compostable_toxins: true,
            effective_dragon_breath: true,
            torches_burn: true,
        }
    }
}

impl Config {
    fn parse(text: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(text).ok()?;
        let mut config = Self::default();
        for (key, value) in value.as_object()? {
            match key.as_str() {
                "compostableToxins" => config.compostable_toxins = value.as_bool()?,
                "effectiveDragonBreath" => config.effective_dragon_breath = value.as_bool()?,
                "torchesBurn" => config.torches_burn = value.as_bool()?,
                _ => return None,
            }
        }
        Some(config)
    }

    fn load() -> Self {
        let path = moddedmc_api::data_dir().join("utility-items.json");
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).unwrap_or_else(|| {
                moddedmc_api::error("quark: invalid utility-items.json; using release defaults");
                Self::default()
            }),
            Err(err) if err.kind() == ErrorKind::NotFound => Self::default(),
            Err(err) => {
                moddedmc_api::error(&format!(
                    "quark: cannot read utility-items.json: {err}; using release defaults"
                ));
                Self::default()
            }
        }
    }
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let overrides =
        items::require_vanilla_overrides().map_err(|_| RegistrationError::InvalidDefinition)?;
    let config = Config::load();
    if config.compostable_toxins {
        overrides.compost(registry, "minecraft:poisonous_potato", 0.85)?;
        overrides.compost(registry, "minecraft:rotten_flesh", 0.3)?;
    }
    if config.torches_burn {
        const TORCH_BURN_TICKS: u16 = 400;
        for torch in ["minecraft:torch", "minecraft:soul_torch"] {
            overrides.fuel(registry, torch, TORCH_BURN_TICKS)?;
        }
    }

    // The release's config-change handler clears the remainder when effectiveDragonBreath is on.
    let remainder = (!config.effective_dragon_breath).then_some("minecraft:glass_bottle");
    overrides.remainder(registry, "minecraft:dragon_breath", remainder)
}
