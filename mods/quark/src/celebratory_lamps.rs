//! Configurable emission from Quark 4.1-489 CelebratoryLampsModule.
use std::{fs, io::ErrorKind, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, block_light, block_physics::BlockPhysics,
    content::Content, resources,
};

use crate::{STONE_BRICK_LAMP, STONE_LAMP, register_solid};

const DEFAULT_LIGHT: u8 = 15;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Settings {
    enabled: bool,
    light: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            light: DEFAULT_LIGHT,
        }
    }
}

static SETTINGS: OnceLock<Settings> = OnceLock::new();

fn parse(text: &str) -> Option<Settings> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let mut settings = Settings::default();
    for (key, value) in value.as_object()? {
        match key.as_str() {
            "enabled" => settings.enabled = value.as_bool()?,
            "lightLevel" => {
                settings.light = u8::try_from(value.as_u64()?).ok().filter(|v| *v <= 15)?;
            }
            _ => return None,
        }
    }
    Some(settings)
}

fn load() -> Settings {
    match fs::read_to_string(moddedmc_api::data_dir().join("celebratory-lamps.json")) {
        Ok(text) => parse(&text).unwrap_or_else(|| {
            moddedmc_api::error("quark: invalid celebratory-lamps.json; using release defaults");
            Settings::default()
        }),
        Err(err) if err.kind() == ErrorKind::NotFound => Settings::default(),
        Err(err) => {
            moddedmc_api::error(&format!(
                "quark: cannot read celebratory-lamps.json: {err}; using release defaults"
            ));
            Settings::default()
        }
    }
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    if SETTINGS.get_or_init(load).enabled {
        block_light::require()?;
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
        for id in ["quark:stone_lamp", "quark:stone_brick_lamp"] {
            resources.disable_pack_item(registry, id)?;
        }
        return Ok(());
    }
    register_solid(content, physics, registry, &STONE_LAMP)?;
    register_solid(content, physics, registry, &STONE_BRICK_LAMP)?;
    let light = block_light::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for id in ["quark:stone_lamp", "quark:stone_brick_lamp"] {
        light.set_emission(registry, id, settings.light)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_default_and_valid_light_range() {
        assert_eq!(parse("{}"), Some(Settings::default()));
        for light in [0, 14, 15] {
            assert_eq!(
                parse(&format!(r#"{{"lightLevel":{light}}}"#)),
                Some(Settings {
                    light,
                    ..Settings::default()
                })
            );
        }
        assert_eq!(
            parse(r#"{"enabled":false,"lightLevel":14}"#),
            Some(Settings {
                enabled: false,
                light: 14
            })
        );
        for invalid in [
            r#"{"lightLevel":16}"#,
            r#"{"lightLevel":-1}"#,
            r#"{"lightLevel":"7"}"#,
            r#"{"enabled":"false"}"#,
            r#"{"unknown":1}"#,
        ] {
            assert_eq!(parse(invalid), None);
        }
    }
}
