//! ThatchBlock's configurable fallOn multiplier from Quark 4.1-489.
use std::{fs, io::ErrorKind, sync::OnceLock};

use moddedmc_api::{InterfaceUnavailable, RegistrationError, Registry, block_physics};

const DEFAULT: f32 = 0.5;
static MULTIPLIER: OnceLock<f32> = OnceLock::new();

fn parse(text: &str) -> Option<f32> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let mut multiplier = DEFAULT;
    for (key, value) in value.as_object()? {
        if key != "fallDamageMultiplier" {
            return None;
        }
        let value = value.as_f64()?;
        if !(0.0..=1.0).contains(&value) {
            return None;
        }
        multiplier = value as f32;
    }
    Some(multiplier)
}

fn load() -> f32 {
    match fs::read_to_string(moddedmc_api::data_dir().join("thatch.json")) {
        Ok(text) => parse(&text).unwrap_or_else(|| {
            moddedmc_api::error("quark: invalid thatch.json; using release defaults");
            DEFAULT
        }),
        Err(err) if err.kind() == ErrorKind::NotFound => DEFAULT,
        Err(err) => {
            moddedmc_api::error(&format!(
                "quark: cannot read thatch.json: {err}; using release defaults"
            ));
            DEFAULT
        }
    }
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    block_physics::require()?.require_landing_damage_multiplier()?;
    let _ = MULTIPLIER.set(load());
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let physics = block_physics::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    // Zeta's slab/stair variants copy properties but not ThatchBlock.fallOn.
    physics.set_landing_damage_multiplier(
        registry,
        "quark:thatch",
        *MULTIPLIER
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_default_and_configuration_bounds() {
        assert_eq!(parse("{}"), Some(0.5));
        for (text, expected) in [
            (r#"{"fallDamageMultiplier":0}"#, 0.0),
            (r#"{"fallDamageMultiplier":0.25}"#, 0.25),
            (r#"{"fallDamageMultiplier":1}"#, 1.0),
        ] {
            assert_eq!(parse(text), Some(expected));
        }
        for invalid in [
            r#"{"fallDamageMultiplier":-0.1}"#,
            r#"{"fallDamageMultiplier":1.1}"#,
            r#"{"fallDamageMultiplier":"0.5"}"#,
            r#"{"unknown":1}"#,
        ] {
            assert_eq!(parse(invalid), None);
        }
    }
}
