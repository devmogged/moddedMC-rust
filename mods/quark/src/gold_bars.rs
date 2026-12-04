//! Quark 4.1-489 GoldBarsModule and Zeta's scoped fortress replacement.
use std::{fs, io::ErrorKind, sync::OnceLock};

use crate::{BlockSpec, register_pane_with_template};
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, block_physics::BlockPhysics,
    content::Content, worldgen_structure_replacements,
};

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

static GENERATE: OnceLock<bool> = OnceLock::new();

fn parse_config(text: &str) -> Option<bool> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let fields = value.as_object()?;
    if fields.keys().any(|key| key != "generateInNetherFortress") {
        return None;
    }
    fields
        .get("generateInNetherFortress")
        .map_or(Some(true), serde_json::Value::as_bool)
}

fn load_config() -> bool {
    match fs::read_to_string(moddedmc_api::data_dir().join("gold-bars.json")) {
        Ok(text) => parse_config(&text).unwrap_or_else(|| {
            moddedmc_api::error("quark: invalid gold-bars.json; using release defaults");
            true
        }),
        Err(error) if error.kind() == ErrorKind::NotFound => true,
        Err(error) => {
            moddedmc_api::error(&format!(
                "quark: cannot read gold-bars.json: {error}; using release defaults"
            ));
            true
        }
    }
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let generate = *GENERATE.get_or_init(load_config);
    if generate {
        worldgen_structure_replacements::require()?;
    }
    Ok(())
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    register_pane_with_template(
        content,
        physics,
        registry,
        GOLD_BARS.path,
        GOLD_BARS.display_name,
        &GOLD_BARS,
        GOLD_BARS.physical,
    )?;
    if *GENERATE.get().ok_or(RegistrationError::InvalidDefinition)? {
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
mod tests {
    use super::parse_config;

    #[test]
    fn generation_is_default_enabled_and_independently_configurable() {
        assert_eq!(parse_config("{}"), Some(true));
        assert_eq!(
            parse_config(r#"{"generateInNetherFortress":true}"#),
            Some(true)
        );
        assert_eq!(
            parse_config(r#"{"generateInNetherFortress":false}"#),
            Some(false)
        );
        assert_eq!(
            parse_config(r#"{"generateInNetherFortress":"false"}"#),
            None
        );
        assert_eq!(parse_config(r#"{"unknown":false}"#), None);
    }
}
