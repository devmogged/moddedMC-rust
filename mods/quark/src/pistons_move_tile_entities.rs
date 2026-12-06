use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, block_physics::BlockPhysics,
};

use crate::{CONTENT, module_enabled};

static ENABLED: OnceLock<bool> = OnceLock::new();

pub fn require(physics: BlockPhysics) -> Result<(), InterfaceUnavailable> {
    let enabled = module_enabled("pistons-move-tile-entities.json");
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

pub fn is_enabled() -> bool {
    ENABLED.get() == Some(&true)
}

fn can_move(state: u32) -> bool {
    CONTENT
        .get()
        .and_then(|content| content.describe_state(state))
        .is_some_and(|state| state.starts_with("minecraft:chest["))
}
