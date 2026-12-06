use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    entities::Entity,
    mobs::{self, Mobs, MobsExtension},
};

pub(super) const CUTTING_BOARD: &str = "farmersdelight:use_cutting_board";
pub(super) const HANGING_TOMATO: &str = "farmersdelight:harvest_ropelogged_tomato";
pub(super) const SKILLET: &str = "farmersdelight:use_skillet";

static MOBS: OnceLock<Mobs> = OnceLock::new();

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::CriterionTriggers)?;
    let _ = MOBS.set(mobs);
    Ok(())
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let mobs = MOBS.get().ok_or(RegistrationError::InvalidDefinition)?;
    for trigger in [CUTTING_BOARD, HANGING_TOMATO, SKILLET] {
        mobs.register_criterion_trigger(registry, trigger)?;
    }
    Ok(())
}

pub(super) fn fire(player: Option<Entity<'_>>, trigger: &str) {
    if let (Some(mobs), Some(player)) = (MOBS.get(), player) {
        mobs.fire_criterion_trigger(player, trigger, "{}");
    }
}
