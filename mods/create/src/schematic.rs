//! Ordinary Survival schematic capture and placement using the existing native world and inventory APIs.
pub(crate) mod cannon;
mod deployment;
mod quill;
mod template;

use moddedmc_api::interaction::PreUseRay;

const QUILL: &str = "create:schematic_and_quill";
const SCHEMATIC: &str = "create:schematic";
const KEY: &str = "create:schematic";

pub(crate) use quill::click;

pub(crate) fn use_ray(ctx: &PreUseRay<'_>) -> bool {
    if !ctx.main_hand || !ctx.may_build {
        return false;
    }
    let Some(slot) = ctx.player.player_selected_slot() else {
        return false;
    };
    match ctx.player.player_inventory_item(slot).as_deref() {
        Some(QUILL) => quill::select(ctx, slot),
        Some(SCHEMATIC) => deployment::deploy(ctx, slot),
        _ => false,
    }
}
