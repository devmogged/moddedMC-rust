//! Player inventory transactions and item-transfer hooks.
use crate::{
    InterfacePrefix, InterfaceUnavailable, Pos, abi,
    content::{EntitySnapshot, World},
    entities::Entity,
};

#[derive(Clone, Copy)]
pub struct PlayerPairSlots(&'static abi::PlayerPairSlotsV1);

pub fn require_player_pair_slots() -> Result<PlayerPairSlots, InterfaceUnavailable> {
    // SAFETY: this is the published table for the named interface.
    unsafe { crate::require_interface(abi::PLAYER_PAIR_SLOTS, 1) }.map(PlayerPairSlots)
}

impl PlayerPairSlots {
    /// Commit one exact saved-slot replacement for each of two players in the same world.
    pub fn compare(
        self,
        world: World<'_>,
        first: Entity<'_>,
        first_edit: SlotEdit<'_>,
        second: Entity<'_>,
        second_edit: SlotEdit<'_>,
    ) -> bool {
        let raw = |edit: SlotEdit<'_>| abi::PlayerSlotEdit {
            slot: edit.slot,
            expected: abi::Str::new(edit.expected),
            replacement: abi::Str::new(edit.replacement),
        };
        // SAFETY: the exact slots and entity handles are borrowed through this call.
        unsafe {
            (self.0.compare)(
                world.raw(),
                first.raw(),
                &raw(first_edit),
                second.raw(),
                &raw(second_edit),
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct CrossWorldPlayerPairSlots(&'static abi::CrossWorldPlayerPairSlotsV1);

pub fn require_cross_world_player_pair_slots()
-> Result<CrossWorldPlayerPairSlots, InterfaceUnavailable> {
    // SAFETY: this is the published table for the named interface.
    unsafe { crate::require_interface(abi::CROSS_WORLD_PLAYER_PAIR_SLOTS, 1) }
        .map(CrossWorldPlayerPairSlots)
}

impl CrossWorldPlayerPairSlots {
    /// Commit two exact main-inventory/offhand replacements atomically, even
    /// when the live players occupy different loaded dimensions of one save.
    pub fn compare(
        self,
        first_world: World<'_>,
        first: Entity<'_>,
        first_edit: SlotEdit<'_>,
        second_world: World<'_>,
        second: Entity<'_>,
        second_edit: SlotEdit<'_>,
    ) -> bool {
        let raw = |edit: SlotEdit<'_>| abi::PlayerSlotEdit {
            slot: edit.slot,
            expected: abi::Str::new(edit.expected),
            replacement: abi::Str::new(edit.replacement),
        };
        // SAFETY: both world and entity handles and exact slot images are borrowed.
        unsafe {
            (self.0.compare)(
                first_world.raw(),
                first.raw(),
                &raw(first_edit),
                second_world.raw(),
                second.raw(),
                &raw(second_edit),
            )
        }
    }
}

pub type Pickup = fn(World<'_>, Entity<'_>, Entity<'_>, &[u8]) -> bool;
pub type JournaledPickup = fn(World<'_>, Entity<'_>, &[u8]) -> Option<crate::saved_data::Key>;
pub type BlockPick = fn(World<'_>, Entity<'_>, &[u8]) -> bool;
pub type JournaledBlockPick =
    for<'a> fn(World<'a>, Entity<'a>, &'a [u8], BlockPickTransaction<'a>) -> bool;
static PICKUP: std::sync::OnceLock<Pickup> = std::sync::OnceLock::new();
static JOURNALED_PICKUP: std::sync::OnceLock<JournaledPickup> = std::sync::OnceLock::new();
static BLOCK_PICK: std::sync::OnceLock<BlockPick> = std::sync::OnceLock::new();
static JOURNALED_BLOCK_PICK: std::sync::OnceLock<JournaledBlockPick> = std::sync::OnceLock::new();

#[derive(Clone, Copy)]
pub struct TransferHooks(InterfacePrefix<abi::ItemTransferHooksV1Journaled>);

pub fn require_transfer_hooks() -> Result<TransferHooks, InterfaceUnavailable> {
    crate::content::require()?;
    crate::entities::require()?;
    // SAFETY: the original v1 prefix contains both legacy hooks.
    unsafe {
        InterfacePrefix::require(
            abi::ITEM_TRANSFER_HOOKS,
            1,
            std::mem::size_of::<abi::ItemTransferHooksV1>(),
        )
    }
    .map(TransferHooks)
}

/// A host-owned durable commit capability, valid only during a journaled
/// block-pick callback. It accepts one archive debit and player inventory edit.
pub struct BlockPickTransaction<'a> {
    context: *mut std::ffi::c_void,
    commit: abi::BlockPickCommitFn,
    _lifetime: std::marker::PhantomData<&'a mut std::ffi::c_void>,
}

impl BlockPickTransaction<'_> {
    /// Commit the exact archive and player preimages in the host's durable
    /// transfer journal. The edit must guard the current selection and place
    /// the picked stack in the selected hotbar slot (or select its destination).
    pub fn compare(self, edit: ArchiveEdit<'_>) -> bool {
        with_raw_archive(edit, |raw| {
            // SAFETY: the host supplied this capability for the active callback.
            unsafe { (self.commit)(self.context, raw) }
        })
    }
}

#[derive(Clone, Copy)]
pub struct JournaledPickupHooks(InterfacePrefix<abi::ItemTransferHooksV1Journaled>);

pub fn require_journaled_pickup_hooks() -> Result<JournaledPickupHooks, InterfaceUnavailable> {
    crate::content::require()?;
    crate::entities::require()?;
    // SAFETY: require the published journaled pickup prefix, before block pick.
    unsafe {
        InterfacePrefix::require(
            abi::ITEM_TRANSFER_HOOKS,
            1,
            std::mem::offset_of!(abi::ItemTransferHooksV1Journaled, on_block_pick_journaled),
        )
    }
    .map(JournaledPickupHooks)
}

impl JournaledPickupHooks {
    /// Register a read-only proposal. Return an initialized, durably saved
    /// stack key (empty bytes for an empty slot) or decline with None.
    /// The host owns both the debit and credit. Never write either separately.
    pub fn on_pickup(
        self,
        reg: &mut crate::Registry<'_>,
        callback: JournaledPickup,
    ) -> Result<(), crate::RegistrationError> {
        if !std::ptr::fn_addr_eq(*JOURNALED_PICKUP.get_or_init(|| callback), callback) {
            return Err(crate::RegistrationError::InvalidDefinition);
        }
        let Some(table) = self.0.upto(std::mem::offset_of!(
            abi::ItemTransferHooksV1Journaled,
            on_journaled_pickup
        )) else {
            return Err(crate::RegistrationError::InvalidDefinition);
        };
        // SAFETY: the checked prefix includes the pickup pointer; registration is live.
        crate::RegistrationError::from_code(unsafe {
            ((&raw const (*table).on_journaled_pickup).read())(reg.reg, journaled_pickup)
        })
    }
}

unsafe extern "C" fn journaled_pickup(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::Str,
) -> u64 {
    crate::guard("journaled item pickup proposal", 0, || {
        let (Some(world), Some(player), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(player),
            JOURNALED_PICKUP.get(),
        ) else {
            return 0;
        };
        // SAFETY: stack bytes are borrowed for the callback.
        callback(world, player, unsafe { stack.bytes() }).map_or(0, |key| key.0)
    })
}

#[derive(Clone, Copy)]
pub struct ArchiveTransfers(&'static abi::ArchiveItemTransferV1);

#[derive(Clone, Copy)]
pub struct EquippedArchiveTransactions(InterfacePrefix<abi::EquippedArchiveTransactionV1>);

pub fn require_equipped_archive_transactions()
-> Result<EquippedArchiveTransactions, InterfaceUnavailable> {
    // SAFETY: the original v1 prefix ends before the appended item-use operation.
    unsafe {
        InterfacePrefix::require(
            abi::EQUIPPED_ARCHIVE_TRANSACTION,
            1,
            std::mem::offset_of!(abi::EquippedArchiveTransactionV1, compare_item_use),
        )
    }
    .map(EquippedArchiveTransactions)
}

impl EquippedArchiveTransactions {
    /// Journal the archive owner and up to 41 physical player slots, including
    /// armor. A supported staged hand must match and is mirrored on success.
    /// The caller accounts for items in the opaque archive replacement.
    /// Do not write the archive separately. Selection may be compared, but
    /// selection changes, cursor changes and dropped items are not supported.
    pub fn compare(self, world: World<'_>, player: Entity<'_>, edit: ArchiveEdit<'_>) -> bool {
        let Some(table) = self.0.upto(std::mem::offset_of!(
            abi::EquippedArchiveTransactionV1,
            compare
        )) else {
            return false;
        };
        if edit.slots.is_empty()
            || edit.selected_after.is_some()
            || edit.cursor.is_some()
            || edit.item.is_some()
        {
            return false;
        }
        with_raw_archive(edit, |raw| {
            // SAFETY: descriptors and handles are borrowed for this synchronous call.
            unsafe { ((&raw const (*table).compare).read())(world.raw(), player.raw(), raw) }
        })
    }

    /// Require the appended journaled content item-use operation at startup.
    pub fn require_item_use(self) -> Result<Self, InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::EquippedArchiveTransactionV1,
                compare_item_use
            ))
            .map(|_| self)
            .ok_or(InterfaceUnavailable {
                name: abi::EQUIPPED_ARCHIVE_TRANSACTION,
                version: 1,
            })
    }

    /// Opt in to a durable archive exchange during a legacy or phased content
    /// item-use callback. At least one changed slot must be a borrowed hand.
    /// Do not mutate the callback stacks before this operation, or write the
    /// archive separately. The host mirrors the committed stacks and suppresses
    /// ordinary callback writeback. Only one decision per callback is supported.
    /// Older hosts return false; selection, cursor and dropped-item changes are
    /// unsupported.
    pub fn compare_item_use(
        self,
        world: World<'_>,
        player: Entity<'_>,
        edit: ArchiveEdit<'_>,
    ) -> bool {
        let Some(table) = self.0.upto(std::mem::offset_of!(
            abi::EquippedArchiveTransactionV1,
            compare_item_use
        )) else {
            return false;
        };
        if edit.slots.is_empty()
            || edit.selected_after.is_some()
            || edit.cursor.is_some()
            || edit.item.is_some()
        {
            return false;
        }
        with_raw_archive(edit, |raw| {
            // SAFETY: the appended field was checked and the descriptors are borrowed for the call.
            unsafe {
                ((&raw const (*table).compare_item_use).read())(world.raw(), player.raw(), raw)
            }
        })
    }
}

#[derive(Clone, Copy)]
pub struct ArchiveCellTransfers(&'static abi::ArchiveItemTransferV2);

#[derive(Clone, Copy)]
pub struct ArchivePlacementTransfers(&'static abi::ArchiveItemTransferV5);

pub fn require_archive_placement_transfers()
-> Result<ArchivePlacementTransfers, InterfaceUnavailable> {
    // SAFETY: require the entire published v5 table.
    unsafe { crate::require_interface(abi::ARCHIVE_ITEM_TRANSFER, 5) }
        .map(ArchivePlacementTransfers)
}

impl ArchivePlacementTransfers {
    /// Journal a player placement into an exact replaceable cell. The host
    /// checks native permission and candidate-state collision before commit.
    pub fn place(
        self,
        world: World<'_>,
        player: Entity<'_>,
        edit: ArchiveEdit<'_>,
        cell: CellEdit<'_>,
    ) -> bool {
        with_raw_archive_cell(edit, cell, |raw, cell| {
            // SAFETY: world, player and both descriptors remain borrowed.
            unsafe { (self.0.compare_placement)(world.raw(), player.raw(), raw, cell) }
        })
    }
}

#[derive(Clone, Copy)]
pub struct PlayerCustody(&'static abi::ArchiveItemTransferV3);

#[derive(Clone, Copy)]
pub struct MagnetTransfers(&'static abi::ArchiveItemTransferV4);

#[derive(Clone, Copy)]
pub struct LevelTransfers(ArchiveLevelTransfers);

pub fn require_level_transfers() -> Result<LevelTransfers, InterfaceUnavailable> {
    require_archive_level_transfers().map(LevelTransfers)
}

impl LevelTransfers {
    /// Settle exact slots, the mod archive and the level cost in one journaled
    /// transfer. Creative can spend down to zero. Zero levels leaves XP alone.
    pub fn compare(
        self,
        world: World<'_>,
        player: Entity<'_>,
        edit: ArchiveEdit<'_>,
        levels: u32,
    ) -> bool {
        i32::try_from(levels).is_ok_and(|levels| self.0.compare(world, player, edit, None, levels))
    }
}

pub fn require_magnet_transfers() -> Result<MagnetTransfers, InterfaceUnavailable> {
    // SAFETY: the entire published v4 table is required.
    unsafe { crate::require_interface(abi::ARCHIVE_ITEM_TRANSFER, 4) }.map(MagnetTransfers)
}

impl MagnetTransfers {
    /// Journal an archive transfer with optional admission of a finite pickup delay.
    /// Never admits a never-pickup item. The caller must respect thrower-specific
    /// pickup restrictions before opting in.
    pub fn compare(
        self,
        world: World<'_>,
        player: Entity<'_>,
        edit: ArchiveEdit<'_>,
        allow_finite_delay: bool,
    ) -> bool {
        with_raw_archive(edit, |raw| {
            // SAFETY: the request and every borrowed descriptor are live for the call.
            unsafe {
                (self.0.compare_with_delay)(world.raw(), player.raw(), raw, allow_finite_delay)
            }
        })
    }
}

#[derive(Clone, Copy)]
pub struct ArchiveLevelTransfers(&'static abi::ArchiveItemTransferV6);

pub fn require_archive_level_transfers() -> Result<ArchiveLevelTransfers, InterfaceUnavailable> {
    // SAFETY: require the complete archive transfer v6 table.
    unsafe { crate::require_interface(abi::ARCHIVE_ITEM_TRANSFER, 6) }.map(ArchiveLevelTransfers)
}

impl ArchiveLevelTransfers {
    /// Durably debit native experience levels with the compared player and
    /// archive edits and optional loaded cell. Creative players pay zero.
    pub fn compare(
        self,
        world: World<'_>,
        player: Entity<'_>,
        edit: ArchiveEdit<'_>,
        cell: Option<CellEdit<'_>>,
        levels: i32,
    ) -> bool {
        if edit.item.is_some() || levels < 0 {
            return false;
        }
        Self::with_cell(edit, cell, |raw, cell| {
            // SAFETY: all descriptors and both handles are live for the call.
            unsafe { (self.0.compare_levels)(world.raw(), player.raw(), raw, cell, levels) }
        })
    }

    /// Journal an exact point balance exchange with the same custody as a
    /// level debit. Creative players use the supplied balances like any player.
    pub fn compare_points(
        self,
        world: World<'_>,
        player: Entity<'_>,
        edit: ArchiveEdit<'_>,
        cell: Option<CellEdit<'_>>,
        expected: i32,
        replacement: i32,
    ) -> bool {
        if edit.item.is_some() || expected < 0 || replacement < 0 || expected == replacement {
            return false;
        }
        Self::with_cell(edit, cell, |raw, cell| {
            // SAFETY: all descriptors and both handles are live for the call.
            unsafe {
                (self.0.compare_points)(world.raw(), player.raw(), raw, cell, expected, replacement)
            }
        })
    }

    fn with_cell(
        edit: ArchiveEdit<'_>,
        cell: Option<CellEdit<'_>>,
        compare: impl FnOnce(*const abi::ArchiveItemEdit, *const abi::ArchiveCellEdit) -> bool,
    ) -> bool {
        let cell = cell.map(|cell| abi::ArchiveCellEdit {
            position: cell.position,
            state: cell.state,
            incarnation: cell.incarnation,
            expected: abi::Str::new(cell.expected.unwrap_or_default()),
            replacement_state: cell.replacement_state,
            replacement: abi::Str::new(cell.replacement.unwrap_or_default()),
        });
        with_raw_archive(edit, |raw| {
            compare(
                raw,
                cell.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
            )
        })
    }
}

#[derive(Clone, Copy)]
pub struct ItemCustodyAudit(&'static abi::ItemCustodyAuditV1);

#[derive(Clone, Copy)]
pub struct ExternalItemCustodyAudit(&'static abi::ItemCustodyAuditV2);

pub fn require_external_item_custody_audit()
-> Result<ExternalItemCustodyAudit, InterfaceUnavailable> {
    // SAFETY: this is the complete published v2 table.
    unsafe { crate::require_interface(abi::ITEM_CUSTODY_AUDIT, 2) }.map(ExternalItemCustodyAudit)
}

impl ExternalItemCustodyAudit {
    /// Scan physical storage and foreign save-global archives. The caller must
    /// audit its excluded archive and all live references itself.
    pub fn clear<F: FnMut(&[u8]) -> bool>(
        self,
        world: World<'_>,
        own: crate::saved_data::Key,
        mut conflicts: F,
    ) -> bool {
        // SAFETY: the world, key and predicate are borrowed synchronously.
        unsafe {
            (self.0.clear_external)(
                world.raw(),
                own.0,
                (&raw mut conflicts).cast(),
                custody_conflict::<F>,
            )
        }
    }
}

pub fn require_item_custody_audit() -> Result<ItemCustodyAudit, InterfaceUnavailable> {
    // SAFETY: this is the complete published v1 table.
    unsafe { crate::require_interface(abi::ITEM_CUSTODY_AUDIT, 1) }.map(ItemCustodyAudit)
}

impl ItemCustodyAudit {
    /// Reserve for explicit recovery operations. The predicate only inspects borrowed stack NBT.
    pub fn clear(self, world: World<'_>, conflicts: impl FnMut(&[u8]) -> bool) -> bool {
        fn call<F: FnMut(&[u8]) -> bool>(
            audit: ItemCustodyAudit,
            world: World<'_>,
            mut conflicts: F,
        ) -> bool {
            // SAFETY: the host borrows the predicate and world until return.
            unsafe {
                (audit.0.clear)(
                    world.raw(),
                    (&raw mut conflicts).cast(),
                    custody_conflict::<F>,
                )
            }
        }
        call(self, world, conflicts)
    }
}

unsafe extern "C" fn custody_conflict<F: FnMut(&[u8]) -> bool>(
    ctx: *mut std::ffi::c_void,
    raw: abi::Str,
) -> bool {
    crate::guard("item custody", true, || {
        // SAFETY: the host borrows the predicate and stack synchronously.
        unsafe { (&mut *ctx.cast::<F>())(raw.bytes()) }
    })
}

pub fn require_player_custody() -> Result<PlayerCustody, InterfaceUnavailable> {
    // SAFETY: require the entire published v3 table.
    unsafe { crate::require_interface(abi::ARCHIVE_ITEM_TRANSFER, 3) }.map(PlayerCustody)
}

impl PlayerCustody {
    /// Return false on conflict or unavailable authoritative player image.
    /// The predicate must only inspect the supplied bytes, not call the host.
    pub fn foreign_clear(
        self,
        world: World<'_>,
        except: Option<i32>,
        mut conflicts: impl FnMut(&[u8]) -> bool,
    ) -> bool {
        fn call<F: FnMut(&[u8]) -> bool>(
            custody: PlayerCustody,
            world: World<'_>,
            except: Option<i32>,
            conflicts: &mut F,
        ) -> bool {
            // SAFETY: callback and its context remain live throughout this call.
            unsafe {
                (custody.0.foreign_player_clear)(
                    world.raw(),
                    except.unwrap_or(-1),
                    (conflicts as *mut F).cast(),
                    custody_conflict::<F>,
                )
            }
        }
        call(self, world, except, &mut conflicts)
    }
}

pub fn require_archive_cell_transfers() -> Result<ArchiveCellTransfers, InterfaceUnavailable> {
    // SAFETY: the complete v2 table is required.
    unsafe { crate::require_interface(abi::ARCHIVE_ITEM_TRANSFER, 2) }.map(ArchiveCellTransfers)
}

pub fn require_archive_transfers() -> Result<ArchiveTransfers, InterfaceUnavailable> {
    // SAFETY: this is the complete published table.
    unsafe { crate::require_interface(abi::ARCHIVE_ITEM_TRANSFER, 1) }.map(ArchiveTransfers)
}

pub struct StackEdit<'a> {
    pub expected: &'a [u8],
    pub replacement: &'a [u8],
}

impl StackEdit<'_> {
    fn raw(&self) -> abi::StackCompare {
        abi::StackCompare {
            expected: abi::Str::new(self.expected),
            replacement: abi::Str::new(self.replacement),
        }
    }
}

pub struct DroppedItemEdit<'a> {
    pub entity: Entity<'a>,
    pub uuid: [u8; 16],
    pub stack: StackEdit<'a>,
}

pub struct ArchiveEdit<'a> {
    pub key: crate::saved_data::Key,
    pub expected: Option<&'a [u8]>,
    pub replacement: &'a [u8],
    pub slots: &'a [SlotEdit<'a>],
    pub selected: Option<u8>,
    pub selected_after: Option<u8>,
    pub cursor: Option<StackEdit<'a>>,
    pub item: Option<DroppedItemEdit<'a>>,
}

pub struct CellEdit<'a> {
    pub position: Pos,
    pub state: u32,
    pub incarnation: u64,
    pub expected: Option<&'a [u8]>,
    pub replacement_state: u32,
    pub replacement: Option<&'a [u8]>,
}

pub struct InventorySnapshot {
    pub slots: Vec<Vec<u8>>,
    pub selected: u8,
    pub cursor: Vec<u8>,
}

unsafe extern "C" fn snapshot_field(ctx: *mut std::ffi::c_void, key: u64, value: abi::Str) {
    // SAFETY: the host borrows the output array and field bytes for this call.
    let fields = unsafe { &mut *ctx.cast::<[Option<Vec<u8>>; 43]>() };
    if let Some(field) = usize::try_from(key).ok().and_then(|i| fields.get_mut(i)) {
        *field = Some(unsafe { value.bytes() }.to_vec());
    }
}

impl ArchiveTransfers {
    /// Outer None is unavailable, inner None is an absent key.
    pub fn read(self, world: World<'_>, key: crate::saved_data::Key) -> Option<Option<Vec<u8>>> {
        let mut bytes = Vec::new();
        // SAFETY: the output sink and world are borrowed.
        match unsafe { (self.0.read_archive)(world.raw(), key.0, crate::content::sink(&mut bytes)) }
        {
            1 => Some(None),
            2 => Some(Some(bytes)),
            _ => None,
        }
    }

    /// All slots (including empty slots), cursor and selection from one checked image.
    pub fn snapshot(self, player: Entity<'_>) -> Option<InventorySnapshot> {
        let mut fields: [Option<Vec<u8>>; 43] = std::array::from_fn(|_| None);
        let sink = abi::Sink {
            ctx: (&raw mut fields).cast(),
            put: snapshot_field,
        };
        // SAFETY: the player and output sink are live for the call.
        if !unsafe { (self.0.snapshot_player)(player.raw(), sink) } {
            return None;
        }
        let selected = fields[42].take()?;
        if selected.len() != 1 || selected[0] > 8 {
            return None;
        }
        let cursor = fields[41].take()?;
        let slots = fields.into_iter().take(41).collect::<Option<Vec<_>>>()?;
        Some(InventorySnapshot {
            slots,
            selected: selected[0],
            cursor,
        })
    }

    /// Compare exact archive bytes, physical slots, optional cursor and
    /// dropped item. Empty bytes denote an empty stack; absent archive is
    /// distinct from present empty. Unchanged slots can guard carrier identity.
    /// The mod is responsible for accounting inside opaque archive bytes.
    pub fn compare(self, world: World<'_>, player: Entity<'_>, edit: ArchiveEdit<'_>) -> bool {
        with_raw_archive(edit, |raw| {
            // SAFETY: the request and every borrowed descriptor are live for the call.
            unsafe { (self.0.compare)(world.raw(), player.raw(), raw) }
        })
    }
}

impl ArchiveCellTransfers {
    /// Journal a loaded cell state/entity transition together with the archive
    /// and player image. This version does not combine a dropped-item debit
    /// and cell transition in the same call.
    pub fn compare(
        self,
        world: World<'_>,
        player: Entity<'_>,
        edit: ArchiveEdit<'_>,
        cell: CellEdit<'_>,
    ) -> bool {
        with_raw_archive_cell(edit, cell, |raw, cell| {
            // SAFETY: both descriptors and all borrowed data remain live.
            unsafe { (self.0.compare_cell)(world.raw(), player.raw(), raw, cell) }
        })
    }
}

fn with_raw_archive_cell(
    edit: ArchiveEdit<'_>,
    cell: CellEdit<'_>,
    call: impl FnOnce(*const abi::ArchiveItemEdit, *const abi::ArchiveCellEdit) -> bool,
) -> bool {
    if edit.item.is_some()
        || (cell.incarnation == 0) != cell.expected.is_none()
        || cell.expected.is_some_and(<[u8]>::is_empty)
        || cell.replacement.is_some_and(<[u8]>::is_empty)
    {
        return false;
    }
    let cell = abi::ArchiveCellEdit {
        position: cell.position,
        state: cell.state,
        incarnation: cell.incarnation,
        expected: abi::Str::new(cell.expected.unwrap_or_default()),
        replacement_state: cell.replacement_state,
        replacement: abi::Str::new(cell.replacement.unwrap_or_default()),
    };
    with_raw_archive(edit, |raw| call(raw, &raw const cell))
}

fn with_raw_archive(
    edit: ArchiveEdit<'_>,
    call: impl FnOnce(&abi::ArchiveItemEdit) -> bool,
) -> bool {
    if edit.slots.len() > 41
        || edit.selected.is_some_and(|slot| slot > 8)
        || edit
            .selected_after
            .is_some_and(|slot| slot > 8 || edit.selected.is_none())
    {
        return false;
    }
    let slots: Vec<_> = edit
        .slots
        .iter()
        .map(|slot| abi::PlayerSlotEdit {
            slot: slot.slot,
            expected: abi::Str::new(slot.expected),
            replacement: abi::Str::new(slot.replacement),
        })
        .collect();
    let cursor = edit.cursor.as_ref().map(StackEdit::raw);
    let item = edit.item.as_ref().map(|item| abi::DroppedItemCompare {
        entity: item.entity.raw(),
        uuid: item.uuid,
        stack: item.stack.raw(),
    });
    let raw = abi::ArchiveItemEdit {
        key: edit.key.0,
        expected_present: edit.expected.is_some(),
        expected: abi::Str::new(edit.expected.unwrap_or_default()),
        replacement: abi::Str::new(edit.replacement),
        slots: slots.as_ptr(),
        slot_count: slots.len(),
        selected: edit.selected.map_or(-1, i32::from),
        selected_after: edit.selected_after.map_or(-1, i32::from),
        cursor: cursor.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
        item: item.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
    };
    call(&raw)
}

#[cfg(test)]
mod archive_cell_layout {
    #[test]
    fn v2_preserves_the_complete_v1_table() {
        assert_eq!(
            std::mem::offset_of!(crate::abi::ArchiveItemTransferV2, compare_cell),
            std::mem::size_of::<crate::abi::ArchiveItemTransferV1>(),
        );
    }

    #[test]
    fn v3_preserves_the_complete_v2_table() {
        assert_eq!(
            std::mem::offset_of!(crate::abi::ArchiveItemTransferV3, foreign_player_clear),
            std::mem::size_of::<crate::abi::ArchiveItemTransferV2>(),
        );
    }

    #[test]
    fn v5_preserves_the_complete_v4_table() {
        assert_eq!(
            std::mem::offset_of!(crate::abi::ArchiveItemTransferV5, compare_placement),
            std::mem::size_of::<crate::abi::ArchiveItemTransferV4>(),
        );
    }

    #[test]
    fn v6_preserves_the_placement_table() {
        assert_eq!(
            std::mem::offset_of!(crate::abi::ArchiveItemTransferV6, compare_levels),
            std::mem::size_of::<crate::abi::ArchiveItemTransferV5>()
        );
        assert_eq!(
            std::mem::offset_of!(crate::abi::ArchiveItemTransferV6, compare_points),
            std::mem::size_of::<crate::abi::ArchiveItemTransferV5>() + std::mem::size_of::<usize>()
        );
    }

    #[test]
    fn v4_preserves_the_complete_v3_table() {
        assert_eq!(
            std::mem::offset_of!(crate::abi::ArchiveItemTransferV4, compare_with_delay),
            std::mem::size_of::<crate::abi::ArchiveItemTransferV3>(),
        );
    }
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
        let Some(table) = self
            .0
            .upto(std::mem::offset_of!(abi::ItemTransferHooksV1, on_pickup))
        else {
            return Err(crate::RegistrationError::InvalidDefinition);
        };
        // SAFETY: registration is live during this call.
        crate::RegistrationError::from_code(unsafe {
            ((&raw const (*table).base.on_pickup).read())(reg.reg, pickup)
        })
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
        let Some(table) = self.0.upto(std::mem::offset_of!(
            abi::ItemTransferHooksV1,
            on_block_pick
        )) else {
            return Err(crate::RegistrationError::InvalidDefinition);
        };
        // SAFETY: registration is live during this call.
        crate::RegistrationError::from_code(unsafe {
            ((&raw const (*table).base.on_block_pick).read())(reg.reg, block_pick)
        })
    }

    /// Register a block-pick planner whose archive/player edit is committed
    /// by the host journal. The callback must perform no writes outside the
    /// supplied transaction capability.
    pub fn on_block_pick_journaled(
        self,
        reg: &mut crate::Registry<'_>,
        callback: JournaledBlockPick,
    ) -> Result<(), crate::RegistrationError> {
        if !std::ptr::fn_addr_eq(*JOURNALED_BLOCK_PICK.get_or_init(|| callback), callback) {
            return Err(crate::RegistrationError::InvalidDefinition);
        }
        let Some(table) = self.0.upto(std::mem::offset_of!(
            abi::ItemTransferHooksV1Journaled,
            on_block_pick_journaled
        )) else {
            return Err(crate::RegistrationError::InvalidDefinition);
        };
        // SAFETY: the appended function pointer is covered by the checked prefix.
        crate::RegistrationError::from_code(unsafe {
            ((&raw const (*table).on_block_pick_journaled).read())(reg.reg, journaled_block_pick)
        })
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

unsafe extern "C" fn journaled_block_pick(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::Str,
    context: *mut std::ffi::c_void,
    commit: abi::BlockPickCommitFn,
) -> bool {
    crate::guard("journaled block pick", false, || {
        let (Some(world), Some(player), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(player),
            JOURNALED_BLOCK_PICK.get(),
        ) else {
            return false;
        };
        // SAFETY: stack bytes and the host commit capability are borrowed for this callback.
        callback(
            world,
            player,
            unsafe { stack.bytes() },
            BlockPickTransaction {
                context,
                commit,
                _lifetime: std::marker::PhantomData,
            },
        )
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

/// Owner-aware all-or-nothing give backed by the host's durable journal.
#[derive(Clone, Copy)]
pub struct DurableGive(&'static abi::AtomicGiveV2);

pub fn require_durable_give() -> Result<DurableGive, InterfaceUnavailable> {
    // SAFETY: the complete v2 table is required.
    unsafe { crate::require_interface(abi::ATOMIC_GIVE, 2) }.map(DurableGive)
}

impl DurableGive {
    /// Compare a registered archive's exact current bytes and replace them
    /// with the debited image while inserting the entire stack. The caller
    /// must account for the stack in the opaque archive format.
    pub fn give_archive(
        self,
        world: World<'_>,
        player: Entity<'_>,
        stack: &[u8],
        key: crate::saved_data::Key,
        expected: &[u8],
        replacement: &[u8],
    ) -> bool {
        let archive = abi::OutputArchiveEdit {
            key: key.0,
            expected_present: true,
            expected: abi::Str::new(expected),
            replacement: abi::Str::new(replacement),
        };
        // SAFETY: all handles and descriptor bytes are borrowed for the call.
        unsafe { (self.0.give_archive)(world.raw(), player.raw(), abi::Str::new(stack), &archive) }
    }

    /// Compare and replace a native actor's exact opaque payload in the same
    /// durable transaction as the player's inventory credit.
    #[allow(clippy::too_many_arguments)]
    pub fn give_actor(
        self,
        world: World<'_>,
        player: Entity<'_>,
        stack: &[u8],
        actor: Entity<'_>,
        uuid: &[u8; 16],
        expected: &[u8],
        replacement: &[u8],
    ) -> bool {
        let payload = abi::ActorPayloadEdit {
            expected: abi::Str::new(expected),
            replacement: abi::Str::new(replacement),
        };
        // SAFETY: all handles and descriptor bytes are borrowed for the call.
        unsafe {
            (self.0.give_actor)(
                world.raw(),
                player.raw(),
                abi::Str::new(stack),
                actor.raw(),
                uuid,
                &payload,
            )
        }
    }
}

/// Owner-aware give that durably queues any excess as ground items.
#[derive(Clone, Copy)]
pub struct DurableOverflowGive(&'static abi::AtomicGiveV3);

pub fn require_durable_overflow_give() -> Result<DurableOverflowGive, InterfaceUnavailable> {
    // SAFETY: the complete v3 table is required.
    unsafe { crate::require_interface(abi::ATOMIC_GIVE, 3) }.map(DurableOverflowGive)
}

impl DurableOverflowGive {
    /// Debit the exact archive image, insert what fits and durably queue
    /// overflow at the player. Do not separately debit or drop the stack.
    pub fn give_archive(
        self,
        world: World<'_>,
        player: Entity<'_>,
        stack: &[u8],
        key: crate::saved_data::Key,
        expected: &[u8],
        replacement: &[u8],
    ) -> bool {
        let archive = abi::OutputArchiveEdit {
            key: key.0,
            expected_present: true,
            expected: abi::Str::new(expected),
            replacement: abi::Str::new(replacement),
        };
        // SAFETY: handles and descriptor bytes are borrowed for the call.
        unsafe {
            (self.0.give_archive_or_drop)(world.raw(), player.raw(), abi::Str::new(stack), &archive)
        }
    }

    /// Same transfer from an exact native actor payload and UUID.
    #[allow(clippy::too_many_arguments)]
    pub fn give_actor(
        self,
        world: World<'_>,
        player: Entity<'_>,
        stack: &[u8],
        actor: Entity<'_>,
        uuid: &[u8; 16],
        expected: &[u8],
        replacement: &[u8],
    ) -> bool {
        let payload = abi::ActorPayloadEdit {
            expected: abi::Str::new(expected),
            replacement: abi::Str::new(replacement),
        };
        // SAFETY: handles and descriptor bytes are borrowed for the call.
        unsafe {
            (self.0.give_actor_or_drop)(
                world.raw(),
                player.raw(),
                abi::Str::new(stack),
                actor.raw(),
                uuid,
                &payload,
            )
        }
    }
}

/// Durable give or drop from an exact loaded custom block entity.
#[derive(Clone, Copy)]
pub struct DurableBlockOverflowGive(&'static abi::AtomicGiveV4);

#[derive(Clone, Copy)]
pub struct DurableMobOverflowGive(&'static abi::AtomicGiveV5);

pub fn require_durable_mob_overflow_give() -> Result<DurableMobOverflowGive, InterfaceUnavailable> {
    // SAFETY: this is the published atomic-give v5 table.
    unsafe { crate::require_interface(abi::ATOMIC_GIVE, 5) }.map(DurableMobOverflowGive)
}

impl DurableMobOverflowGive {
    /// Give the complete stack or durably drop overflow and change the loaded
    /// mob and optional archive in the same recovery decision. A missing stack
    /// commits only the mob and archive. Use outside staged hand callbacks.
    #[allow(clippy::too_many_arguments)]
    pub fn give(
        self,
        world: World<'_>,
        player: Entity<'_>,
        mob: Entity<'_>,
        uuid: [u8; 16],
        stack: Option<&[u8]>,
        state: crate::native_entity::PayloadEdit<'_>,
        archive: Option<crate::block_output::ArchiveEdit<'_>>,
    ) -> bool {
        let payload = abi::ActorPayloadEdit {
            expected: abi::Str::new(state.expected),
            replacement: abi::Str::new(state.replacement),
        };
        let archive = archive.map(|edit| abi::OutputArchiveEdit {
            key: edit.key.0,
            expected_present: edit.expected.is_some(),
            expected: edit.expected.map_or(abi::Str::EMPTY, abi::Str::new),
            replacement: abi::Str::new(edit.replacement),
        });
        // SAFETY: descriptors and all handles are borrowed for this call.
        unsafe {
            (self.0.give_mob_or_drop)(
                world.raw(),
                player.raw(),
                stack.map_or(abi::Str::EMPTY, abi::Str::new),
                mob.raw(),
                &raw const uuid,
                &raw const payload,
                archive
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }
}

pub fn require_durable_block_overflow_give()
-> Result<DurableBlockOverflowGive, InterfaceUnavailable> {
    // SAFETY: the complete v4 table is required.
    unsafe { crate::require_interface(abi::ATOMIC_GIVE, 4) }.map(DurableBlockOverflowGive)
}

impl DurableBlockOverflowGive {
    /// Debit the complete guarded block entity image, insert what fits and
    /// durably queue overflow at the player. The caller owns item accounting.
    pub fn give_block(
        self,
        world: World<'_>,
        player: Entity<'_>,
        stack: &[u8],
        block: BlockEntityEdit<'_>,
    ) -> bool {
        let cell = abi::ContentEntityEdit {
            position: block.position,
            state: block.expected.state,
            incarnation: block.expected.incarnation,
            expected: abi::Str::new(&block.expected.nbt),
            replacement: abi::Str::new(block.replacement),
        };
        // SAFETY: all handles and descriptor bytes are borrowed for the call.
        unsafe {
            (self.0.give_block_or_drop)(world.raw(), player.raw(), abi::Str::new(stack), &cell)
        }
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
    /// conservation in its own opaque NBT. Hosts with durable block comparison
    /// journal the player and block together; slot-only calls remain live.
    /// Older hosts provide only live atomicity.
    /// Use compare_archive for transfers to or from a registered saved-data owner.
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

    pub fn require_block_drop(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::PlayerItemTransactionV1,
                compare_block_drop
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::PLAYER_ITEM_TRANSACTION,
                version: 1,
            })
    }

    /// Journal an exact player slot change, block entity change and drop at the player.
    /// The caller accounts for the entire output and must neither insert nor spawn it separately.
    pub fn compare_block_drop(
        self,
        world: World<'_>,
        player: Entity<'_>,
        slot: SlotEdit<'_>,
        entity: BlockEntityEdit<'_>,
        drop: &[u8],
    ) -> bool {
        let Some(table) = self.0.upto(std::mem::offset_of!(
            abi::PlayerItemTransactionV1,
            compare_block_drop
        )) else {
            return false;
        };
        let slot = abi::PlayerSlotEdit {
            slot: slot.slot,
            expected: abi::Str::new(slot.expected),
            replacement: abi::Str::new(slot.replacement),
        };
        let cell = abi::ContentEntityEdit {
            position: entity.position,
            state: entity.expected.state,
            incarnation: entity.expected.incarnation,
            expected: abi::Str::new(&entity.expected.nbt),
            replacement: abi::Str::new(entity.replacement),
        };
        // SAFETY: the appended field and all borrowed descriptors are live for this call.
        unsafe {
            ((&raw const (*table).compare_block_drop).read())(
                world.raw(),
                player.raw(),
                &slot,
                &cell,
                abi::Str::new(drop),
            )
        }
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

    /// Require atomic inventory edits during a staged item-use callback.
    pub fn require_item_use(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::PlayerItemTransactionV1,
                compare_item_use
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::PLAYER_ITEM_TRANSACTION,
                version: 1,
            })
    }

    /// Compare live slots and the pending item-use hand copies together. At least
    /// one edit must replace a borrowed hand. Success mirrors the final hands.
    pub fn compare_item_use(
        self,
        world: World<'_>,
        player: Entity<'_>,
        slots: &[SlotEdit<'_>],
    ) -> bool {
        let Some(table) = self.0.upto(std::mem::offset_of!(
            abi::PlayerItemTransactionV1,
            compare_item_use
        )) else {
            return false;
        };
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
        // SAFETY: upto checked the function pointer, and the handles and edits are borrowed.
        unsafe {
            ((&raw const (*table).compare_item_use).read())(
                world.raw(),
                player.raw(),
                edits.as_ptr(),
                edits.len(),
            )
        }
    }

    /// Require the appended durable plain-slot archive transaction.
    pub fn require_archive_compare(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::PlayerItemTransactionV1,
                compare_archive
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::PLAYER_ITEM_TRANSACTION,
                version: 1,
            })
    }

    /// Compare 1–37 main/offhand slots and the exact registered archive image
    /// in one durable decision. Do not separately write the archive.
    /// The caller owns item accounting in the opaque archive format.
    pub fn compare_archive(
        self,
        world: World<'_>,
        player: Entity<'_>,
        slots: &[SlotEdit<'_>],
        key: crate::saved_data::Key,
        expected: Option<&[u8]>,
        replacement: &[u8],
    ) -> bool {
        let Some(table) = self.0.upto(std::mem::offset_of!(
            abi::PlayerItemTransactionV1,
            compare_archive
        )) else {
            return false;
        };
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
        let archive = abi::OutputArchiveEdit {
            key: key.0,
            expected_present: expected.is_some(),
            expected: abi::Str::new(expected.unwrap_or_default()),
            replacement: abi::Str::new(replacement),
        };
        // SAFETY: upto checked the appended pointer; handles and edits are borrowed.
        unsafe {
            ((&raw const (*table).compare_archive).read())(
                world.raw(),
                player.raw(),
                edits.as_ptr(),
                edits.len(),
                &archive,
            )
        }
    }

    /// Compare all physical slots, including equipped armor, atomically.
    /// For a durable exchange with a saved-data owner, use
    /// require_equipped_archive_transactions instead.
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
