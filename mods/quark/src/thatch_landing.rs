//! ThatchBlock's configurable fallOn multiplier from Quark 4.1-489.
use std::{fs, io::ErrorKind, sync::OnceLock};

use moddedmc_api::{InterfaceUnavailable, RegistrationError, Registry, block_physics, resources};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Options {
    enabled: bool,
    ignore_overlap: bool,
    multiplier: f32,
}

const DEFAULT: Options = Options {
    enabled: true,
    ignore_overlap: false,
    multiplier: 0.5,
};
static OPTIONS: OnceLock<Options> = OnceLock::new();
static ENABLED: OnceLock<bool> = OnceLock::new();

fn parse(text: &str) -> Option<Options> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let mut options = DEFAULT;
    for (key, value) in value.as_object()? {
        match key.as_str() {
            "enabled" => options.enabled = value.as_bool()?,
            "ignoreAntiOverlap" => options.ignore_overlap = value.as_bool()?,
            "fallDamageMultiplier" => {
                let value = value.as_f64()?;
                if !(0.0..=1.0).contains(&value) {
                    return None;
                }
                options.multiplier = value as f32;
            }
            _ => return None,
        }
    }
    Some(options)
}

fn load() -> Options {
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
    let resources = resources::require()?;
    resources.require_packaged_mod_presence()?;
    resources.require_pack_item_filter()?;
    let _ = OPTIONS.set(load());
    Ok(())
}

/// Resolve the released module's overlap rule at registration, before adding
/// any blocks or their derived vertical slabs.
pub(crate) fn register_enabled(registry: &mut Registry<'_>) -> Result<bool, RegistrationError> {
    let options = OPTIONS.get().ok_or(RegistrationError::InvalidDefinition)?;
    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let enabled = options.enabled
        && (options.ignore_overlap
            || !["goated", "environmental"]
                .into_iter()
                .any(|id| resources.packaged_mod_present(id) == Some(true)));
    let _ = ENABLED.set(enabled);
    if !enabled {
        for id in [
            "quark:thatch",
            "quark:thatch_slab",
            "quark:thatch_stairs",
            "quark:thatch_vertical_slab",
        ] {
            resources.disable_pack_item(registry, id)?;
        }
    }
    Ok(enabled)
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if ENABLED.get() != Some(&true) {
        return Ok(());
    }
    let physics = block_physics::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    // Zeta's slab/stair variants copy properties but not ThatchBlock.fallOn.
    physics.set_landing_damage_multiplier(
        registry,
        "quark:thatch",
        OPTIONS
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .multiplier,
    )
}
