//! Vanilla item changes from Quark's UtilityRecipesModule.

use std::{fs, io::ErrorKind};

use moddedmc_api::{RegistrationError, Registry, items, resources};

use crate::utility_recipe_flags::{DEPENDENT_RECIPES, RECIPES};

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
    if !register_recipe_options(registry)? {
        return Ok(());
    }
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

fn register_recipe_options(registry: &mut Registry<'_>) -> Result<bool, RegistrationError> {
    let path = moddedmc_api::data_dir().join("utility-recipes.json");
    let options = match fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(value) if value.is_object() => value,
            _ => {
                moddedmc_api::error("quark: invalid utility-recipes.json; using release defaults");
                serde_json::Value::Null
            }
        },
        Err(err) if err.kind() == ErrorKind::NotFound => serde_json::Value::Null,
        Err(err) => {
            moddedmc_api::error(&format!(
                "quark: cannot read utility-recipes.json: {err}; using release defaults"
            ));
            serde_json::Value::Null
        }
    };
    let enabled = |key| {
        options
            .get(key)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true)
    };
    let module_enabled = enabled("enabled");
    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for &(option, files) in RECIPES {
        if !module_enabled || !enabled(option) {
            for file in files {
                resources.disable_pack_resource(registry, file)?;
            }
        }
    }
    for &(option, module, recipe) in DEPENDENT_RECIPES {
        if !module_enabled || !enabled(option) || !crate::module_enabled(module) {
            resources.disable_pack_resource(registry, &format!("quark:recipe/{recipe}.json"))?;
            resources.disable_pack_resource(
                registry,
                &format!("quark:advancement/recipes/misc/{recipe}.json"),
            )?;
        }
    }
    Ok(module_enabled)
}
