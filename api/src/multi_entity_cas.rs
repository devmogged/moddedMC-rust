//! Durable exact comparison of multiple loaded content block entities.

use crate::{
    InterfaceUnavailable, Player, abi,
    content::{EntitySnapshot, World},
    require_interface,
};

#[derive(Clone, Copy)]
pub struct MultiEntityCas(&'static abi::MultiEntityCasV1);

#[derive(Clone, Copy)]
pub struct MultiEntityArchiveCas(&'static abi::MultiEntityCasV1Archive);

#[derive(Clone, Copy)]
pub struct MultiEntityPlayerCas(&'static abi::MultiEntityCasV2);

#[derive(Clone, Copy)]
pub struct MultiCellPlayerPlacement(&'static abi::MultiEntityCasV2Placement);

#[derive(Clone, Copy)]
pub struct AdmittedCellPlacement(&'static abi::AdmittedCellPlacementV1);

#[derive(Clone, Copy)]
pub struct ArchivedCellPickup(&'static abi::AdmittedCellPlacementV2);

#[derive(Clone, Copy)]
pub struct PlainPlayerPlacement(&'static abi::AdmittedCellPlacementV3);

#[derive(Clone, Copy)]
pub struct CreativePlainOverwrite(&'static abi::AdmittedCellPlacementV4);

#[derive(Clone, Copy)]
pub struct MultiCellPlayerReplacement(&'static abi::MultiEntityCasV2Replacement);

#[derive(Clone, Copy)]
pub struct MultiCellPlayerRemoval(&'static abi::MultiEntityCasV2Removal);

#[derive(Clone, Copy)]
pub struct PlayerCellOutput(&'static abi::MultiEntityCasV3);

#[derive(Clone, Copy)]
pub struct PlayerCellSettlement(&'static abi::MultiEntityCasV4);

#[derive(Clone, Copy)]
pub struct MenuCellSettlement(
    unsafe extern "C" fn(abi::WorldRef, abi::EntityRef, *const abi::MenuCellEdit) -> bool,
    bool,
);

#[derive(Clone, Copy)]
pub struct CellOutput(&'static abi::MultiEntityCasV6);

#[derive(Clone, Copy)]
pub struct MenuPlayerSettlement(&'static abi::MultiEntityCasV7);

pub fn require_menu_player() -> Result<MenuPlayerSettlement, InterfaceUnavailable> {
    // SAFETY: v7 appends the player-only registered menu settlement.
    unsafe { require_interface(abi::MULTI_ENTITY_CAS, 7) }.map(MenuPlayerSettlement)
}

pub struct PlayerMenuEdit<'a> {
    pub menu: (crate::inventory_menu::MenuKind, u64),
    pub selected: u8,
    pub cursor: crate::player_transactions::StackEdit<'a>,
    pub slots: &'a [crate::player_transactions::SlotEdit<'a>],
}

impl MenuPlayerSettlement {
    /// Save the exact carried result and cursor in a single player image.
    /// Include the selected slot as a guard, even if unchanged. Physical
    /// slots 0–35 and the explicit offhand are allowed; equipment is not.
    /// The caller owns resource accounting inside these stack images.
    /// A managed catalogue may call from its current registered gesture; a
    /// catalogue view alone is not a player-result authorization.
    pub fn compare(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        edit: PlayerMenuEdit<'_>,
    ) -> bool {
        if edit.selected > 8 || !(1..=37).contains(&edit.slots.len()) {
            return false;
        }
        let slots = encode_slots(edit.slots);
        let (kind, inventory) = edit.menu;
        let raw = abi::MenuPlayerEdit {
            kind: kind.0,
            inventory,
            cursor: edit.cursor.raw(),
            slots: slots.as_ptr(),
            slot_count: slots.len(),
            selected: edit.selected,
        };
        // SAFETY: the checked table and exact image slices are borrowed until return.
        unsafe { (self.0.compare_menu_player)(world.raw(), player.raw(), &raw const raw) }
    }
}

pub fn require_output() -> Result<CellOutput, InterfaceUnavailable> {
    // SAFETY: this is the complete v6 table.
    unsafe { require_interface(abi::MULTI_ENTITY_CAS, 6) }.map(CellOutput)
}

impl CellOutput {
    /// Commit exact block-entity edits and queue complete stacks at a loaded position.
    /// An empty output list uses the v1 comparison. The caller accounts for opaque contents.
    pub fn compare(
        self,
        world: World<'_>,
        participants: &[Participant<'_>],
        drops: &[&[u8]],
        position: [f64; 3],
        motion: [f64; 3],
    ) -> bool {
        if drops.len() > abi::MAX_BLOCK_BREAK_DROPS {
            return false;
        }
        let Some(edits) = encode_participants(participants) else {
            return false;
        };
        let drops = drops
            .iter()
            .map(|stack| abi::Str::new(stack))
            .collect::<Vec<_>>();
        // SAFETY: descriptors and stack payloads live until the synchronous call returns.
        unsafe {
            (self.0.compare_output)(
                world.raw(),
                edits.as_ptr(),
                edits.len(),
                drops.as_ptr(),
                drops.len(),
                abi::Vec3(position),
                abi::Vec3(motion),
            )
        }
    }
}

pub fn require_menu() -> Result<MenuCellSettlement, InterfaceUnavailable> {
    // SAFETY: v5 appends the registered menu settlement operation.
    unsafe { require_interface::<abi::MultiEntityCasV5>(abi::MULTI_ENTITY_CAS, 5) }
        .map(|table| MenuCellSettlement(table.compare_menu, false))
}

/// Require the distinct v8 capability before replacing legacy result slots with actual
/// typed catalogue gestures. Cells must belong to this menu module; archives and
/// dropped items are not accepted. A failed comparison spends nothing; do not retry
/// the same click through the old result path.
pub fn require_catalogue_menu() -> Result<MenuCellSettlement, InterfaceUnavailable> {
    // SAFETY: v8 appends the named catalogue entry; older tables are never reinterpreted.
    unsafe { require_interface::<abi::MultiEntityCasV8>(abi::MULTI_ENTITY_CAS, 8) }
        .map(|table| MenuCellSettlement(table.compare_catalogue_menu, false))
}

/// Atomically settle one paid typed catalogue gesture whose transformed item cannot fit.
/// Supply exactly one serialized count-one drop, no archive, and either the menu owner's
/// loaded cell preimages or no cells for storage owned by the player's exact held stack.
/// A refusal spends nothing; never spawn an item separately or retry via an older path.
pub fn require_catalogue_overflow() -> Result<MenuCellSettlement, InterfaceUnavailable> {
    // SAFETY: the version check guarantees the complete appended overflow entrypoint.
    unsafe { require_interface::<abi::MultiEntityCasV9>(abi::MULTI_ENTITY_CAS, 9) }
        .map(|table| MenuCellSettlement(table.compare_catalogue_overflow, true))
}

#[derive(Clone, Copy)]
pub struct MenuHotbarDebit(&'static abi::MultiEntityCasV11);

/// Only the real managed number-key offer may decrease under an owned archive witness.
pub fn require_menu_hotbar_debit() -> Result<MenuHotbarDebit, InterfaceUnavailable> {
    // SAFETY: append-only v11 contains the ticket accessor and compare entry.
    unsafe { require_interface(abi::MULTI_ENTITY_CAS, 11) }.map(MenuHotbarDebit)
}

pub(crate) unsafe fn hotbar_debit_ticket(
    action: *const abi::InventoryMenuAction,
) -> Option<crate::inventory_menu::HotbarDebitTicket> {
    let table = require_menu_hotbar_debit().ok()?.0;
    // SAFETY: the caller lends the exact current host action.
    std::num::NonZeroU64::new(unsafe { (table.action_hotbar_debit_ticket)(action) })
        .map(crate::inventory_menu::HotbarDebitTicket)
}

pub struct MenuHotbarDebitRequest<'a> {
    pub menu: (crate::inventory_menu::MenuKind, u64),
    pub ticket: crate::inventory_menu::HotbarDebitTicket,
    pub payer: crate::player_transactions::SlotEdit<'a>,
    pub selected: u8,
    pub selected_stack: &'a [u8],
    pub members: &'a [Participant<'a>],
    pub archive: crate::containers::ArchiveWitness<'a>,
}

impl MenuHotbarDebit {
    /// Consume one exact number-key offer under the same live menu and unchanged saved bank.
    /// No cursor replacement, outputs, archive write, or extra slot edits are admitted.
    pub fn compare(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        request: MenuHotbarDebitRequest<'_>,
    ) -> bool {
        request.payer.slot <= 8
            && compare_menu_swap_debit(self.0.compare_menu_hotbar_debit, world, player, request)
    }
}

/// Admit the real offhand SWAP on explicitly listed managed controls.
#[derive(Clone, Copy)]
pub struct MenuOffhandDebit(&'static abi::MultiEntityCasV13);

pub fn require_menu_offhand_debit() -> Result<MenuOffhandDebit, InterfaceUnavailable> {
    // SAFETY: v13 includes its complete independent offhand route.
    unsafe { require_interface(abi::MULTI_ENTITY_CAS, 13) }.map(MenuOffhandDebit)
}

impl MenuOffhandDebit {
    /// The same read-only control may independently opt in the physical offhand.
    pub fn allow(
        self,
        player: &crate::Player<'_>,
        kind: crate::inventory_menu::MenuKind,
        inventory: u64,
        slots: u64,
    ) -> bool {
        // SAFETY: the live player and current view are borrowed for this call.
        unsafe { (self.0.allow_menu_offhand)(player.raw, kind.0, inventory, slots) }
    }

    pub(crate) unsafe fn press<'a>(
        self,
        raw: *const abi::InventoryMenuAction,
    ) -> Option<crate::inventory_menu::HotbarPress<'a>> {
        // SAFETY: a registered, active menu callback lends the exact offer.
        let press = unsafe { (self.0.action_menu_offhand)(raw) };
        (press.slot == abi::MENU_SWAP_OFFHAND).then(|| crate::inventory_menu::HotbarPress {
            slot: press.slot,
            // SAFETY: the immutable physical offer lives through that callback.
            stack: unsafe { press.stack.bytes() },
        })
    }

    /// Decrease exactly the live physical offhand (native slot 40) without paying a result.
    pub fn compare(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        request: MenuHotbarDebitRequest<'_>,
    ) -> bool {
        request.payer.slot == u32::from(abi::MENU_SWAP_OFFHAND)
            && compare_menu_swap_debit(self.0.compare_menu_offhand_debit, world, player, request)
    }
}

fn compare_menu_swap_debit(
    compare: unsafe extern "C" fn(
        abi::WorldRef,
        abi::EntityRef,
        *const abi::MenuHotbarArchiveDebit,
    ) -> bool,
    world: World<'_>,
    player: crate::entities::Entity<'_>,
    request: MenuHotbarDebitRequest<'_>,
) -> bool {
    if request.selected > 8
        || !(1..=2).contains(&request.members.len())
        || request.archive.expected.is_empty()
    {
        return false;
    }
    let Some(guards) = menu_debit_guards(request.members) else {
        return false;
    };
    let raw = abi::MenuHotbarArchiveDebit {
        kind: request.menu.0.0,
        inventory: request.menu.1,
        ticket: request.ticket.0.get(),
        payer: request.payer.raw(),
        selected: request.selected,
        selected_stack: abi::Str::new(request.selected_stack),
        guards: guards.as_ptr(),
        guard_count: guards.len(),
        archive: abi::GuardedArchiveWitness {
            key: request.archive.key.0,
            expected: abi::Str::new(request.archive.expected),
        },
    };
    // SAFETY: all handles, immutable preimages and exact debit live through the call.
    unsafe { compare(world.raw(), player.raw(), &raw const raw) }
}

#[derive(Clone, Copy)]
pub struct MenuCursorDebit(&'static abi::MultiEntityCasV12);

/// Require the optional exact same-variant cursor debit under an owned archive witness.
pub fn require_menu_cursor_debit() -> Result<MenuCursorDebit, InterfaceUnavailable> {
    // SAFETY: v12 is the complete optional cursor suffix.
    unsafe { require_interface(abi::MULTI_ENTITY_CAS, 12) }.map(MenuCursorDebit)
}

pub(crate) unsafe fn cursor_debit_ticket(
    action: *const abi::InventoryMenuAction,
) -> Option<crate::inventory_menu::CursorDebitTicket> {
    let table = require_menu_cursor_debit().ok()?.0;
    // SAFETY: only an active Host callback lends this context.
    std::num::NonZeroU64::new(unsafe { (table.action_cursor_debit_ticket)(action) })
        .map(crate::inventory_menu::CursorDebitTicket)
}

pub struct MenuCursorDebitRequest<'a> {
    pub menu: (crate::inventory_menu::MenuKind, u64),
    pub ticket: crate::inventory_menu::CursorDebitTicket,
    pub cursor: crate::player_transactions::StackEdit<'a>,
    pub selected: u8,
    pub selected_stack: &'a [u8],
    pub members: &'a [Participant<'a>],
    pub archive: crate::containers::ArchiveWitness<'a>,
}

impl MenuCursorDebit {
    /// Grant one real view's read-only controls the primary-button cursor route.
    /// It does not enable shift, custom presentation, or other buttons.
    pub fn allow(
        self,
        player: &Player<'_>,
        kind: crate::inventory_menu::MenuKind,
        inventory: u64,
        slots: u64,
    ) -> bool {
        // SAFETY: borrowed actor and finite view mask live through the call.
        unsafe { (self.0.allow_menu_cursor_debit)(player.raw, kind.0, inventory, slots) }
    }

    /// Decrease only the offered cursor from the captured live click. The selected
    /// slot, physical owner members, and exact archive are read witnesses.
    pub fn compare(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        request: MenuCursorDebitRequest<'_>,
    ) -> bool {
        if request.selected > 8
            || !(1..=2).contains(&request.members.len())
            || request.archive.expected.is_empty()
        {
            return false;
        }
        let Some(guards) = menu_debit_guards(request.members) else {
            return false;
        };
        let raw = abi::MenuCursorArchiveDebit {
            kind: request.menu.0.0,
            inventory: request.menu.1,
            ticket: request.ticket.0.get(),
            cursor: request.cursor.raw(),
            selected: request.selected,
            selected_stack: abi::Str::new(request.selected_stack),
            guards: guards.as_ptr(),
            guard_count: guards.len(),
            archive: abi::GuardedArchiveWitness {
                key: request.archive.key.0,
                expected: abi::Str::new(request.archive.expected),
            },
        };
        // SAFETY: the caller's exact witnesses and immutable input are borrowed synchronously.
        unsafe { (self.0.compare_menu_cursor_debit)(world.raw(), player.raw(), &raw const raw) }
    }
}

fn menu_debit_guards(members: &[Participant<'_>]) -> Option<Vec<abi::OutputCellGuard>> {
    members
        .iter()
        .map(|member| {
            (member.expected.nbt == member.replacement).then_some(abi::OutputCellGuard {
                position: member.position,
                state: member.expected.state,
                incarnation: member.expected.incarnation,
                expected: abi::Str::new(&member.expected.nbt),
            })
        })
        .collect()
}

pub struct MenuEdit<'a> {
    pub menu: (crate::inventory_menu::MenuKind, u64),
    pub selected: u8,
    pub cursor: crate::player_transactions::StackEdit<'a>,
    pub slots: &'a [crate::player_transactions::SlotEdit<'a>],
    pub cells: &'a [Participant<'a>],
    pub archive: Option<crate::block_output::ArchiveEdit<'a>>,
    pub drops: &'a [&'a [u8]],
}

impl MenuCellSettlement {
    /// Deliver a managed result in one recoverable decision. Include the
    /// selected slot as a guard even when unchanged. The caller accounts for
    /// every input, result and overflow stack.
    pub fn compare(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        edit: MenuEdit<'_>,
    ) -> bool {
        if edit.selected > 8
            || !(1..=41).contains(&edit.slots.len())
            || edit.drops.len() > abi::MAX_MENU_CELL_DROPS
            || (self.1
                && (edit.slots.len() > 37 || edit.archive.is_some() || edit.drops.len() != 1))
        {
            return false;
        }
        let cells = if self.1 && edit.cells.is_empty() {
            Vec::new()
        } else {
            let Some(cells) = encode_participants(edit.cells) else {
                return false;
            };
            cells
        };
        let slots = encode_slots(edit.slots);
        let archive = edit.archive.map(crate::block_output::raw_archive);
        let drops = edit
            .drops
            .iter()
            .map(|item| abi::Str::new(item))
            .collect::<Vec<_>>();
        let (kind, inventory) = edit.menu;
        let raw = abi::MenuCellEdit {
            kind: kind.0,
            inventory,
            cursor: edit.cursor.raw(),
            slots: slots.as_ptr(),
            slot_count: slots.len(),
            cells: cells.as_ptr(),
            cell_count: cells.len(),
            archive: archive
                .as_ref()
                .map_or(std::ptr::null(), std::ptr::from_ref),
            drops: drops.as_ptr(),
            drop_count: drops.len(),
            selected: edit.selected,
        };
        // SAFETY: all handles, arrays and stack images live through this call.
        unsafe { (self.0)(world.raw(), player.raw(), &raw const raw) }
    }
}

pub fn require_player_cells() -> Result<PlayerCellSettlement, InterfaceUnavailable> {
    // SAFETY: this is the complete published v4 table.
    unsafe { require_interface(abi::MULTI_ENTITY_CAS, 4) }.map(PlayerCellSettlement)
}

pub fn require_player_output() -> Result<PlayerCellOutput, InterfaceUnavailable> {
    // SAFETY: this is the complete published v3 table.
    unsafe { require_interface(abi::MULTI_ENTITY_CAS, 3) }.map(PlayerCellOutput)
}

pub fn require_player() -> Result<MultiEntityPlayerCas, InterfaceUnavailable> {
    // SAFETY: this is the complete published v2 table.
    unsafe { require_interface(abi::MULTI_ENTITY_CAS, 2) }.map(MultiEntityPlayerCas)
}

pub fn require_player_placement() -> Result<MultiCellPlayerPlacement, InterfaceUnavailable> {
    // SAFETY: request the complete append-only placement table.
    unsafe { require_interface(abi::MULTI_ENTITY_CAS, 2) }.map(MultiCellPlayerPlacement)
}

pub fn require_admitted_placement() -> Result<AdmittedCellPlacement, InterfaceUnavailable> {
    // SAFETY: require the complete independently versioned admission table.
    unsafe { require_interface(abi::ADMITTED_CELL_PLACEMENT, 1) }.map(AdmittedCellPlacement)
}

pub fn require_archived_pickup() -> Result<ArchivedCellPickup, InterfaceUnavailable> {
    // SAFETY: v2 includes the complete archive-backed removal operation.
    unsafe { require_interface(abi::ADMITTED_CELL_PLACEMENT, 2) }.map(ArchivedCellPickup)
}

pub fn require_plain_placement() -> Result<PlainPlayerPlacement, InterfaceUnavailable> {
    // SAFETY: negotiate the complete version with native plain-cell settlement.
    unsafe { require_interface(abi::ADMITTED_CELL_PLACEMENT, 3) }.map(PlainPlayerPlacement)
}

pub fn require_creative_plain_overwrite() -> Result<CreativePlainOverwrite, InterfaceUnavailable> {
    // SAFETY: negotiate the complete version with the separate Creative overwrite.
    unsafe { require_interface(abi::ADMITTED_CELL_PLACEMENT, 4) }.map(CreativePlainOverwrite)
}

pub struct PlainPlacement<'a> {
    pub position: abi::Pos,
    pub before: u32,
    pub after: u32,
    pub face: u8,
    pub payment: Option<crate::player_transactions::SlotEdit<'a>>,
    pub guard: Option<crate::player_transactions::SlotEdit<'a>>,
}

impl PlainPlayerPlacement {
    /// Place an exact native vanilla full block, not a scripted state write.
    /// Supply the same native face that should yield the requested state.
    /// A Survival payment must remove exactly one matching block item. A
    /// Creative placement requires an unchanged hotbar guard instead. The
    /// position, permissions, native result and stock must still agree.
    pub fn place(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        placement: PlainPlacement<'_>,
    ) -> bool {
        let payment = placement.payment.map(|edit| edit.raw());
        let guard = placement.guard.map(|edit| edit.raw());
        let raw = abi::PlainPlayerPlacement {
            position: placement.position,
            before: placement.before,
            after: placement.after,
            face: placement.face,
            payment: payment
                .as_ref()
                .map_or(std::ptr::null(), std::ptr::from_ref),
            guard: guard.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
        };
        // SAFETY: world, player and initialized descriptors are borrowed for this call.
        unsafe { (self.0.place_plain)(world.raw(), player.raw(), &raw const raw) }
    }
}

impl CreativePlainOverwrite {
    /// Replace one occupied dry ordinary native full cube in Creative only.
    /// The supplied before/after must be exact ordinary single-state native
    /// cubes without specialized behaviour. No payment or drops; V3 remains unchanged.
    pub fn overwrite(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        placement: PlainPlacement<'_>,
    ) -> bool {
        let Some(guard) = placement.guard else {
            return false;
        };
        if placement.payment.is_some() {
            return false;
        }
        let guard = guard.raw();
        let raw = abi::PlainPlayerPlacement {
            position: placement.position,
            before: placement.before,
            after: placement.after,
            face: placement.face,
            payment: std::ptr::null(),
            guard: &raw const guard,
        };
        // SAFETY: world, player and the initialized exact guard are borrowed for this call.
        unsafe { (self.0.overwrite_creative_plain)(world.raw(), player.raw(), &raw const raw) }
    }
}

pub fn require_player_replacement() -> Result<MultiCellPlayerReplacement, InterfaceUnavailable> {
    // SAFETY: request the complete append-only replacement table.
    unsafe { require_interface(abi::MULTI_ENTITY_CAS, 2) }.map(MultiCellPlayerReplacement)
}

pub fn require_player_removal() -> Result<MultiCellPlayerRemoval, InterfaceUnavailable> {
    // SAFETY: require the complete append-only removal table.
    unsafe { require_interface(abi::MULTI_ENTITY_CAS, 2) }.map(MultiCellPlayerRemoval)
}

impl ArchivedCellPickup {
    /// Recover an owned multiblock into exact player slots in one decision.
    /// Include the existing archive and every cell's snapshot. The caller
    /// accounts for the returned stacks. No world drops are generated.
    pub fn remove(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        slots: &[crate::player_transactions::SlotEdit<'_>],
        cells: &[crate::block_output::CellEdit<'_>],
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        archive.expected.is_some()
            && valid_removals(cells)
            && compare_player_states(
                self.0.remove_archived,
                world,
                player,
                slots,
                cells,
                Some(archive),
            )
    }
}

fn valid_removals(cells: &[crate::block_output::CellEdit<'_>]) -> bool {
    cells.iter().all(|cell| {
        (cell.incarnation == 0) == cell.expected.is_none()
            && cell.replacement.is_none()
            && cell.state != cell.replacement_state
    })
}

impl MultiCellPlayerRemoval {
    /// Journal removal of existing custom blocks and exact player slots.
    /// The host verifies build permission, protection, and the replacement fluid.
    /// The caller accounts for all items; no block drops are generated.
    pub fn remove(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        slots: &[crate::player_transactions::SlotEdit<'_>],
        cells: &[crate::block_output::CellEdit<'_>],
    ) -> bool {
        valid_removals(cells)
            && compare_player_states(self.0.remove_player, world, player, slots, cells, None)
    }
}

impl MultiCellPlayerPlacement {
    /// Place a complete plan into loaded replaceable cells and commit exact slot and archive changes.
    /// The caller chooses the target cells and owns all gameplay checks and item accounting.
    pub fn place(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        slots: &[crate::player_transactions::SlotEdit<'_>],
        cells: &[crate::block_output::CellEdit<'_>],
        archive: Option<crate::block_output::ArchiveEdit<'_>>,
    ) -> bool {
        if cells
            .iter()
            .any(|cell| cell.incarnation != 0 || cell.expected.is_some())
        {
            return false;
        }
        compare_player_states(self.0.place_player, world, player, slots, cells, archive)
    }
}

impl AdmittedCellPlacement {
    /// Journal a custom placement plan with native obstruction checks on the
    /// selected cells, and bounds, border and admission checks on every cell.
    /// Protected destinations require a changed archive owned by their mod.
    /// Mask bit i selects cell i; at least one bit is required. The caller
    /// chooses the destination plan and owns exact item accounting.
    pub fn place(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        slots: &[crate::player_transactions::SlotEdit<'_>],
        cells: &[crate::block_output::CellEdit<'_>],
        archive: Option<crate::block_output::ArchiveEdit<'_>>,
        collision_mask: u8,
    ) -> bool {
        if !(1..=41).contains(&slots.len())
            || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cells.len())
            || collision_mask == 0
            || u16::from(collision_mask) >> cells.len() != 0
            || cells
                .iter()
                .any(|cell| cell.incarnation != 0 || cell.expected.is_some())
        {
            return false;
        }
        let slots = encode_slots(slots);
        let cells = encode_cells(cells);
        let archive = archive.map(|archive| abi::OutputArchiveEdit {
            key: archive.key.0,
            expected_present: archive.expected.is_some(),
            expected: abi::Str::new(archive.expected.unwrap_or_default()),
            replacement: abi::Str::new(archive.replacement),
        });
        let edit = abi::AdmittedCellPlacement {
            slots: slots.as_ptr(),
            slot_count: slots.len(),
            cells: cells.as_ptr(),
            cell_count: cells.len(),
            archive: archive
                .as_ref()
                .map_or(std::ptr::null(), std::ptr::from_ref),
            collision_mask,
        };
        // SAFETY: handles, descriptor arrays and byte slices are borrowed synchronously.
        unsafe { (self.0.place_player)(world.raw(), player.raw(), &raw const edit) }
    }
}

impl MultiCellPlayerReplacement {
    /// Replace existing custom blocks with one exact journal decision.
    /// Use a zero incarnation and no NBT for an entityless preimage.
    /// The caller supplies complete preimages and owns the item accounting.
    pub fn replace(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        slots: &[crate::player_transactions::SlotEdit<'_>],
        cells: &[crate::block_output::CellEdit<'_>],
        archive: Option<crate::block_output::ArchiveEdit<'_>>,
    ) -> bool {
        if cells.iter().any(|cell| {
            (cell.incarnation == 0) != cell.expected.is_none()
                || cell.state == cell.replacement_state
        }) {
            return false;
        }
        compare_player_states(self.0.replace_player, world, player, slots, cells, archive)
    }
}

impl PlayerCellOutput {
    /// Journal loaded cells, exact player slots and item drops at the player's position.
    /// The caller supplies complete preimages and accounts for the output items.
    pub fn compare(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        slots: &[crate::player_transactions::SlotEdit<'_>],
        cells: &[crate::block_output::CellEdit<'_>],
        drops: &[&[u8]],
    ) -> bool {
        !drops.is_empty()
            && compare_player_output(
                self.0.compare_player_output,
                world,
                player,
                slots,
                cells,
                drops,
            )
    }
}

impl PlayerCellSettlement {
    /// Journal exact loaded cells and player slots, optionally publishing drops.
    /// In ordinary item use, include the active physical hand even if unchanged.
    pub fn compare(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        slots: &[crate::player_transactions::SlotEdit<'_>],
        cells: &[crate::block_output::CellEdit<'_>],
        drops: &[&[u8]],
    ) -> bool {
        compare_player_output(
            self.0.compare_player_cells,
            world,
            player,
            slots,
            cells,
            drops,
        )
    }
}

fn compare_player_output(
    compare: unsafe extern "C" fn(
        abi::WorldRef,
        abi::EntityRef,
        *const abi::PlayerCellOutput,
    ) -> bool,
    world: World<'_>,
    player: crate::entities::Entity<'_>,
    slots: &[crate::player_transactions::SlotEdit<'_>],
    cells: &[crate::block_output::CellEdit<'_>],
    drops: &[&[u8]],
) -> bool {
    let limit = abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS;
    if !(1..=41).contains(&slots.len())
        || !(1..=limit).contains(&cells.len())
        || drops.len() > limit
    {
        return false;
    }
    let slots = encode_slots(slots);
    let cells = encode_cells(cells);
    let drops = drops
        .iter()
        .map(|item| abi::Str::new(item))
        .collect::<Vec<_>>();
    let edit = abi::PlayerCellOutput {
        slots: slots.as_ptr(),
        slot_count: slots.len(),
        cells: cells.as_ptr(),
        cell_count: cells.len(),
        drops: drops.as_ptr(),
        drop_count: drops.len(),
    };
    // SAFETY: the handles, descriptors and stack bytes are borrowed for this call.
    unsafe { compare(world.raw(), player.raw(), &raw const edit) }
}

fn encode_slots(slots: &[crate::player_transactions::SlotEdit<'_>]) -> Vec<abi::PlayerSlotEdit> {
    slots
        .iter()
        .map(|slot| abi::PlayerSlotEdit {
            slot: slot.slot,
            expected: abi::Str::new(slot.expected),
            replacement: abi::Str::new(slot.replacement),
        })
        .collect()
}

fn encode_cells(cells: &[crate::block_output::CellEdit<'_>]) -> Vec<abi::OutputCellEdit> {
    cells
        .iter()
        .map(|cell| abi::OutputCellEdit {
            position: cell.position,
            state: cell.state,
            incarnation: cell.incarnation,
            expected: abi::Str::new(cell.expected.unwrap_or_default()),
            replacement_state: cell.replacement_state,
            replacement: abi::Str::new(cell.replacement.unwrap_or_default()),
        })
        .collect()
}

fn compare_player_states(
    compare: abi::PlayerCellStateCompare,
    world: World<'_>,
    player: crate::entities::Entity<'_>,
    slots: &[crate::player_transactions::SlotEdit<'_>],
    cells: &[crate::block_output::CellEdit<'_>],
    archive: Option<crate::block_output::ArchiveEdit<'_>>,
) -> bool {
    if !(1..=41).contains(&slots.len())
        || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cells.len())
    {
        return false;
    }
    let slots = encode_slots(slots);
    let cells = encode_cells(cells);
    let archive = archive.map(|archive| abi::OutputArchiveEdit {
        key: archive.key.0,
        expected_present: archive.expected.is_some(),
        expected: abi::Str::new(archive.expected.unwrap_or_default()),
        replacement: abi::Str::new(archive.replacement),
    });
    // SAFETY: the world, player and all descriptors are borrowed for the synchronous call.
    unsafe {
        compare(
            world.raw(),
            player.raw(),
            slots.as_ptr(),
            slots.len(),
            cells.as_ptr(),
            cells.len(),
            archive
                .as_ref()
                .map_or(std::ptr::null(), std::ptr::from_ref),
        )
    }
}

impl MultiEntityPlayerCas {
    /// Journal exact physical player slots (including equipment), loaded cells
    /// and an optional persisted archive. The cursor and selection are unchanged.
    pub fn compare_player(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        slots: &[crate::player_transactions::SlotEdit<'_>],
        participants: &[Participant<'_>],
        archive: Option<crate::block_output::ArchiveEdit<'_>>,
    ) -> bool {
        if !(1..=41).contains(&slots.len()) {
            return false;
        }
        let Some(edits) = encode_participants(participants) else {
            return false;
        };
        let slots = slots
            .iter()
            .map(|slot| abi::PlayerSlotEdit {
                slot: slot.slot,
                expected: abi::Str::new(slot.expected),
                replacement: abi::Str::new(slot.replacement),
            })
            .collect::<Vec<_>>();
        let archive = archive.map(|archive| abi::OutputArchiveEdit {
            key: archive.key.0,
            expected_present: archive.expected.is_some(),
            expected: abi::Str::new(archive.expected.unwrap_or_default()),
            replacement: abi::Str::new(archive.replacement),
        });
        // SAFETY: all handles, arrays and bytes are borrowed for this call.
        unsafe {
            (self.0.compare_player)(
                world.raw(),
                player.raw(),
                slots.as_ptr(),
                slots.len(),
                edits.as_ptr(),
                edits.len(),
                archive
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }
}

/// An exact preimage from `World::entity_snapshot` and its full replacement.
pub struct Participant<'a> {
    pub position: abi::Pos,
    pub expected: &'a EntitySnapshot,
    pub replacement: &'a [u8],
}

impl Participant<'_> {
    pub(crate) fn raw(&self) -> abi::ContentEntityEdit {
        abi::ContentEntityEdit {
            position: self.position,
            state: self.expected.state,
            incarnation: self.expected.incarnation,
            expected: abi::Str::new(&self.expected.nbt),
            replacement: abi::Str::new(self.replacement),
        }
    }
}

pub fn require() -> Result<MultiEntityCas, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:multi_entity_cas v1.
    unsafe { require_interface(abi::MULTI_ENTITY_CAS, 1) }.map(MultiEntityCas)
}

impl MultiEntityCas {
    /// Compare every participant and commit all replacements together.
    /// The caller owns resource accounting inside the opaque NBT.
    pub fn compare(self, world: World<'_>, participants: &[Participant<'_>]) -> bool {
        let Some(edits) = encode_participants(participants) else {
            return false;
        };
        // SAFETY: the world, edits and their NBT borrows live for this synchronous call.
        unsafe { (self.0.compare)(world.raw(), edits.as_ptr(), edits.len()) }
    }
}

pub fn require_archive() -> Result<MultiEntityArchiveCas, InterfaceUnavailable> {
    // SAFETY: the full appended table is required, including compare_archive.
    unsafe { require_interface(abi::MULTI_ENTITY_CAS, 1) }.map(MultiEntityArchiveCas)
}

impl MultiEntityArchiveCas {
    /// Atomically settle loaded cells and a registered archive. Unchanged cells
    /// are read-only guards; the archive replacement must differ.
    pub fn compare_archive(
        self,
        world: World<'_>,
        participants: &[Participant<'_>],
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        let Some(edits) = encode_participants(participants) else {
            return false;
        };
        let archive = abi::OutputArchiveEdit {
            key: archive.key.0,
            expected_present: archive.expected.is_some(),
            expected: abi::Str::new(archive.expected.unwrap_or_default()),
            replacement: abi::Str::new(archive.replacement),
        };
        // SAFETY: all descriptors and their borrows live for the synchronous call.
        unsafe {
            (self.0.compare_archive)(world.raw(), edits.as_ptr(), edits.len(), &raw const archive)
        }
    }
}

pub(crate) fn encode_participants(
    participants: &[Participant<'_>],
) -> Option<Vec<abi::ContentEntityEdit>> {
    if !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&participants.len()) {
        return None;
    }
    Some(participants.iter().map(Participant::raw).collect())
}

#[derive(Clone, Copy)]
pub struct ArchivedStates(&'static abi::ArchivedCellTransitionV2);

pub fn require_archived_states() -> Result<ArchivedStates, InterfaceUnavailable> {
    // SAFETY: the v2 lookup checks the full table size.
    unsafe { require_interface(abi::ARCHIVED_CELL_TRANSITION, 2) }.map(ArchivedStates)
}

impl ArchivedStates {
    /// Change block properties on exact loaded cells owned by the archive's mod.
    /// Provide the entire preimage. The host preserves the block and its entity NBT.
    pub fn compare(
        self,
        world: World<'_>,
        cells: &[crate::block_output::CellEdit<'_>],
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        if !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cells.len())
            || cells.iter().any(|c| {
                c.state == c.replacement_state
                    || c.replacement.is_some()
                    || (c.incarnation == 0) != c.expected.is_none()
                    || c.expected.is_some_and(<[u8]>::is_empty)
            })
        {
            return false;
        }
        let cells = encode_cells(cells);
        let archive = crate::block_output::raw_archive(archive);
        // SAFETY: descriptors and the underlying buffers are borrowed through this call.
        unsafe { (self.0.compare_states)(world.raw(), cells.as_ptr(), cells.len(), &archive) }
    }
}

/// Check for grouped plain placement before paying for a multi-cell result.
pub fn supports_archived_cells() -> bool {
    // SAFETY: the named version identifies the complete v3 table.
    unsafe { require_interface::<abi::ArchivedCellTransitionV3>(abi::ARCHIVED_CELL_TRANSITION, 3) }
        .is_ok()
}

/// Commit one paid placement group against exact, loaded plain cells.
pub fn compare_archived_cells(
    world: World<'_>,
    source: (abi::Pos, &EntitySnapshot),
    cells: &[(abi::Pos, u32, u32)],
    archive: crate::block_output::ArchiveEdit<'_>,
) -> bool {
    if !(2..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cells.len())
        || archive.expected.is_none()
    {
        return false;
    }
    // SAFETY: the named version identifies the complete v3 table.
    let Ok(api) = (unsafe {
        require_interface::<abi::ArchivedCellTransitionV3>(abi::ARCHIVED_CELL_TRANSITION, 3)
    }) else {
        return false;
    };
    let (source_pos, source) = source;
    let guard = abi::OutputCellGuard {
        position: source_pos,
        state: source.state,
        incarnation: source.incarnation,
        expected: abi::Str::new(&source.nbt),
    };
    let cells: Vec<_> = cells
        .iter()
        .map(
            |&(position, state, replacement_state)| abi::OutputCellEdit {
                position,
                state,
                incarnation: 0,
                expected: abi::Str::new(&[]),
                replacement_state,
                replacement: abi::Str::new(&[]),
            },
        )
        .collect();
    let archive = crate::block_output::raw_archive(archive);
    // SAFETY: the world and bounded, borrowed guard, cells and archive live for this call.
    unsafe {
        (api.compare_cells)(
            world.raw(),
            &raw const guard,
            cells.as_ptr(),
            cells.len(),
            &raw const archive,
        )
    }
}

/// Whether a paid machine can publish one new registered owned entity.
pub fn supports_archived_owned_cell() -> bool {
    // SAFETY: the named version identifies the complete v4 table.
    unsafe { require_interface::<abi::ArchivedCellTransitionV4>(abi::ARCHIVED_CELL_TRANSITION, 4) }
        .is_ok()
}

/// Place a new owned entity and retire the corresponding paid archive entry.
pub fn compare_archived_owned_cell(
    world: World<'_>,
    source: (abi::Pos, &EntitySnapshot),
    (position, before, after): (abi::Pos, u32, u32),
    fields: &[u8],
    archive: crate::block_output::ArchiveEdit<'_>,
) -> bool {
    if fields.is_empty() || archive.expected.is_none() {
        return false;
    }
    // SAFETY: the named version identifies the complete v4 table.
    let Ok(api) = (unsafe {
        require_interface::<abi::ArchivedCellTransitionV4>(abi::ARCHIVED_CELL_TRANSITION, 4)
    }) else {
        return false;
    };
    let (source_pos, source) = source;
    let guard = abi::OutputCellGuard {
        position: source_pos,
        state: source.state,
        incarnation: source.incarnation,
        expected: abi::Str::new(&source.nbt),
    };
    let cell = abi::OutputCellEdit {
        position,
        state: before,
        incarnation: 0,
        expected: abi::Str::new(&[]),
        replacement_state: after,
        replacement: abi::Str::new(fields),
    };
    let archive = crate::block_output::raw_archive(archive);
    // SAFETY: source data, fields and the owning archive are borrowed for the call.
    unsafe {
        (api.compare_owned_cell)(
            world.raw(),
            &raw const guard,
            &raw const cell,
            &raw const archive,
        )
    }
}

/// Journal a native plain-cell transition and the owning archive, while pinning
/// the unchanged loaded content carrier. Equal old and new states guard the cell.
pub fn compare_archived_cell(
    world: World<'_>,
    source: (abi::Pos, &EntitySnapshot),
    cell: (abi::Pos, u32, u32),
    archive: crate::block_output::ArchiveEdit<'_>,
) -> bool {
    // SAFETY: this is the complete published table.
    let Ok(api) = (unsafe {
        require_interface::<abi::ArchivedCellTransitionV1>(abi::ARCHIVED_CELL_TRANSITION, 1)
    }) else {
        return false;
    };
    let (source_pos, source) = source;
    let (position, state, replacement) = cell;
    let guard = abi::OutputCellGuard {
        position: source_pos,
        state: source.state,
        incarnation: source.incarnation,
        expected: abi::Str::new(&source.nbt),
    };
    let archive = abi::OutputArchiveEdit {
        key: archive.key.0,
        expected_present: archive.expected.is_some(),
        expected: abi::Str::new(archive.expected.unwrap_or_default()),
        replacement: abi::Str::new(archive.replacement),
    };
    // SAFETY: the world and both descriptor borrows remain live for the call.
    unsafe {
        (api.compare)(
            world.raw(),
            &raw const guard,
            position,
            state,
            replacement,
            &raw const archive,
        )
    }
}
