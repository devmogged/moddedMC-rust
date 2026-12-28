//! Quark 4.1-489 GoldBarsModule and Zeta's scoped fortress replacement.
use std::{fs, io::ErrorKind, sync::OnceLock};

use crate::{BlockSpec, register_pane_with_template};
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, block_physics::BlockPhysics,
    content::Content, resources, worldgen_structure_replacements,
};

const RECIPE_ADVANCEMENT: &str =
    "quark:advancement/recipes/building_blocks/building/crafting/gold_bars.json";
const GOLD_BARS: BlockSpec = BlockSpec {
    path: "gold_bars",
    display_name: "Gold Bars",
    physical: "minecraft:iron_bars",
    material_template: "minecraft:iron_bars",
    sound_from: "minecraft:iron_bars",
    map_color: "none",
    hardness: 5.0,
    blast_resistance: 6.0,
    tool_required: true,
    pillar: false,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Settings {
    enabled: bool,
    generate_in_nether_fortress: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            generate_in_nether_fortress: true,
        }
    }
}

static SETTINGS: OnceLock<Settings> = OnceLock::new();

fn parse_config(text: &str) -> Option<Settings> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let fields = value.as_object()?;
    if fields
        .keys()
        .any(|key| !matches!(key.as_str(), "enabled" | "generateInNetherFortress"))
    {
        return None;
    }
    Some(Settings {
        enabled: fields
            .get("enabled")
            .map_or(Some(true), serde_json::Value::as_bool)?,
        generate_in_nether_fortress: fields
            .get("generateInNetherFortress")
            .map_or(Some(true), serde_json::Value::as_bool)?,
    })
}

fn load_config() -> Settings {
    match fs::read_to_string(moddedmc_api::data_dir().join("gold-bars.json")) {
        Ok(text) => parse_config(&text).unwrap_or_else(|| {
            moddedmc_api::error("quark: invalid gold-bars.json; using release defaults");
            Settings::default()
        }),
        Err(error) if error.kind() == ErrorKind::NotFound => Settings::default(),
        Err(error) => {
            moddedmc_api::error(&format!(
                "quark: cannot read gold-bars.json: {error}; using release defaults"
            ));
            Settings::default()
        }
    }
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let settings = SETTINGS.get_or_init(load_config);
    if settings.enabled && settings.generate_in_nether_fortress {
        worldgen_structure_replacements::require()?;
    }
    Ok(())
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let settings = SETTINGS.get().ok_or(RegistrationError::InvalidDefinition)?;
    if !settings.enabled {
        let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        resources.disable_pack_item(registry, "quark:gold_bars")?;
        return resources.disable_pack_resource(registry, RECIPE_ADVANCEMENT);
    }
    register_pane_with_template(
        content,
        physics,
        registry,
        GOLD_BARS.path,
        GOLD_BARS.display_name,
        &GOLD_BARS,
        GOLD_BARS.physical,
    )?;
    if settings.generate_in_nether_fortress {
        worldgen_structure_replacements::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .register(
                registry,
                "minecraft:fortress",
                "minecraft:nether_brick_fence",
                "",
                "quark:gold_bars",
            )?;
    }
    Ok(())
}

#[cfg(test)]
mod resource_tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn disabled_module_excludes_its_released_recipe_advancement() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/data/quark")
            .join(RECIPE_ADVANCEMENT.strip_prefix("quark:").unwrap());
        let raw = std::fs::read_to_string(path).unwrap();
        let data: Value = serde_json::from_str(&raw).unwrap();
        let recipe = "quark:building/crafting/gold_bars";
        assert_eq!(
            data["neoforge:conditions"],
            json!([{"type": "zeta:flag", "flag": "gold_bars"}])
        );
        assert_eq!(data["parent"], json!("minecraft:recipes/root"));
        assert_eq!(
            data["criteria"]["has_the_recipe"]["conditions"]["recipe"],
            json!(recipe)
        );
        assert_eq!(
            data["criteria"]["has_the_recipe"]["trigger"],
            json!("minecraft:recipe_unlocked")
        );
        assert_eq!(data["criteria"]["test"]["trigger"], json!("minecraft:tick"));
        assert_eq!(data["requirements"], json!([["has_the_recipe", "test"]]));
        assert_eq!(data["rewards"]["recipes"], json!([recipe]));
    }
}
