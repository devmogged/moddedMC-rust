//! The original released admission is the same for actual native worn slots
//! and the item-owned external provider. Native Host owns real quick-move
//! and all physical player/crafting/cursor settlement; no duplicated menu.
use moddedmc_api::stacks::ItemStacks;

pub(super) const BLOCKED_TAG: &str = "quark:backpack_blocked";

pub(super) fn accepts_cargo(stacks: ItemStacks, offered: &[u8]) -> Option<bool> {
    Some(!stacks.in_tag(offered, BLOCKED_TAG)?)
}
