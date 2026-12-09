//! Native block placement from a player's hotbar during an item-on-block callback.

use crate::{
    InterfaceUnavailable, abi, interaction::UseOnBlock, player_transactions::StackEdit,
    require_interface, s,
};

#[derive(Clone, Copy)]
pub struct HotbarPlacement(&'static abi::HotbarPlacementV1);

pub fn require() -> Result<HotbarPlacement, InterfaceUnavailable> {
    // SAFETY: this is the published version-one table.
    unsafe { require_interface(abi::HOTBAR_PLACEMENT, 1) }.map(HotbarPlacement)
}

impl HotbarPlacement {
    /// Check whether the item maps to a native block item.
    pub fn is_block_item(self, item: &str) -> bool {
        // SAFETY: the ID is borrowed for this call.
        unsafe { (self.0.is_block_item)(s(item)) }
    }

    /// Place a block from another physical hotbar slot using this admitted click.
    /// The host debits one source item outside creative and journals the new hand together.
    pub fn place(
        self,
        click: &UseOnBlock<'_>,
        source_slot: u32,
        source_expected: &[u8],
        hand: StackEdit<'_>,
    ) -> bool {
        click.place_hotbar_item(
            self.0,
            &abi::HotbarPlacementEdit {
                source_slot,
                source_expected: abi::Str::new(source_expected),
                hand_expected: abi::Str::new(hand.expected),
                hand_replacement: abi::Str::new(hand.replacement),
            },
        )
    }
}
