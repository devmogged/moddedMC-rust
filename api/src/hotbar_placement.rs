//! Native placement from the hotbar or from a container in the active hand.

use crate::{
    InterfaceUnavailable, abi, interaction::UseOnBlock, player_transactions::StackEdit,
    require_interface, s,
};

#[derive(Clone, Copy)]
pub struct HotbarPlacement(&'static abi::HotbarPlacementV1);

#[derive(Clone, Copy)]
pub struct StoredItemPlacement(&'static abi::StoredItemPlacementV1);

/// One exact insertion into a slot of the clicked native inventory.
pub struct StoredItemInsert {
    pub slot: u32,
    pub expected: Vec<u8>,
    pub offered: Vec<u8>,
    pub hand_after: Vec<u8>,
}

pub fn require_stored() -> Result<StoredItemPlacement, InterfaceUnavailable> {
    // SAFETY: this is the full v1 table.
    unsafe { require_interface(abi::STORED_ITEM_PLACEMENT, 1) }.map(StoredItemPlacement)
}

impl StoredItemPlacement {
    /// Deposit stored items in order. Returns the number of slots committed
    /// before the first stale slot, changed hand or refused insertion.
    pub fn insert(
        self,
        click: &UseOnBlock<'_>,
        face: u8,
        expected: &[u8],
        edits: &[StoredItemInsert],
    ) -> usize {
        if !(1..=abi::MAX_STORED_PLACEMENTS).contains(&edits.len()) {
            return 0;
        }
        let raw: Vec<_> = edits
            .iter()
            .map(|e| abi::StoredItemInsert {
                slot: e.slot,
                expected: abi::Str::new(&e.expected),
                offered: abi::Str::new(&e.offered),
                hand_after: abi::Str::new(&e.hand_after),
            })
            .collect();
        click.insert_stored_item(self.0, face, expected, &raw)
    }

    /// Try the supplied positions in order, using the original click face.
    /// Each success journals one block placement and the next hand image together.
    /// Failed attempts do not advance the hand sequence. Returns the number committed.
    pub fn place(
        self,
        click: &UseOnBlock<'_>,
        source: &[u8],
        hand_expected: &[u8],
        positions: &[abi::Pos],
        hand_after: &[Vec<u8>],
    ) -> usize {
        if !(1..=abi::MAX_STORED_PLACEMENTS).contains(&positions.len())
            || !(1..=positions.len()).contains(&hand_after.len())
        {
            return 0;
        }
        let hands: Vec<_> = hand_after
            .iter()
            .map(|stack| abi::Str::new(stack))
            .collect();
        click.place_stored_item(
            self.0,
            &abi::StoredItemPlacement {
                source: abi::Str::new(source),
                hand_expected: abi::Str::new(hand_expected),
                positions: positions.as_ptr(),
                position_count: positions.len(),
                hand_after: hands.as_ptr(),
                hand_count: hands.len(),
            },
        )
    }
}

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
