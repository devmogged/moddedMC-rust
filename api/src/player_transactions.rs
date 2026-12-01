//! Exact-preimage live transactions over player slots and a custom block entity.
use crate::{
    InterfacePrefix, InterfaceUnavailable, Pos, abi,
    content::{EntitySnapshot, World},
    entities::Entity,
};

pub type Pickup = fn(World<'_>, Entity<'_>, Entity<'_>, &[u8]) -> bool;
pub type BlockPick = fn(World<'_>, Entity<'_>, &[u8]) -> bool;
static PICKUP: std::sync::OnceLock<Pickup> = std::sync::OnceLock::new();
static BLOCK_PICK: std::sync::OnceLock<BlockPick> = std::sync::OnceLock::new();

#[derive(Clone, Copy)]
pub struct TransferHooks(&'static abi::ItemTransferHooksV1);

pub fn require_transfer_hooks() -> Result<TransferHooks, InterfaceUnavailable> {
    crate::content::require()?;
    crate::entities::require()?;
    // SAFETY: this is the complete published v1 table.
    unsafe { crate::require_interface(abi::ITEM_TRANSFER_HOOKS, 1) }.map(TransferHooks)
}

impl TransferHooks {
    /// A handled pickup suppresses native insertion for this contact, even
    /// when the handler moved only part of the dropped stack.
    pub fn on_pickup(
        self,
        reg: &mut crate::Registry<'_>,
        callback: Pickup,
    ) -> Result<(), crate::RegistrationError> {
        if !std::ptr::fn_addr_eq(*PICKUP.get_or_init(|| callback), callback) {
            return Err(crate::RegistrationError::InvalidDefinition);
        }
        // SAFETY: registration is live during this call.
        crate::RegistrationError::from_code(unsafe { (self.0.on_pickup)(reg.reg, pickup) })
    }

    /// Called for a survival block pick only when vanilla found no slot.
    pub fn on_block_pick(
        self,
        reg: &mut crate::Registry<'_>,
        callback: BlockPick,
    ) -> Result<(), crate::RegistrationError> {
        if !std::ptr::fn_addr_eq(*BLOCK_PICK.get_or_init(|| callback), callback) {
            return Err(crate::RegistrationError::InvalidDefinition);
        }
        // SAFETY: registration is live during this call.
        crate::RegistrationError::from_code(unsafe { (self.0.on_block_pick)(reg.reg, block_pick) })
    }
}

unsafe extern "C" fn pickup(
    world: abi::WorldRef,
    player: abi::EntityRef,
    item: abi::EntityRef,
    stack: abi::Str,
) -> bool {
    crate::guard("item pickup", false, || {
        let (Some(world), Some(player), Some(item), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(player),
            Entity::borrowed(item),
            PICKUP.get(),
        ) else {
            return false;
        };
        // SAFETY: stack bytes are borrowed for the callback.
        callback(world, player, item, unsafe { stack.bytes() })
    })
}

unsafe extern "C" fn block_pick(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::Str,
) -> bool {
    crate::guard("block pick", false, || {
        let (Some(world), Some(player), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(player),
            BLOCK_PICK.get(),
        ) else {
            return false;
        };
        // SAFETY: stack bytes are borrowed for the callback.
        callback(world, player, unsafe { stack.bytes() })
    })
}

#[derive(Clone, Copy)]
pub struct Transactions(InterfacePrefix<abi::PlayerItemTransactionV1>);

pub fn require() -> Result<Transactions, InterfaceUnavailable> {
    // SAFETY: the published original v1 prefix ends before compare_equipped.
    unsafe {
        InterfacePrefix::require(
            abi::PLAYER_ITEM_TRANSACTION,
            1,
            std::mem::offset_of!(abi::PlayerItemTransactionV1, compare_equipped),
        )
    }
    .map(Transactions)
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

/// Physical inventory slot; 0..=35 are main, 36..=39 armor, 40 offhand.
/// Armor requires compare_equipped.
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
        // SAFETY: require checked the original prefix.
        let compare = unsafe { (&raw const (*self.0.ptr).compare).read() };
        Self::compare_with(compare, world, player, slots, entity, 37)
    }

    pub fn require_equipment(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::PlayerItemTransactionV1,
                compare_equipped
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::PLAYER_ITEM_TRANSACTION,
                version: 1,
            })
    }

    /// Compare all physical slots, including equipped armor, atomically.
    pub fn compare_equipped(
        self,
        world: World<'_>,
        player: Entity<'_>,
        slots: &[SlotEdit<'_>],
        entity: Option<BlockEntityEdit<'_>>,
    ) -> bool {
        let Some(table) = self.0.upto(std::mem::offset_of!(
            abi::PlayerItemTransactionV1,
            compare_equipped
        )) else {
            return false;
        };
        // SAFETY: upto checked the appended function pointer.
        let compare = unsafe { (&raw const (*table).compare_equipped).read() };
        Self::compare_with(compare, world, player, slots, entity, 41)
    }

    fn compare_with(
        compare: unsafe extern "C" fn(
            abi::WorldRef,
            abi::EntityRef,
            *const abi::PlayerSlotEdit,
            usize,
            *const abi::ContentEntityEdit,
        ) -> bool,
        world: World<'_>,
        player: Entity<'_>,
        slots: &[SlotEdit<'_>],
        entity: Option<BlockEntityEdit<'_>>,
        max_slots: usize,
    ) -> bool {
        if slots.is_empty() || slots.len() > max_slots {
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
            compare(
                world.raw(),
                player.raw(),
                edits.as_ptr(),
                edits.len(),
                entity.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }
}
