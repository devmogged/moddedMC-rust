//! Exact-preimage live transactions over player slots and a custom block entity.
use crate::{
    InterfaceUnavailable, Pos, abi,
    content::{EntitySnapshot, World},
    entities::Entity,
};

#[derive(Clone, Copy)]
pub struct Transactions(&'static abi::PlayerItemTransactionV1);

pub fn require() -> Result<Transactions, InterfaceUnavailable> {
    // SAFETY: this is the published complete v1 table.
    unsafe { crate::require_interface(abi::PLAYER_ITEM_TRANSACTION, 1) }.map(Transactions)
}

#[derive(Clone, Copy)]
pub struct AtomicGive(&'static abi::AtomicGiveV1);

pub fn require_atomic_give() -> Result<AtomicGive, InterfaceUnavailable> {
    // SAFETY: this is the published complete v1 table.
    unsafe { crate::require_interface(abi::ATOMIC_GIVE, 1) }.map(AtomicGive)
}

impl AtomicGive {
    /// Insert the entire saved stack or leave every slot unchanged. Never
    /// drops overflow or silently discards it, even in creative mode.
    /// Call outside callbacks borrowing the player's held stack.
    /// This is a live inventory operation, not an atomic source debit or
    /// a crash-durable transfer across files.
    pub fn give(self, world: World<'_>, player: Entity<'_>, stack: &[u8]) -> bool {
        // SAFETY: the handles and saved stack are borrowed for this call.
        unsafe { (self.0.give)(world.raw(), player.raw(), abi::Str::new(stack)) }
    }
}

/// Physical inventory slot; 0..=35 are the main inventory, 40 is the offhand.
/// Expected and replacement are complete saved item stacks; empty bytes mean empty.
pub struct SlotEdit<'a> {
    pub slot: u32,
    pub expected: &'a [u8],
    pub replacement: &'a [u8],
}

/// Optional custom block entity to update with the same player transaction.
pub struct BlockEntityEdit<'a> {
    pub position: Pos,
    pub expected: &'a EntitySnapshot,
    pub replacement: &'a [u8],
}

impl Transactions {
    /// Compare and replace all slots and the optional block entity together.
    /// Duplicate slots, invalid stacks, mismatches, contention and unavailable
    /// participants fail without mutation. The mod must account for item
    /// conservation in its own opaque NBT. Ordinary saves persist the result;
    /// this is not a crash-durable transaction across player and chunk files.
    pub fn compare(
        self,
        world: World<'_>,
        player: Entity<'_>,
        slots: &[SlotEdit<'_>],
        entity: Option<BlockEntityEdit<'_>>,
    ) -> bool {
        if slots.is_empty() || slots.len() > 37 {
            return false;
        }
        let edits: Vec<_> = slots
            .iter()
            .map(|edit| abi::PlayerSlotEdit {
                slot: edit.slot,
                expected: abi::Str::new(edit.expected),
                replacement: abi::Str::new(edit.replacement),
            })
            .collect();
        let entity = entity.map(|edit| abi::ContentEntityEdit {
            position: edit.position,
            state: edit.expected.state,
            incarnation: edit.expected.incarnation,
            expected: abi::Str::new(&edit.expected.nbt),
            replacement: abi::Str::new(edit.replacement),
        });
        // SAFETY: all handles, edits and bytes remain borrowed for the synchronous call.
        unsafe {
            (self.0.compare)(
                world.raw(),
                player.raw(),
                edits.as_ptr(),
                edits.len(),
                entity.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }
}
