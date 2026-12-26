//! Ordinary Survival schematic capture and placement using the existing native world and inventory APIs.
pub(crate) mod cannon;
mod deployment;
mod edit;
mod quill;
mod quill_preview;
pub(crate) mod table;
mod template;
mod transform;

use moddedmc_api::interaction::PreUseRay;

const QUILL: &str = "create:schematic_and_quill";
const SCHEMATIC: &str = "create:schematic";
const KEY: &str = "create:schematic";

pub(crate) fn register(
    registry: &mut moddedmc_api::Registry<'_>,
) -> Result<(), moddedmc_api::RegistrationError> {
    quill::register(registry)
}

pub(crate) fn tick_preview(world: moddedmc_api::content::World<'_>, time: u64) {
    quill::preview_tick(world, time);
}

pub(crate) fn click(player: &moddedmc_api::Player<'_>, action: &str) {
    quill::click(player, action);
    table::click(player, action);
    edit::click(player, action);
}

pub(crate) fn use_ray(ctx: &PreUseRay<'_>) -> bool {
    if !ctx.main_hand || !ctx.may_build {
        return false;
    }
    let Some(slot) = ctx.player.player_selected_slot() else {
        return false;
    };
    match ctx.player.player_inventory_item(slot).as_deref() {
        Some(QUILL) => quill::select(ctx, slot),
        Some(SCHEMATIC) if ctx.sneaking => edit::open(ctx, slot),
        Some(SCHEMATIC) => deployment::deploy(ctx, slot),
        _ => false,
    }
}
