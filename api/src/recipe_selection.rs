//! Live selection identity for native recipe menus.

use crate::{InterfaceUnavailable, Player, abi, content, require_interface};

#[derive(Clone, Copy)]
pub struct RecipeSelection(&'static abi::RecipeSelectionV1);

pub fn require() -> Result<RecipeSelection, InterfaceUnavailable> {
    // SAFETY: this is the published recipe selection v1 table.
    unsafe { require_interface(abi::RECIPE_SELECTION, 1) }.map(RecipeSelection)
}

impl RecipeSelection {
    /// Exact effective recipe ID, including the default match, for the active
    /// player crafting, Crafter, smithing or cooking menu.
    pub fn selected_recipe(self, player: &Player<'_>) -> Option<String> {
        let mut bytes = Vec::<u8>::new();
        let out = abi::Sink {
            ctx: (&raw mut bytes).cast(),
            put: content::bytes,
        };
        // SAFETY: the player and output are borrowed for this synchronous call.
        if !unsafe { (self.0.selected_recipe)(player.raw, out) } {
            return None;
        }
        String::from_utf8(bytes).ok().filter(|id| !id.is_empty())
    }
}
