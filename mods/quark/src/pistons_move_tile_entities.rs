use std::{fs, io::ErrorKind, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, block_physics::BlockPhysics,
};

use crate::CONTENT;

static ENABLED: OnceLock<bool> = OnceLock::new();

pub fn require(physics: BlockPhysics) -> Result<(), InterfaceUnavailable> {
    let path = moddedmc_api::data_dir().join("pistons-move-tile-entities.json");
    let enabled = match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|config| config.get("enabled")?.as_bool())
            .unwrap_or_else(|| {
                moddedmc_api::error(
                    "quark: invalid pistons-move-tile-entities.json; using release default",
                );
                true
            }),
        Err(err) if err.kind() == ErrorKind::NotFound => true,
        Err(err) => {
            moddedmc_api::error(&format!(
                "quark: cannot read pistons-move-tile-entities.json: {err}; using release default"
            ));
            true
        }
    };
    if enabled {
        physics.require_piston_block_entity_policy()?;
    }
    let _ = ENABLED.set(enabled);
    Ok(())
}

pub fn register(
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    if ENABLED.get() == Some(&true) {
        physics.on_piston_block_entity_policy(registry, can_move)?;
    }
    Ok(())
}

fn can_move(state: u32) -> bool {
    let Some(state) = CONTENT
        .get()
        .and_then(|content| content.describe_state(state))
    else {
        return false;
    };
    let Some(properties) = state
        .strip_prefix("minecraft:chest[")
        .and_then(|s| s.strip_suffix(']'))
    else {
        return false;
    };
    // A joined chest needs the paired movement resolver to keep both inventories together.
    properties.split(',').any(|value| value == "type=single")
}
