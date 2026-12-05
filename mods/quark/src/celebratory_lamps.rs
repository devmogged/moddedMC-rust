//! Configurable emission from Quark 4.1-489 CelebratoryLampsModule.
use std::{fs, io::ErrorKind, sync::OnceLock};

use moddedmc_api::{InterfaceUnavailable, RegistrationError, Registry, block_light};

const DEFAULT_LIGHT: u8 = 15;
static LIGHT: OnceLock<u8> = OnceLock::new();

fn parse(text: &str) -> Option<u8> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let mut light = DEFAULT_LIGHT;
    for (key, value) in value.as_object()? {
        if key != "lightLevel" {
            return None;
        }
        light = u8::try_from(value.as_u64()?).ok().filter(|v| *v <= 15)?;
    }
    Some(light)
}

fn load() -> u8 {
    match fs::read_to_string(moddedmc_api::data_dir().join("celebratory-lamps.json")) {
        Ok(text) => parse(&text).unwrap_or_else(|| {
            moddedmc_api::error("quark: invalid celebratory-lamps.json; using release defaults");
            DEFAULT_LIGHT
        }),
        Err(err) if err.kind() == ErrorKind::NotFound => DEFAULT_LIGHT,
        Err(err) => {
            moddedmc_api::error(&format!(
                "quark: cannot read celebratory-lamps.json: {err}; using release defaults"
            ));
            DEFAULT_LIGHT
        }
    }
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    block_light::require()?;
    let _ = LIGHT.set(load());
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let light = block_light::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let emission = *LIGHT.get().ok_or(RegistrationError::InvalidDefinition)?;
    for id in ["quark:stone_lamp", "quark:stone_brick_lamp"] {
        light.set_emission(registry, id, emission)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_default_and_valid_light_range() {
        assert_eq!(parse("{}"), Some(15));
        assert_eq!(parse(r#"{"lightLevel":0}"#), Some(0));
        assert_eq!(parse(r#"{"lightLevel":14}"#), Some(14));
        assert_eq!(parse(r#"{"lightLevel":15}"#), Some(15));
        for invalid in [
            r#"{"lightLevel":16}"#,
            r#"{"lightLevel":-1}"#,
            r#"{"lightLevel":"7"}"#,
            r#"{"unknown":1}"#,
        ] {
            assert_eq!(parse(invalid), None);
        }
    }
}
