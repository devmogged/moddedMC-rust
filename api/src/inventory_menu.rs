//! Stock inventory screens for mod-owned items.

use std::{ffi::c_void, sync::OnceLock};

use crate::{
    InterfacePrefix, InterfaceUnavailable, Player, RegistrationError, Registry, abi,
    content::{self, World},
    guard, require_interface,
    saved_data::Key,
};

pub use crate::abi::{
    InventoryMenuControl as Control, InventoryMenuTarget as Target,
    MENU_ANY_SLOT as ANY_PLAYER_SLOT, MENU_CATALOGUE_SINGLE as CATALOGUE_SINGLE,
};

#[derive(Clone, Copy)]
pub struct Menus(&'static abi::InventoryMenuV1);

#[derive(Clone, Copy)]
pub struct Actions(&'static abi::InventoryMenuV1Actions);

#[derive(Clone, Copy)]
pub struct Validated(&'static abi::InventoryMenuV1Validity);

#[derive(Clone, Copy)]
pub struct Ghost(&'static abi::InventoryMenuV1Ghost);

#[derive(Clone, Copy)]
pub struct Openers(&'static abi::InventoryMenuV1Openers);

#[derive(Clone, Copy)]
pub struct Catalogue(&'static abi::InventoryMenuV1Catalogue);

#[derive(Clone, Copy)]
pub struct ManagedCatalogue(&'static abi::InventoryMenuManagedCatalogueV1);

pub fn require_managed_catalogue() -> Result<ManagedCatalogue, InterfaceUnavailable> {
    // SAFETY: the host exposes this independent table with a checked v1 size.
    unsafe { require_interface(abi::INVENTORY_MENU_MANAGED_CATALOGUE, 1) }.map(ManagedCatalogue)
}

impl ManagedCatalogue {
    /// Route sample clicks and selected input or player quick-moves to the catalogue callback.
    /// Enable after each managed open. The managed validity check still guards every click.
    pub fn allow(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        samples: u64,
        quick_move_inputs: u64,
        player_quick_move: bool,
    ) -> bool {
        if samples == 0 || ON_GHOST.get().is_none() {
            return false;
        }
        // SAFETY: only the static callback is retained beyond this call.
        unsafe {
            (self.0.allow)(
                player.raw,
                kind.0,
                inventory,
                samples,
                quick_move_inputs,
                player_quick_move,
                dispatch_ghost_click,
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct ComponentTitles(&'static abi::InventoryMenuV1ComponentTitle);

#[derive(Clone, Copy)]
pub struct Managed(InterfacePrefix<abi::InventoryMenuV1Managed>);

fn return_api() -> Result<&'static abi::InventoryMenuReturnV1, InterfaceUnavailable> {
    // SAFETY: the host publishes this separate, size-checked v1 table.
    unsafe { require_interface(abi::INVENTORY_MENU_RETURN, 1) }
}

fn dropping_api() -> Result<&'static abi::InventoryMenuReturnV2, InterfaceUnavailable> {
    // SAFETY: v2 retains the v1 table and appends the ground drop opener.
    unsafe { require_interface(abi::INVENTORY_MENU_RETURN, 2) }
}

/// Destination for a nonempty mask of private, takeable input slots on close.
#[derive(Clone, Copy)]
pub enum CloseInputs {
    Inventory(u64),
    Ground(u64),
}

fn recovery_api() -> Result<&'static abi::InventoryMenuRecoveryV1, InterfaceUnavailable> {
    // SAFETY: the host publishes this separate, size-checked v1 table.
    unsafe { require_interface(abi::INVENTORY_MENU_RECOVERY, 1) }
}

/// The cursor stack of a player's open menu view, for controls that take a held item.
#[derive(Clone, Copy)]
pub struct Cursor(InterfacePrefix<abi::InventoryMenuV1Managed>);

#[derive(Clone, Copy)]
pub struct ResultActions(&'static abi::InventoryMenuV1ResultActions);

pub fn require_result_actions() -> Result<ResultActions, InterfaceUnavailable> {
    // SAFETY: the complete result-action suffix is size checked.
    unsafe { crate::require_interface(abi::INVENTORY_MENU, 1) }.map(ResultActions)
}

impl ResultActions {
    /// Enable normal and shift clicks with any cursor on the listed managed control slots.
    pub fn allow(self, player: &Player<'_>, kind: MenuKind, inventory: u64, slots: u64) -> bool {
        // SAFETY: the player handle is borrowed for the call.
        unsafe { (self.0.allow_result_actions)(player.raw, kind.0, inventory, slots) }
    }
}

#[derive(Clone, Copy)]
pub struct HotbarActions(&'static abi::InventoryMenuHotbarActionsV1);

pub fn require_hotbar_actions() -> Result<HotbarActions, InterfaceUnavailable> {
    // SAFETY: the host publishes an independent, size-checked v1 table.
    unsafe { require_interface(abi::INVENTORY_MENU_HOTBAR_ACTIONS, 1) }.map(HotbarActions)
}

impl HotbarActions {
    /// Enable real 1–9 actions with an empty cursor on these managed, read-only controls.
    /// This routes a gesture only; the callback must compare/pay the physical hotbar stack.
    pub fn allow(self, player: &Player<'_>, kind: MenuKind, inventory: u64, slots: u64) -> bool {
        // SAFETY: the player handle is borrowed for this call.
        unsafe { (self.0.allow)(player.raw, kind.0, inventory, slots) }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct MenuKind(pub(crate) u64);

/// A pure filter over the full saved slots, evaluated once per shift-click.
/// Return a subset of the normal destinations. The commit must still validate the edit.
pub type RouteFilter = fn(&[u8], &[u8], &[Option<&[u8]>]) -> u64;
static ROUTE_FILTER: OnceLock<RouteFilter> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct RouteFilters(&'static abi::InventoryMenuV1RouteFilter);

pub fn require_route_filters() -> Result<RouteFilters, InterfaceUnavailable> {
    // SAFETY: the checked prefix includes restrict_routes.
    unsafe { require_interface(abi::INVENTORY_MENU, 1) }.map(RouteFilters)
}

impl RouteFilters {
    pub fn register(self, filter: RouteFilter) -> Result<(), RegistrationError> {
        ROUTE_FILTER
            .set(filter)
            .map_err(|_| RegistrationError::DuplicateId)
    }

    /// Enable the registered filter after each managed open that needs it.
    pub fn enable(self, player: &Player<'_>, kind: MenuKind, inventory: u64) -> bool {
        // SAFETY: the player is borrowed and the callback is static.
        ROUTE_FILTER.get().is_some()
            && unsafe {
                (self.0.restrict_routes)(player.raw, kind.0, inventory, dispatch_route_filter)
            }
    }
}

#[derive(Clone, Copy)]
pub struct Access {
    pub take: bool,
    pub insert: bool,
}

/// Managed slot extraction policy. Infinite slots retain a saved seed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Infinity {
    #[default]
    Finite,
    Survival,
    Admin,
}

impl Infinity {
    fn bits(self) -> u8 {
        match self {
            Self::Finite => 0,
            Self::Survival => abi::MENU_INFINITE,
            Self::Admin => abi::MENU_INFINITE_ADMIN,
        }
    }
}

pub struct ActionSlots<'a> {
    pub world: World<'a>,
    pub access: &'a [Access],
    pub controls: &'a [Control],
}

pub struct Action<'a> {
    pub player: Player<'a>,
    pub world: World<'a>,
    pub inventory: u64,
    pub tag: u64,
    pub quick_move: bool,
    hotbar: Option<HotbarPress<'a>>,
    offhand: Option<HotbarPress<'a>>,
    hotbar_debit_ticket: Option<HotbarDebitTicket>,
    cursor_debit_ticket: Option<CursorDebitTicket>,
}

/// Single-use native SWAP preimage tied to the current managed view.
#[derive(Clone, Copy)]
pub struct HotbarDebitTicket(pub(crate) std::num::NonZeroU64);

/// One actual primary-button pickup receipt; cannot be synthesized by presentation.
#[derive(Clone, Copy)]
pub struct CursorDebitTicket(pub(crate) std::num::NonZeroU64);

#[derive(Clone, Copy)]
pub struct HotbarPress<'a> {
    pub slot: u8,
    pub stack: &'a [u8],
}

impl<'a> Action<'a> {
    /// An ordinary click forwarded by an existing SDK route, without a native hotbar offer.
    pub const fn click(
        player: Player<'a>,
        world: World<'a>,
        inventory: u64,
        tag: u64,
        quick_move: bool,
    ) -> Self {
        Self {
            player,
            world,
            inventory,
            tag,
            quick_move,
            hotbar: None,
            offhand: None,
            hotbar_debit_ticket: None,
            cursor_debit_ticket: None,
        }
    }

    /// One-use receipt for the same native hotbar action; absent on older hosts.
    pub const fn hotbar_debit_ticket(&self) -> Option<HotbarDebitTicket> {
        self.hotbar_debit_ticket
    }

    /// The one-use actual Pay/Primary cursor press, if this view enabled it.
    pub const fn cursor_debit_ticket(&self) -> Option<CursorDebitTicket> {
        self.cursor_debit_ticket
    }

    /// Exact physical hotbar offer at the opted-in native number-key action, not a client guess.
    pub const fn hotbar(&self) -> Option<HotbarPress<'_>> {
        self.hotbar
    }

    /// The real opted-in offhand SWAP, including an empty physical offhand.
    pub const fn offhand(&self) -> Option<HotbarPress<'_>> {
        self.offhand
    }
}

/// Immutable per-view context for checking whether the backing inventory is still accessible.
pub struct ValiditySlots<'a> {
    pub world: World<'a>,
    pub access: &'a [Access],
    pub context: &'a [u8],
}

/// A private, immutable projection of an item's samples and controls.
pub struct GhostSlots<'a> {
    pub world: World<'a>,
    pub rows: u8,
    pub samples: u64,
    pub context: &'a [u8],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GhostClickKind {
    Pickup,
    QuickMove,
    Drag,
}

pub struct GhostClick<'a> {
    pub player: Player<'a>,
    pub world: World<'a>,
    pub inventory: u64,
    pub context: &'a [u8],
    pub kind: GhostClickKind,
    pub slot: Option<usize>,
    pub player_slot: Option<usize>,
    pub button: i32,
    pub drag_slots: u64,
    pub stack: Option<&'a [u8]>,
    pub cursor: Option<&'a [u8]>,
}

pub struct ManagedSlots<'a> {
    pub world: World<'a>,
    pub access: &'a [Access],
    pub controls: &'a [Control],
    pub context: &'a [u8],
}

pub struct Validity<'a> {
    pub player: Player<'a>,
    pub world: World<'a>,
    pub inventory: u64,
    pub context: &'a [u8],
}

pub struct Change<'a> {
    pub world: World<'a>,
    pub player_uuid: [u8; 16],
    pub inventory: u64,
    stacks: &'a [abi::Str],
    overflow: &'a [abi::Str],
    raw: &'a abi::InventoryMenuChange,
}

impl<'a> Change<'a> {
    /// Exact saved stacks before the host's trial click, including empty slots.
    /// Compare with the current backing record before committing a replacement.
    /// None on older hosts or if the preimage is unavailable.
    pub fn before_slots(&self) -> Option<impl ExactSizeIterator<Item = Option<&'a [u8]>>> {
        let api = before_slots_api().ok()?;
        let mut before = vec![abi::Str::EMPTY; self.stacks.len()];
        // SAFETY: the checked extension borrows the live transaction and fills
        // the output array; each returned byte slice lives through the callback.
        if !unsafe {
            ((*api).before_slots)(self.raw.transaction, before.as_mut_ptr(), before.len())
        } {
            return None;
        }
        Some(before.into_iter().map(|stack| {
            // SAFETY: the host keeps the preimage bytes alive for the callback.
            (stack.len != 0).then(|| unsafe { stack.bytes() })
        }))
    }

    pub fn slots(&self) -> impl ExactSizeIterator<Item = Option<&'a [u8]>> {
        self.stacks.iter().map(|stack| {
            // SAFETY: every stack is borrowed until the callback returns.
            (stack.len != 0).then(|| unsafe { stack.bytes() })
        })
    }

    /// Displaced stacks that did not fit. Save them with the proposed slots on commit.
    pub fn overflow(&self) -> impl ExactSizeIterator<Item = &'a [u8]> {
        // SAFETY: every nonempty overflow stack is borrowed until the callback returns.
        self.overflow.iter().map(|stack| unsafe { stack.bytes() })
    }

    /// Save the same archive replacement and reserve the XP payout in the menu journal.
    pub fn commit_experience(&mut self, key: Key, value: &[u8], amount: u32) -> bool {
        if amount == 0 {
            return self.commit(key, value);
        }
        // SAFETY: this is the complete published experience output v1 table.
        let Ok(api) = (unsafe {
            require_interface::<abi::InventoryMenuExperienceV1>(abi::INVENTORY_MENU_EXPERIENCE, 1)
        }) else {
            return false;
        };
        // SAFETY: the transaction and archive bytes live through this call.
        unsafe { (api.commit)(self.raw.transaction, key.0, abi::Str::new(value), amount) }
    }

    /// Compare the backing archive and persist its replacement with this click.
    pub fn commit_checked(
        &mut self,
        checked: crate::saved_data::CheckedSavedData,
        edit: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        let edit = crate::block_output::raw_archive(edit);
        // SAFETY: the live menu transaction and both images are lent for this call.
        unsafe { (checked.0.commit_menu)(self.raw.transaction, &raw const edit) }
    }

    /// Save the mod's replacement record. Only a successful commit applies the click.
    pub fn commit(&mut self, key: Key, value: &[u8]) -> bool {
        // SAFETY: transaction and bytes live for this synchronous call.
        unsafe { (self.raw.commit)(self.raw.transaction, key.0, abi::Str::new(value)) }
    }
}

#[derive(Clone, Copy)]
pub struct ManagedContentExperience(&'static abi::InventoryMenuExperienceV2);

/// Negotiate XP publication coupled to a physical managed menu's owned backing.
pub fn require_managed_content_experience() -> Result<ManagedContentExperience, InterfaceUnavailable>
{
    // SAFETY: v2 includes the exact cell-backed XP suffix.
    unsafe { require_interface(abi::INVENTORY_MENU_EXPERIENCE, 2) }.map(ManagedContentExperience)
}

impl ManagedContentExperience {
    /// Commit the current managed result, its actual backing, and the visit's native XP orbs.
    pub fn commit(
        self,
        change: &mut ManagedChange<'_>,
        cells: &[crate::multi_entity_cas::Participant<'_>],
        archive: Option<crate::block_output::ArchiveEdit<'_>>,
        amount: u32,
    ) -> bool {
        if amount == 0 || !(1..=2).contains(&cells.len()) {
            return false;
        }
        let Some(cells) = crate::multi_entity_cas::encode_participants(cells) else {
            return false;
        };
        let archive = archive.map(crate::block_output::raw_archive);
        let raw = abi::ManagedContentExperience {
            cells: cells.as_ptr(),
            cell_count: cells.len(),
            archive: archive
                .as_ref()
                .map_or(std::ptr::null(), std::ptr::from_ref),
            amount,
        };
        // SAFETY: the actual managed trial owns its transaction; the descriptors are borrowed.
        unsafe { (self.0.commit_content)(change.change.raw.transaction, &raw const raw) }
    }
}

pub struct ManagedChange<'a> {
    pub change: Change<'a>,
    pub context: &'a [u8],
    raw: &'a abi::InventoryMenuManagedChange,
}

#[derive(Clone, Copy)]
pub struct WornCargoMenu(&'static abi::WornCargoMenuV1);

pub fn require_worn_cargo_menu() -> Result<WornCargoMenu, InterfaceUnavailable> {
    // SAFETY: the full independent named v1 table is required.
    unsafe { require_interface(abi::WORN_CARGO_MENU, 1) }.map(WornCargoMenu)
}

impl WornCargoMenu {
    /// Bind the real player's worn cargo view to an item and pressed action
    /// both already registered by this same mod. The tag is the real native
    /// item insertion exclusion; no arbitrary saved-stack mutation callback.
    pub fn register(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        action: &str,
        blocked_tag: &str,
    ) -> Result<(), RegistrationError> {
        // SAFETY: all registration strings are borrowed for this call.
        RegistrationError::from_code(unsafe {
            (self.0.register)(reg.reg, item.into(), action.into(), blocked_tag.into())
        })
    }

    /// Request the negotiated real 73-slot native player inventory only from
    /// the registered actual pressed action. The full count-one worn chest
    /// image is compared again on acknowledgement. True means OFFER queued,
    /// not a paid edit or an open screen. Old clients are left untouched.
    pub fn request(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        item: &str,
        complete_worn_image: &[u8],
    ) -> bool {
        if complete_worn_image.is_empty() {
            return false;
        }
        // SAFETY: the real callback context and complete bytes are borrowed.
        unsafe {
            (self.0.request)(
                world.raw(),
                player.raw(),
                item.into(),
                abi::Str::new(complete_worn_image),
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct ManagedMobTransactions(&'static abi::ManagedMobTransactionsV1);

pub struct MobStateEdit<'a> {
    pub uuid: [u8; 16],
    pub position: [f64; 3],
    pub expected: &'a [u8],
    pub replacement: &'a [u8],
}

pub fn require_managed_mob_transactions() -> Result<ManagedMobTransactions, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:managed_mob_transactions v1.
    unsafe { require_interface(abi::MANAGED_MOB_TRANSACTIONS, 1) }.map(ManagedMobTransactions)
}

#[derive(Clone, Copy)]
pub struct ManagedMobDelivery(&'static abi::ManagedMobTransactionsV2);

pub fn require_managed_mob_delivery() -> Result<ManagedMobDelivery, InterfaceUnavailable> {
    // SAFETY: this requires the complete version-two table.
    unsafe { require_interface(abi::MANAGED_MOB_TRANSACTIONS, 2) }.map(ManagedMobDelivery)
}

impl ManagedMobDelivery {
    /// Take a single paid item from the touching exact ground stack. The recipient must be a
    /// registered living mob with no occupied off hand. Run on the serial world tick, outside
    /// the native goal's entity mutation scope. Normal native pickup events still apply.
    pub fn pick_up_one(
        self,
        world: content::World<'_>,
        mob: crate::entities::Entity<'_>,
        item: crate::entities::Entity<'_>,
        expected: &[u8],
    ) -> bool {
        // SAFETY: handles and stack bytes are borrowed for the synchronous call.
        unsafe { (self.0.pick_up_one)(world.raw(), mob.raw(), item.raw(), abi::Str::new(expected)) }
    }

    /// Atomically settle an exact stack debit and one nearby managed inventory on the serial
    /// world tick, outside the native goal's entity mutation scope.
    /// Absent replacement clears the off hand; an exact uninserted remainder can stay held.
    pub fn settle_cell(
        self,
        world: content::World<'_>,
        mob: crate::entities::Entity<'_>,
        expected: &[u8],
        replacement: Option<&[u8]>,
        edit: crate::player_transactions::BlockEntityEdit<'_>,
    ) -> bool {
        let cell = abi::ContentEntityEdit {
            position: edit.position,
            state: edit.expected.state,
            incarnation: edit.expected.incarnation,
            expected: abi::Str::new(&edit.expected.nbt),
            replacement: abi::Str::new(edit.replacement),
        };
        // SAFETY: handles, stacks and the exact cell are borrowed until the call returns.
        unsafe {
            (self.0.settle_cell)(
                world.raw(),
                mob.raw(),
                abi::Str::new(expected),
                abi::Str::new(replacement.unwrap_or_default()),
                &raw const cell,
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct ManagedMobCustody(&'static abi::ManagedMobTransactionsV3);

pub fn require_managed_mob_custody() -> Result<ManagedMobCustody, InterfaceUnavailable> {
    // SAFETY: this requests the complete published version-three table.
    unsafe { require_interface(abi::MANAGED_MOB_TRANSACTIONS, 3) }.map(ManagedMobCustody)
}

pub struct MobHandsRelease<'a> {
    pub uuid: [u8; 16],
    pub position: [f64; 3],
    /// None leaves this hand untouched; Some(empty) requires an actually empty hand.
    pub main: Option<&'a [u8]>,
    pub off: Option<&'a [u8]>,
    /// One exact compound owned by the registered actor's module, if required.
    pub data: Option<MobCustodyData<'a>>,
}

pub struct MobCustodyData<'a> {
    pub key: &'a str,
    pub expected: &'a [u8],
    pub replacement: &'a [u8],
}

impl MobCustodyData<'_> {
    fn raw(&self) -> abi::ActorDataEdit {
        abi::ActorDataEdit {
            key: abi::Str::new(self.key.as_bytes()),
            expected: abi::Str::new(self.expected),
            replacement: abi::Str::new(self.replacement),
        }
    }
}

impl ManagedMobCustody {
    /// Tests the released entity session tick count, not the persisted or merged item Age.
    pub fn mature_item(self, world: World<'_>, item: crate::entities::Entity<'_>) -> bool {
        // SAFETY: both handles are borrowed for the synchronous observation.
        unsafe { (self.0.mature_item)(world.raw(), item.raw()) }
    }

    /// The owner calls this on its ordinary serial world tick. The exact owner-data
    /// witness is checked again after the native pickup event, before the physical debit.
    pub fn pick_up_mature_one(
        self,
        world: World<'_>,
        mob: crate::entities::Entity<'_>,
        item: crate::entities::Entity<'_>,
        expected: &[u8],
        key: &str,
        state: &[u8],
    ) -> bool {
        let data = MobCustodyData {
            key,
            expected: state,
            replacement: state,
        }
        .raw();
        // SAFETY: handles, stack and exact owner-state witness remain borrowed for the call.
        unsafe {
            (self.0.pick_up_mature_one)(
                world.raw(),
                mob.raw(),
                item.raw(),
                abi::Str::new(expected),
                &raw const data,
            )
        }
    }

    /// The serial registered owner may release only actual native selected hands.
    /// No caller-provided output stack or drop position is admitted.
    pub fn release_hands(
        self,
        world: World<'_>,
        mob: crate::entities::Entity<'_>,
        edit: MobHandsRelease<'_>,
    ) -> bool {
        let data = edit.data.as_ref().map(MobCustodyData::raw);
        let selected = u8::from(edit.main.is_some()) | (u8::from(edit.off.is_some()) << 1);
        let raw = abi::ManagedMobHandsRelease {
            uuid: edit.uuid,
            position: abi::Vec3(edit.position),
            selected,
            main: abi::Str::new(edit.main.unwrap_or_default()),
            off: abi::Str::new(edit.off.unwrap_or_default()),
            data: data.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
        };
        // SAFETY: handles and every exact image remain borrowed until the call returns.
        unsafe { (self.0.release_hands)(world.raw(), mob.raw(), &raw const raw) }
    }
}

impl ManagedMobTransactions {
    /// Commit the proposed menu click and exact registered mob state together.
    /// The caller validates menu ownership and maps its backing slot images to
    /// the opaque state. Supply the current mob UUID and position alongside it.
    pub fn commit(
        self,
        change: &mut ManagedChange<'_>,
        mob: crate::entities::Entity<'_>,
        edit: MobStateEdit<'_>,
    ) -> bool {
        let edit = abi::ManagedMobStateEdit {
            uuid: edit.uuid,
            position: abi::Vec3(edit.position),
            expected: abi::Str::new(edit.expected),
            replacement: abi::Str::new(edit.replacement),
        };
        // SAFETY: the managed change, mob and edit are borrowed for this call.
        unsafe { (self.0.commit)(change.change.raw.transaction, mob.raw(), &raw const edit) }
    }
}

#[derive(Clone, Copy)]
pub struct ReturnSlot(&'static abi::InventoryMenuReturnSlotV1);

pub fn require_return_slot() -> Result<ReturnSlot, InterfaceUnavailable> {
    // SAFETY: this is the published managed return slot v1 interface.
    unsafe { require_interface(abi::INVENTORY_MENU_RETURN_SLOT, 1) }.map(ReturnSlot)
}

impl ReturnSlot {
    /// A closing workstation returns one slot at a time, even if a player
    /// could not normally take that input while the menu was open.
    pub fn slot(self, change: &ManagedChange<'_>) -> Option<u8> {
        // SAFETY: the transaction lives for the managed callback.
        u8::try_from(unsafe { (self.0.slot)(change.change.raw.transaction) }).ok()
    }
}

impl ManagedChange<'_> {
    /// Credit a committed manual cooking result. The host derives actual
    /// removed counts from this change. Recipe IDs must still resolve in the
    /// machine's live recipe book; do not include automated or retired awards.
    pub fn record_cooking_result(&mut self, slots: &[u8], recipes: &[&str]) -> bool {
        // SAFETY: the interface is optional and contains this one synchronous call.
        let Ok(table) = (unsafe {
            require_interface::<abi::ManagedCookingAwardsV1>(abi::MANAGED_COOKING_AWARDS, 1)
        }) else {
            return false;
        };
        if slots.is_empty() || slots.len() > 8 || recipes.len() > 4096 {
            return false;
        }
        let recipes: Vec<_> = recipes.iter().map(|id| abi::Str::from(*id)).collect();
        // SAFETY: the active managed change and both slices remain borrowed during record.
        unsafe {
            (table.record)(
                self.raw,
                slots.as_ptr(),
                slots.len(),
                recipes.as_ptr(),
                recipes.len(),
            )
        }
    }

    /// Commit block entity data under the menu transaction lock. The snapshot must
    /// belong to this view's original incarnation, and its decoded slots must
    /// match the click's preimage. A concurrent write or replacement rejects the click.
    /// Hosts with the managed block checkpoint support journal the player image
    /// and backing cell together before publishing the click.
    pub fn commit_block_entity(
        &mut self,
        position: abi::Pos,
        expected: &content::EntitySnapshot,
        replacement: &[u8],
    ) -> bool {
        let world = self.change.world;
        self.commit_external(|| world.compare_entity(position, expected, replacement))
    }

    /// Write the backing record while the host holds the inventory transaction lock.
    /// A false return must leave the record unchanged.
    /// A successful legacy callback can checkpoint the host-owned player image,
    /// but does not guarantee atomic durability of the separate backing record.
    pub fn commit_external<F: FnOnce() -> bool>(&mut self, persist: F) -> bool {
        let mut persist = Some(persist);
        // SAFETY: the host calls the borrowed closure synchronously, at most once.
        unsafe {
            (self.raw.commit_external)(
                self.change.raw.transaction,
                (&raw mut persist).cast(),
                persist_external::<F>,
            )
        }
    }
}

unsafe extern "C" fn persist_external<F: FnOnce() -> bool>(context: *mut c_void) -> bool {
    guard("inventory menu persistence", false, || {
        // SAFETY: the caller borrows a live Option<F> for this synchronous invocation.
        unsafe { &mut *context.cast::<Option<F>>() }
            .take()
            .is_some_and(|persist| persist())
    })
}

pub type OnChange = fn(Change<'_>);
static ON_CHANGE: OnceLock<OnChange> = OnceLock::new();
pub type OnAction = fn(Action<'_>);
static ON_ACTION: OnceLock<OnAction> = OnceLock::new();
pub type OnValidity = fn(Validity<'_>) -> bool;
static ON_VALIDITY: OnceLock<OnValidity> = OnceLock::new();
pub type OnGhostClick = fn(GhostClick<'_>);
static ON_GHOST: OnceLock<(OnValidity, OnGhostClick)> = OnceLock::new();
pub type OnManagedChange = fn(ManagedChange<'_>);
pub type OnAccept = fn(&[u8], u8, &[u8]) -> bool;
pub type OnRoute = fn(&[u8], &[u8]) -> u64;
static ON_MANAGED_CHANGE: OnceLock<OnManagedChange> = OnceLock::new();
static ON_MANAGED_ACTION: OnceLock<OnAction> = OnceLock::new();
static ON_MANAGED_VALIDITY: OnceLock<OnValidity> = OnceLock::new();
static ON_ACCEPT: OnceLock<OnAccept> = OnceLock::new();
static ON_ROUTE: OnceLock<OnRoute> = OnceLock::new();

pub fn require() -> Result<Menus, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: this is the named versioned C table.
    unsafe { require_interface(abi::INVENTORY_MENU, 1) }.map(Menus)
}

pub fn require_actions() -> Result<Actions, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: this checks for the full table including the actions extension.
    unsafe { require_interface(abi::INVENTORY_MENU, 1) }.map(Actions)
}

pub fn require_validity() -> Result<Validated, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: require the append-only table including the validity extension.
    unsafe { require_interface(abi::INVENTORY_MENU, 1) }.map(Validated)
}

/// Require stock menu opener tracking for a live block entity.
pub fn require_openers() -> Result<Openers, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: the size-checked table includes the opener tracking suffix.
    unsafe { require_interface(abi::INVENTORY_MENU, 1) }.map(Openers)
}

pub fn require_catalogue() -> Result<Catalogue, InterfaceUnavailable> {
    // SAFETY: this is the C layout for the size-gated inventory-menu suffix.
    unsafe { require_interface(abi::INVENTORY_MENU, 1) }.map(Catalogue)
}

/// Require native component titles for validated stock menus.
pub fn require_component_titles() -> Result<ComponentTitles, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: the table size includes the published component title suffix.
    unsafe { require_interface(abi::INVENTORY_MENU, 1) }.map(ComponentTitles)
}

fn display_name_api() -> Result<&'static abi::InventoryMenuV1DisplayNames, InterfaceUnavailable> {
    // SAFETY: both optional name fields are inside the required size-checked suffix.
    unsafe { require_interface(abi::INVENTORY_MENU, 1) }
}

pub fn require_managed() -> Result<Managed, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: this is the named v1 table; the required final field covers the full extension.
    unsafe {
        InterfacePrefix::require(
            abi::INVENTORY_MENU,
            1,
            std::mem::offset_of!(abi::InventoryMenuV1Managed, open_limited),
        )
    }
    .map(Managed)
}

pub fn require_cursor() -> Result<Cursor, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: this is the named v1 table; the required final field covers the cursor extension.
    unsafe {
        InterfacePrefix::require(
            abi::INVENTORY_MENU,
            1,
            std::mem::offset_of!(abi::InventoryMenuV1Managed, replace_cursor),
        )
    }
    .map(Cursor)
}

fn before_slots_api() -> Result<*const abi::InventoryMenuV1BeforeSlots, InterfaceUnavailable> {
    // SAFETY: this is the named append-only v1 table; require the whole new field.
    unsafe {
        InterfacePrefix::<abi::InventoryMenuV1BeforeSlots>::require(
            abi::INVENTORY_MENU,
            1,
            size_of::<abi::InventoryMenuV1BeforeSlots>(),
        )
    }
    .map(|api| api.ptr)
}

/// Require the preimage extension before registering a change callback.
pub fn require_before_slots() -> Result<(), InterfaceUnavailable> {
    content::require()?;
    before_slots_api().map(|_| ())
}

/// Require the host's joint saved-data, player inventory and cursor journal.
/// A preimage-only host is insufficient. Saves that cannot safely participate
/// in the checkpoint are rejected rather than falling back to an archive write.
/// This does not cover arbitrary external block/entity persistence callbacks.
pub fn require_durable_checkpoint() -> Result<(), InterfaceUnavailable> {
    require_before_slots()?;
    // SAFETY: this named v1 table is append-only; the full extension is required.
    let api: &abi::InventoryMenuV1Checkpoint =
        unsafe { require_interface(abi::INVENTORY_MENU, 1) }?;
    if api.checkpoint_version >= abi::MENU_CHECKPOINT_VERSION {
        Ok(())
    } else {
        Err(InterfaceUnavailable {
            name: abi::INVENTORY_MENU,
            version: 1,
        })
    }
}

impl Cursor {
    fn table(self) -> Option<*const abi::InventoryMenuV1Managed> {
        self.0.upto(std::mem::offset_of!(
            abi::InventoryMenuV1Managed,
            replace_cursor
        ))
    }

    /// Lets these control slots (one bit per slot) fire while the cursor holds a stack.
    /// Call after each open; a reopened view starts with none.
    pub fn accept(self, player: &Player<'_>, kind: MenuKind, inventory: u64, slots: u64) -> bool {
        // SAFETY: the checked table and borrowed player are live for this call.
        self.table().is_some_and(|api| unsafe {
            ((*api).accept_cursor)(player.raw, kind.0, inventory, slots)
        })
    }

    /// The saved cursor stack, empty bytes for an empty cursor, or None without an open view.
    pub fn get(self, player: &Player<'_>, kind: MenuKind, inventory: u64) -> Option<Vec<u8>> {
        let api = self.table()?;
        let mut out = Vec::new();
        // SAFETY: the host writes into the borrowed sink before returning.
        unsafe { ((*api).cursor)(player.raw, kind.0, inventory, content::sink(&mut out)) }
            .then_some(out)
    }

    /// Checks an unchanged cursor preimage on current hosts. Empty bytes are an empty stack.
    /// Actual replacements must use a durable participant transaction, such as
    /// [crate::player_transactions::ArchiveTransfers::compare], with the cursor edit.
    pub fn replace(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        expected: &[u8],
        replacement: &[u8],
    ) -> bool {
        // SAFETY: the checked table, player and stack bytes are borrowed for this call.
        self.table().is_some_and(|api| unsafe {
            ((*api).replace_cursor)(
                player.raw,
                kind.0,
                inventory,
                abi::Str::new(expected),
                abi::Str::new(replacement),
            )
        })
    }
}

/// Attach an optional companion layout to a stock managed menu title.
/// Clients without the layout still show the user-facing title.
pub fn layout_title(layout: &str, title: &str) -> String {
    let prefix = format!("moddedmc:screen/{layout}|");
    if prefix.len() + title.len() > 256 {
        return title.to_owned();
    }
    prefix + title
}

impl Managed {
    pub fn require_open_view(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::InventoryMenuV1ManagedView,
                managed_view_open
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:inventory_menu.managed_view_open",
                version: 1,
            })
    }

    /// Check a view's lifetime without opening or modifying it.
    pub fn is_open(self, world: World<'_>, kind: MenuKind, inventory: u64) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::InventoryMenuV1ManagedView,
            managed_view_open
        )) else {
            return false;
        };
        let api = api.cast::<abi::InventoryMenuV1ManagedView>();
        // SAFETY: the size-checked callback borrows the current world.
        unsafe { ((&raw const (*api).managed_view_open).read())(world.raw(), kind.0, inventory) }
    }

    pub fn require_conversion(self) -> Result<(), InterfaceUnavailable> {
        (self.0.size >= size_of::<abi::InventoryMenuV1Conversion>())
            .then_some(())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:inventory_menu.conversion",
                version: 1,
            })
    }

    /// Like open_capacity, with a pure, opt-in right-click conversion. The
    /// callback maps a single installed item and the cursor template to a
    /// replacement item. The host consumes one cursor item and commits the
    /// conversion with the normal durable menu transaction.
    #[allow(clippy::too_many_arguments)]
    pub fn open_conversion<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: ManagedSlots<'_>,
        limits: &[u32],
        capacity: Capacity,
        conversion: Conversion,
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        if self.require_conversion().is_err()
            || limits.len() != slots.access.len()
            || slots.context.len() > abi::MAX_MENU_VALIDITY_CONTEXT
        {
            return false;
        }
        if !std::ptr::fn_addr_eq(*ON_CAPACITY.get_or_init(|| capacity), capacity)
            || !std::ptr::fn_addr_eq(*ON_CONVERSION.get_or_init(|| conversion), conversion)
        {
            return false;
        }
        let api = self.0.ptr.cast::<abi::InventoryMenuV1Conversion>();
        open_menu(
            player,
            kind,
            inventory,
            title,
            slots.access,
            load,
            |request| {
                let request = abi::InventoryMenuManagedOpen {
                    base: abi::InventoryMenuOpen { ..*request },
                    world: slots.world.raw(),
                    controls: slots.controls.as_ptr(),
                    control_count: slots.controls.len(),
                    context: abi::Str::new(slots.context),
                    validity: dispatch_managed_validity,
                    accepts: dispatch_accept,
                    quick_move: dispatch_route,
                };
                // SAFETY: checked table size and borrowed inputs.
                unsafe {
                    ((*api).open_conversion)(
                        &request,
                        limits.as_ptr(),
                        dispatch_capacity,
                        dispatch_conversion,
                    )
                }
            },
        )
    }
    pub fn require_capacity(self) -> Result<(), InterfaceUnavailable> {
        (self.0.size >= size_of::<abi::InventoryMenuV1Capacity>())
            .then_some(())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:inventory_menu.capacity",
                version: 1,
            })
    }

    /// Open a wide menu with candidate-specific limits. The pure callback
    /// receives the native max count and a one-item template. Fixed limits
    /// remain the fallback for ordinary controls and empty slots.
    #[allow(clippy::too_many_arguments)]
    pub fn open_capacity<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: ManagedSlots<'_>,
        limits: &[u32],
        capacity: fn(&[u8], u8, &[u8], u32) -> u32,
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        if self.require_capacity().is_err()
            || limits.len() != slots.access.len()
            || slots.context.len() > abi::MAX_MENU_VALIDITY_CONTEXT
        {
            return false;
        }
        let installed = ON_CAPACITY.get_or_init(|| capacity);
        if !std::ptr::fn_addr_eq(*installed, capacity) {
            return false;
        }
        let api = self.0.ptr.cast::<abi::InventoryMenuV1Capacity>();
        open_menu(
            player,
            kind,
            inventory,
            title,
            slots.access,
            load,
            |request| {
                let request = abi::InventoryMenuManagedOpen {
                    base: abi::InventoryMenuOpen { ..*request },
                    world: slots.world.raw(),
                    controls: slots.controls.as_ptr(),
                    control_count: slots.controls.len(),
                    context: abi::Str::new(slots.context),
                    validity: dispatch_managed_validity,
                    accepts: dispatch_accept,
                    quick_move: dispatch_route,
                };
                // SAFETY: extension size checked; all inputs borrowed for this call.
                unsafe { ((*api).open_capacity)(&request, limits.as_ptr(), dispatch_capacity) }
            },
        )
    }

    /// Require the separate opt-in saved over-limit recovery interface.
    pub fn require_recovery(self) -> Result<(), InterfaceUnavailable> {
        recovery_api().map(|_| ())
    }

    /// Open exact saved wide stacks after a reduction in slot capacity. A
    /// takeable over-limit slot may be drained, but its insertion capacity
    /// remains unchanged. Optional callbacks provide candidate capacity and
    /// right-click conversion using the same rules as the other wide menus.
    #[allow(clippy::too_many_arguments)]
    pub fn open_recovery<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: ManagedSlots<'_>,
        limits: &[u32],
        capacity: Option<Capacity>,
        conversion: Option<Conversion>,
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        let Ok(api) = recovery_api() else {
            return false;
        };
        if limits.len() != slots.access.len()
            || slots.context.len() > abi::MAX_MENU_VALIDITY_CONTEXT
            || capacity.is_some_and(|callback| {
                !std::ptr::fn_addr_eq(*ON_CAPACITY.get_or_init(|| callback), callback)
            })
            || conversion.is_some_and(|callback| {
                !std::ptr::fn_addr_eq(*ON_CONVERSION.get_or_init(|| callback), callback)
            })
        {
            return false;
        }
        open_menu(
            player,
            kind,
            inventory,
            title,
            slots.access,
            load,
            |request| {
                let request = abi::InventoryMenuManagedOpen {
                    base: abi::InventoryMenuOpen { ..*request },
                    world: slots.world.raw(),
                    controls: slots.controls.as_ptr(),
                    control_count: slots.controls.len(),
                    context: abi::Str::new(slots.context),
                    validity: dispatch_managed_validity,
                    accepts: dispatch_accept,
                    quick_move: dispatch_route,
                };
                // SAFETY: the interface is size checked and all arguments live through the call.
                unsafe {
                    (api.open)(
                        &request,
                        limits.as_ptr(),
                        capacity.map(|_| dispatch_capacity as abi::InventoryMenuCapacity),
                        conversion.map(|_| dispatch_conversion as abi::InventoryMenuConversion),
                    )
                }
            },
        )
    }

    /// Replace a wide view using an exact saved slot preimage. The persist
    /// callback must compare the backing record against the same preimage and
    /// commit atomically. Above-capacity counts can stay unchanged or decrease
    /// for the same item/components, never increase or change identity.
    #[allow(clippy::too_many_arguments)]
    pub fn mutate_wide_recovery<F: FnOnce() -> bool>(
        self,
        world: World<'_>,
        kind: MenuKind,
        inventory: u64,
        access: &[Access],
        before: &[Option<Vec<u8>>],
        stacks: &[Option<Vec<u8>>],
        limits: &[u32],
        persist: F,
    ) -> bool {
        self.recovery_write(
            world,
            kind,
            inventory,
            access,
            Some(before),
            stacks,
            limits,
            persist,
        )
    }

    /// Refresh a wide view from an authoritative saved snapshot. The guard
    /// must only compare that snapshot with the backing record, never write.
    /// A live view supplies the previous count for any over-limit slot.
    #[allow(clippy::too_many_arguments)]
    pub fn refresh_wide_recovery<F: FnOnce() -> bool>(
        self,
        world: World<'_>,
        kind: MenuKind,
        inventory: u64,
        access: &[Access],
        stacks: &[Option<Vec<u8>>],
        limits: &[u32],
        unchanged: F,
    ) -> bool {
        self.recovery_write(
            world, kind, inventory, access, None, stacks, limits, unchanged,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn recovery_write<F: FnOnce() -> bool>(
        self,
        world: World<'_>,
        kind: MenuKind,
        inventory: u64,
        access: &[Access],
        before: Option<&[Option<Vec<u8>>]>,
        stacks: &[Option<Vec<u8>>],
        limits: &[u32],
        persist: F,
    ) -> bool {
        let Ok(api) = recovery_api() else {
            return false;
        };
        if access.len() != stacks.len()
            || limits.len() != stacks.len()
            || before.is_some_and(|before| before.len() != stacks.len())
        {
            return false;
        }
        let access: Vec<_> = access.iter().map(encode_access).collect();
        let before: Option<Vec<_>> = before.map(|before| {
            before
                .iter()
                .map(|stack| stack.as_deref().map_or(abi::Str::EMPTY, abi::Str::new))
                .collect()
        });
        let stacks: Vec<_> = stacks
            .iter()
            .map(|stack| stack.as_deref().map_or(abi::Str::EMPTY, abi::Str::new))
            .collect();
        let mut persist = Some(persist);
        // SAFETY: checked interface, borrowed arrays and synchronous guarded callback.
        unsafe {
            (api.mutate)(
                &abi::InventoryMenuMutation {
                    world: world.raw(),
                    kind: kind.0,
                    inventory,
                    stacks: stacks.as_ptr(),
                    access: access.as_ptr(),
                    count: stacks.len(),
                    persist_context: (&raw mut persist).cast(),
                    persist: persist_external::<F>,
                },
                limits.as_ptr(),
                before
                    .as_ref()
                    .map_or(std::ptr::null(), |before| before.as_ptr()),
            )
        }
    }

    fn journal_replacement_api(
        self,
    ) -> Result<*const abi::InventoryMenuV1JournalReplacement, InterfaceUnavailable> {
        if self.0.size >= size_of::<abi::InventoryMenuV1JournalReplacement>() {
            Ok(self.0.ptr.cast())
        } else {
            Err(InterfaceUnavailable {
                name: "moddedmc:inventory_menu.journal_replacement",
                version: 1,
            })
        }
    }

    /// Compare and durably replace the backing archive and/or cell before
    /// publishing the new shared slots. Pass capacities for a wide menu.
    /// The caller owns the correspondence between slots and backing records.
    #[allow(clippy::too_many_arguments)]
    pub fn replace_journaled(
        self,
        world: World<'_>,
        kind: MenuKind,
        inventory: u64,
        access: &[Access],
        stacks: &[Option<Vec<u8>>],
        limits: Option<&[u32]>,
        archive: Option<crate::block_output::ArchiveEdit<'_>>,
        cell: Option<crate::block_output::CellEdit<'_>>,
    ) -> bool {
        let Ok(api) = self.journal_replacement_api() else {
            return false;
        };
        if access.len() != stacks.len()
            || limits.is_some_and(|limits| limits.len() != stacks.len())
            || (archive.is_none() && cell.is_none())
        {
            return false;
        }
        if cell.as_ref().is_some_and(|cell| {
            (cell.incarnation == 0) != cell.expected.is_none()
                || cell.expected.is_some_and(<[u8]>::is_empty)
                || cell.replacement.is_some_and(<[u8]>::is_empty)
        }) {
            return false;
        }
        let access: Vec<_> = access.iter().map(encode_access).collect();
        let stacks: Vec<_> = stacks
            .iter()
            .map(|stack| stack.as_deref().map_or(abi::Str::EMPTY, abi::Str::new))
            .collect();
        let archive = archive.map(|edit| abi::OutputArchiveEdit {
            key: edit.key.0,
            expected_present: edit.expected.is_some(),
            expected: abi::Str::new(edit.expected.unwrap_or_default()),
            replacement: abi::Str::new(edit.replacement),
        });
        let cell = cell.map(|edit| abi::OutputCellEdit {
            position: edit.position,
            state: edit.state,
            incarnation: edit.incarnation,
            expected: abi::Str::new(edit.expected.unwrap_or_default()),
            replacement_state: edit.replacement_state,
            replacement: abi::Str::new(edit.replacement.unwrap_or_default()),
        });
        // SAFETY: the appended table field and every borrowed descriptor are live.
        unsafe {
            ((*api).replace_journaled)(&abi::InventoryMenuReplacement {
                world: world.raw(),
                kind: kind.0,
                inventory,
                stacks: stacks.as_ptr(),
                access: access.as_ptr(),
                count: stacks.len(),
                limits: limits.map_or(std::ptr::null(), <[u32]>::as_ptr),
                archive: archive
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
                cell: cell.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
            })
        }
    }

    fn wide_api(self) -> Result<*const abi::InventoryMenuV1Wide, InterfaceUnavailable> {
        if self.0.size >= size_of::<abi::InventoryMenuV1Wide>() {
            Ok(self.0.ptr.cast())
        } else {
            Err(InterfaceUnavailable {
                name: "moddedmc:inventory_menu.wide",
                version: 1,
            })
        }
    }

    /// Open a managed page with exact logical counts. Stack NBT uses the usual
    /// item identity/components, with an int count or a long for values beyond
    /// i32::MAX. A zero limit uses the item's native maximum. Only this
    /// extension accepts counts larger than ordinary saved ItemStacks.
    #[allow(clippy::too_many_arguments)]
    pub fn open_wide<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: ManagedSlots<'_>,
        limits: &[u32],
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        let Ok(api) = self.wide_api() else {
            return false;
        };
        if limits.len() != slots.access.len()
            || slots.context.len() > abi::MAX_MENU_VALIDITY_CONTEXT
        {
            return false;
        }
        open_menu(
            player,
            kind,
            inventory,
            title,
            slots.access,
            load,
            |request| {
                let request = abi::InventoryMenuManagedOpen {
                    base: abi::InventoryMenuOpen { ..*request },
                    world: slots.world.raw(),
                    controls: slots.controls.as_ptr(),
                    control_count: slots.controls.len(),
                    context: abi::Str::new(slots.context),
                    validity: dispatch_managed_validity,
                    accepts: dispatch_accept,
                    quick_move: dispatch_route,
                };
                // SAFETY: table size checked; request and limits borrowed synchronously.
                unsafe { ((*api).open_wide)(&request, limits.as_ptr()) }
            },
        )
    }

    /// Change exact slots and their logical capacities with a guarded backing
    /// record write. A downgrade that would leave any overfull slot fails.
    #[allow(clippy::too_many_arguments)]
    pub fn mutate_wide<F: FnOnce() -> bool>(
        self,
        world: World<'_>,
        kind: MenuKind,
        inventory: u64,
        access: &[Access],
        stacks: &[Option<Vec<u8>>],
        limits: &[u32],
        persist: F,
    ) -> bool {
        let Ok(api) = self.wide_api() else {
            return false;
        };
        if access.len() != stacks.len() || limits.len() != stacks.len() {
            return false;
        }
        let access: Vec<_> = access.iter().map(encode_access).collect();
        let stacks: Vec<_> = stacks
            .iter()
            .map(|stack| stack.as_deref().map_or(abi::Str::EMPTY, abi::Str::new))
            .collect();
        let mut persist = Some(persist);
        // SAFETY: all arrays and persistence context are live for the synchronous call.
        unsafe {
            ((*api).mutate_wide)(
                &abi::InventoryMenuMutation {
                    world: world.raw(),
                    kind: kind.0,
                    inventory,
                    stacks: stacks.as_ptr(),
                    access: access.as_ptr(),
                    count: stacks.len(),
                    persist_context: (&raw mut persist).cast(),
                    persist: persist_external::<F>,
                },
                limits.as_ptr(),
            )
        }
    }

    pub fn require_infinity(self) -> Result<(), InterfaceUnavailable> {
        infinity_api().map(|_| ())
    }

    pub fn gamemaster(self, player: &Player<'_>) -> bool {
        // SAFETY: the checked extension borrows a live player for this call.
        infinity_api().is_ok_and(|api| unsafe { (api.gamemaster)(player.raw) })
    }

    pub fn require_limits(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::InventoryMenuV1Managed,
                open_limited
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:inventory_menu.open_limited",
                version: 1,
            })
    }

    pub fn register(
        self,
        registry: &mut Registry<'_>,
        on_change: OnManagedChange,
        on_action: OnAction,
        on_validity: OnValidity,
        on_accept: OnAccept,
        on_route: OnRoute,
    ) -> Result<MenuKind, RegistrationError> {
        ON_MANAGED_CHANGE
            .set(on_change)
            .map_err(|_| RegistrationError::DuplicateId)?;
        ON_MANAGED_VALIDITY
            .set(on_validity)
            .map_err(|_| RegistrationError::DuplicateId)?;
        ON_MANAGED_ACTION
            .set(on_action)
            .map_err(|_| RegistrationError::DuplicateId)?;
        ON_ACCEPT
            .set(on_accept)
            .map_err(|_| RegistrationError::DuplicateId)?;
        ON_ROUTE
            .set(on_route)
            .map_err(|_| RegistrationError::DuplicateId)?;
        let api = self
            .0
            .upto(std::mem::offset_of!(
                abi::InventoryMenuV1Managed,
                register_managed
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        let mut kind = 0;
        // SAFETY: the checked table and borrowed registry/output are live.
        RegistrationError::from_code(unsafe {
            ((*api).register_managed)(registry.reg, dispatch_managed, &raw mut kind)
        })?;
        // SAFETY: register_managed lies after the complete actions prefix.
        RegistrationError::from_code(unsafe {
            ((*api).base.base.on_action)(registry.reg, dispatch_managed_action)
        })?;
        Ok(MenuKind(kind))
    }

    pub fn open<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: ManagedSlots<'_>,
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        self.open_with_display_name(player, kind, inventory, (title, None), slots, load)
    }

    /// Open the same managed view with an optional bounded NBT display name.
    /// On older hosts all controls continue to work under the ordinary title.
    pub fn open_with_display_name<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: (&str, Option<&[u8]>),
        slots: ManagedSlots<'_>,
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        self.open_inner(
            player, kind, inventory, title, slots, None, None, None, load,
        )
    }

    /// Limits contain one entry per container slot. Zero keeps the native limit.
    #[allow(clippy::too_many_arguments)]
    pub fn open_limited<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: ManagedSlots<'_>,
        limits: &[u8],
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        if limits.len() != slots.access.len() {
            return false;
        }
        self.open_inner(
            player,
            kind,
            inventory,
            (title, None),
            slots,
            Some(limits),
            None,
            None,
            load,
        )
    }

    /// Require exclusive workstations that return selected slots on close.
    pub fn require_return(self) -> Result<(), InterfaceUnavailable> {
        return_api().map(|_| ())
    }

    /// Open a private workstation. Use a stable inventory id for this player
    /// and reload any saved slots left by an interrupted or rejected return.
    /// The host returns each selected takeable stack in ascending slot order.
    #[allow(clippy::too_many_arguments)]
    pub fn open_returning<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: ManagedSlots<'_>,
        limits: &[u8],
        return_slots: u64,
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        self.open_with_close(
            player,
            kind,
            inventory,
            title,
            slots,
            limits,
            CloseInputs::Inventory(return_slots),
            load,
        )
    }

    /// Require ground drops on close, in addition to inventory returns.
    pub fn require_ground_returns(self) -> Result<(), InterfaceUnavailable> {
        dropping_api().map(|_| ())
    }

    /// Open an exclusive workstation with an explicit destination for its inputs.
    /// Ground items spawn at the player's block position. A rejected or interrupted
    /// settlement leaves every unpaid slot in the backing record.
    #[allow(clippy::too_many_arguments)]
    pub fn open_with_close<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: ManagedSlots<'_>,
        limits: &[u8],
        close: CloseInputs,
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        if matches!(close, CloseInputs::Inventory(0) | CloseInputs::Ground(0))
            || limits.len() != slots.access.len()
        {
            return false;
        }
        self.open_inner(
            player,
            kind,
            inventory,
            (title, None),
            slots,
            Some(limits),
            None,
            Some(close),
            load,
        )
    }

    /// Open managed slots with extraction policies. Limits and policies must cover every slot.
    #[allow(clippy::too_many_arguments)]
    pub fn open_infinite<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: ManagedSlots<'_>,
        limits: &[u8],
        policies: &[Infinity],
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        if self.require_infinity().is_err()
            || limits.len() != slots.access.len()
            || policies.len() != slots.access.len()
        {
            return false;
        }
        let encoded: Vec<_> = slots
            .access
            .iter()
            .zip(policies)
            .map(|(access, policy)| encode_access(access) | policy.bits())
            .collect();
        self.open_inner(
            player,
            kind,
            inventory,
            (title, None),
            slots,
            Some(limits),
            Some(&encoded),
            None,
            load,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn open_inner<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: (&str, Option<&[u8]>),
        slots: ManagedSlots<'_>,
        limits: Option<&[u8]>,
        encoded: Option<&[u8]>,
        close: Option<CloseInputs>,
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::InventoryMenuV1Managed,
            open_managed
        )) else {
            return false;
        };
        if slots.context.len() > abi::MAX_MENU_VALIDITY_CONTEXT
            || limits.is_some() && self.require_limits().is_err()
        {
            return false;
        }
        open_menu(
            player,
            kind,
            inventory,
            title.0,
            slots.access,
            load,
            |request| {
                // SAFETY: the host borrows this request and copies the view context.
                unsafe {
                    let request = abi::InventoryMenuManagedOpen {
                        base: abi::InventoryMenuOpen {
                            access: encoded.map_or(request.access, |access| access.as_ptr()),
                            ..*request
                        },
                        world: slots.world.raw(),
                        controls: slots.controls.as_ptr(),
                        control_count: slots.controls.len(),
                        context: abi::Str::new(slots.context),
                        validity: dispatch_managed_validity,
                        accepts: dispatch_accept,
                        quick_move: dispatch_route,
                    };
                    match (limits, close) {
                        (Some(limits), Some(CloseInputs::Inventory(mask))) => return_api()
                            .is_ok_and(|table| (table.open)(&request, limits.as_ptr(), mask)),
                        (Some(limits), Some(CloseInputs::Ground(mask))) => dropping_api()
                            .is_ok_and(|table| {
                                (table.open_dropping)(&request, limits.as_ptr(), mask)
                            }),
                        (Some(limits), None) => ((*api).open_limited)(&request, limits.as_ptr()),
                        (None, None) => {
                            if let Some(name) = title.1
                                && let Ok(named) = display_name_api()
                            {
                                (named.open_named_managed)(&request, abi::Str::new(name))
                            } else {
                                ((*api).open_managed)(&request)
                            }
                        }
                        (None, Some(_)) => false,
                    }
                }
            },
        )
    }

    /// Replace slots and shared access only if the backing record is committed successfully.
    /// Use a compare-and-write in the persistence closure to reject stale snapshots.
    pub fn mutate<F: FnOnce() -> bool>(
        self,
        world: World<'_>,
        kind: MenuKind,
        inventory: u64,
        access: &[Access],
        stacks: &[Option<Vec<u8>>],
        persist: F,
    ) -> bool {
        let access: Vec<_> = access.iter().map(encode_access).collect();
        self.mutate_encoded(world, kind, inventory, &access, stacks, persist)
    }

    fn mutate_encoded<F: FnOnce() -> bool>(
        self,
        world: World<'_>,
        kind: MenuKind,
        inventory: u64,
        access: &[u8],
        stacks: &[Option<Vec<u8>>],
        persist: F,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::InventoryMenuV1Managed, mutate))
        else {
            return false;
        };
        if access.len() != stacks.len() {
            return false;
        }
        let stacks: Vec<_> = stacks
            .iter()
            .map(|stack| stack.as_deref().map_or(abi::Str::EMPTY, abi::Str::new))
            .collect();
        let mut persist = Some(persist);
        // SAFETY: all borrowed arrays and the synchronous callback context are live.
        unsafe {
            ((*api).mutate)(&abi::InventoryMenuMutation {
                world: world.raw(),
                kind: kind.0,
                inventory,
                stacks: stacks.as_ptr(),
                access: access.as_ptr(),
                count: stacks.len(),
                persist_context: (&raw mut persist).cast(),
                persist: persist_external::<F>,
            })
        }
    }
}

fn infinity_api() -> Result<&'static abi::InventoryMenuV1Infinity, InterfaceUnavailable> {
    // SAFETY: the full append-only extension is required before flags are sent.
    unsafe { require_interface(abi::INVENTORY_MENU, 1) }
}

type Capacity = fn(&[u8], u8, &[u8], u32) -> u32;
type Conversion = fn(&[u8], u8, &[u8], &[u8]) -> Option<Vec<u8>>;
static ON_CAPACITY: OnceLock<Capacity> = OnceLock::new();
static ON_CONVERSION: OnceLock<Conversion> = OnceLock::new();
unsafe extern "C" fn dispatch_conversion(
    context: abi::Str,
    slot: u8,
    old: abi::Str,
    token: abi::Str,
    sink: abi::Sink,
) -> bool {
    guard("inventory menu conversion", false, || {
        // SAFETY: all inputs live for this synchronous call.
        let Some(bytes) = ON_CONVERSION
            .get()
            .and_then(|f| unsafe { f(context.bytes(), slot, old.bytes(), token.bytes()) })
        else {
            return false;
        };
        if bytes.is_empty() || bytes.len() > abi::MAX_STACK_BYTES {
            return false;
        }
        // SAFETY: the sink borrows these bytes synchronously.
        unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&bytes)) };
        true
    })
}
unsafe extern "C" fn dispatch_capacity(
    context: abi::Str,
    slot: u8,
    stack: abi::Str,
    native: u32,
) -> u32 {
    guard("inventory menu capacity", 0, || {
        // SAFETY: the host borrows both descriptors for this synchronous call.
        ON_CAPACITY.get().map_or(0, |f| unsafe {
            f(context.bytes(), slot, stack.bytes(), native)
        })
    })
}

impl Validated {
    pub fn register(
        self,
        registry: &mut Registry<'_>,
        on_change: OnChange,
        on_validity: OnValidity,
    ) -> Result<MenuKind, RegistrationError> {
        ON_VALIDITY
            .set(on_validity)
            .map_err(|_| RegistrationError::DuplicateId)?;
        Menus(&self.0.base.base).register(registry, on_change)
    }

    /// Open a view whose immutable context is copied by the host. The callback must be
    /// read-only, inexpensive, and must not open or mutate a menu.
    pub fn open<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: ValiditySlots<'_>,
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        if slots.context.len() > abi::MAX_MENU_VALIDITY_CONTEXT {
            return false;
        }
        open_menu(
            player,
            kind,
            inventory,
            title,
            slots.access,
            load,
            |request| {
                // SAFETY: the host copies the context and borrows the request until open returns.
                unsafe {
                    (self.0.open_validated)(
                        request,
                        slots.world.raw(),
                        abi::Str::new(slots.context),
                        dispatch_validity,
                    )
                }
            },
        )
    }
}

impl Openers {
    /// Count viewers of the current loaded block-entity incarnation.
    pub fn count(self, world: World<'_>, pos: crate::Pos) -> u32 {
        // SAFETY: the world is borrowed through this call.
        unsafe { (self.0.opener_count)(world.raw(), pos) }
    }

    /// Open a validated view counted against the given block-entity incarnation.
    /// The same view validity callback registered through Validated is used.
    #[allow(clippy::too_many_arguments)]
    pub fn open<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: ValiditySlots<'_>,
        anchor: (crate::Pos, u64),
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        if anchor.1 == 0 || slots.context.len() > abi::MAX_MENU_VALIDITY_CONTEXT {
            return false;
        }
        open_menu(
            player,
            kind,
            inventory,
            title,
            slots.access,
            load,
            |request| {
                // SAFETY: the host borrows the request and copies its context before return.
                unsafe {
                    (self.0.open_tracked)(
                        request,
                        slots.world.raw(),
                        abi::Str::new(slots.context),
                        dispatch_validity,
                        anchor.0,
                        anchor.1,
                    )
                }
            },
        )
    }
}

impl ComponentTitles {
    /// Open with bounded text component NBT, plus a plain-text fallback.
    #[allow(clippy::too_many_arguments)]
    pub fn open<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: (&str, &[u8]),
        slots: ValiditySlots<'_>,
        anchor: Option<(crate::Pos, u64)>,
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        let (pos, incarnation) = anchor.unwrap_or((crate::Pos { x: 0, y: 0, z: 0 }, 0));
        open_menu(
            player,
            kind,
            inventory,
            title.0,
            slots.access,
            load,
            |request| {
                // SAFETY: the host borrows the request, context and component for this call.
                unsafe {
                    (self.0.open_component_title)(
                        request,
                        slots.world.raw(),
                        abi::Str::new(slots.context),
                        dispatch_validity,
                        pos,
                        incarnation,
                        abi::Str::new(title.1),
                    )
                }
            },
        )
    }
}

impl Ghost {
    /// Bind the read-only validity and deferred click handlers for this mod.
    /// The menu kind can be registered through the existing Menus API.
    pub fn bind(self, validity: OnValidity, click: OnGhostClick) -> Result<(), RegistrationError> {
        ON_GHOST
            .set((validity, click))
            .map_err(|_| RegistrationError::DuplicateId)
    }

    /// Each open loads a fresh display. Samples never take or insert real items.
    /// The selected stack must be nonempty and stay equal to its opening preimage.
    pub fn open<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: GhostSlots<'_>,
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        if ON_GHOST.get().is_none()
            || !(1..=6).contains(&slots.rows)
            || slots.context.len() > abi::MAX_MENU_VALIDITY_CONTEXT
        {
            return false;
        }
        let count = usize::from(slots.rows) * 9;
        if slots.samples == 0 || slots.samples >> count != 0 {
            return false;
        }
        let access = vec![
            Access {
                take: false,
                insert: false
            };
            count
        ];
        open_menu(player, kind, inventory, title, &access, load, |request| {
            // SAFETY: the host copies the context and borrows the request until open returns.
            unsafe {
                (self.0.open_ghost)(
                    request,
                    slots.world.raw(),
                    abi::Str::new(slots.context),
                    dispatch_ghost_validity,
                    slots.samples,
                    dispatch_ghost_click,
                )
            }
        })
    }
}

impl Catalogue {
    /// Bind the read-only validity and deferred click handlers for this mod.
    pub fn bind(self, validity: OnValidity, click: OnGhostClick) -> Result<(), RegistrationError> {
        Ghost(&self.0.base.base).bind(validity, click)
    }

    /// Display read-only samples with left, right, shift and single-item actions.
    pub fn open<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: GhostSlots<'_>,
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        if ON_GHOST.get().is_none()
            || !(1..=6).contains(&slots.rows)
            || slots.context.len() > abi::MAX_MENU_VALIDITY_CONTEXT
        {
            return false;
        }
        let count = usize::from(slots.rows) * 9;
        if slots.samples == 0 || slots.samples >> count != 0 {
            return false;
        }
        let access = vec![
            Access {
                take: false,
                insert: false
            };
            count
        ];
        open_menu(player, kind, inventory, title, &access, load, |request| {
            // SAFETY: the host copies the context and borrows the request until open returns.
            unsafe {
                (self.0.open_catalogue)(
                    request,
                    slots.world.raw(),
                    abi::Str::new(slots.context),
                    dispatch_ghost_validity,
                    slots.samples,
                    dispatch_ghost_click,
                )
            }
        })
    }
}

impl Actions {
    pub const fn menus(self) -> Menus {
        Menus(&self.0.base)
    }

    /// Register after registering this mod's inventory menu kind.
    pub fn on_action(
        self,
        registry: &mut Registry<'_>,
        callback: OnAction,
    ) -> Result<(), RegistrationError> {
        ON_ACTION
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the registry and callback belong to this mod's registration.
        RegistrationError::from_code(unsafe { (self.0.on_action)(registry.reg, dispatch_action) })
    }

    /// Open a stock menu with controls in slots that forbid both taking and insertion.
    /// Load their display stacks with the first view's saved slots.
    pub fn open<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: ActionSlots<'_>,
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        self.open_with_display_name(player, kind, inventory, (title, None), slots, load)
    }

    /// Preserve the same action controls while displaying a native component name
    /// when supported. No failed new open is replayed via a different action.
    pub fn open_with_display_name<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: (&str, Option<&[u8]>),
        slots: ActionSlots<'_>,
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        open_menu(
            player,
            kind,
            inventory,
            title.0,
            slots.access,
            load,
            |request| {
                // SAFETY: the open request and the action slots are borrowed for this call.
                unsafe {
                    if let Some(name) = title.1
                        && let Ok(named) = display_name_api()
                    {
                        return (named.open_named_actions)(
                            request,
                            slots.world.raw(),
                            slots.controls.as_ptr(),
                            slots.controls.len(),
                            abi::Str::new(name),
                        );
                    }
                    (self.0.open_with_actions)(
                        request,
                        slots.world.raw(),
                        slots.controls.as_ptr(),
                        slots.controls.len(),
                    )
                }
            },
        )
    }
}

impl Menus {
    pub fn register(
        self,
        registry: &mut Registry<'_>,
        on_change: OnChange,
    ) -> Result<MenuKind, RegistrationError> {
        ON_CHANGE
            .set(on_change)
            .map_err(|_| RegistrationError::DuplicateId)?;
        let mut kind = 0;
        // SAFETY: the handle and output are live for this registration.
        RegistrationError::from_code(unsafe {
            (self.0.register)(registry.reg, dispatch, &raw mut kind)
        })?;
        Ok(MenuKind(kind))
    }

    /// Open a one- to six-row screen, nine slots per row. `load` reads the current saved
    /// slots only if there are no active views. Return one stack per slot, including empties.
    /// Access rules are specific to the player opening the view.
    pub fn open<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        access: &[Access],
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        open_menu(player, kind, inventory, title, access, load, |request| {
            // SAFETY: the request and its inputs are borrowed for this call.
            unsafe { (self.0.open)(request) }
        })
    }

    /// Recover one active view's slots to original player slots, using the same indices as
    /// the death batch. Use `ANY_PLAYER_SLOT` for loose stacks. The view stays open.
    pub fn restore_matching(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        targets: &[Target],
    ) -> bool {
        // SAFETY: the player and target array are borrowed for this call.
        unsafe {
            (self.0.restore_matching)(
                player.raw,
                kind.0,
                inventory,
                targets.as_ptr(),
                targets.len(),
            )
        }
    }
}

fn open_menu<F>(
    player: &Player<'_>,
    kind: MenuKind,
    inventory: u64,
    title: &str,
    access: &[Access],
    load: F,
    invoke: impl FnOnce(&abi::InventoryMenuOpen) -> bool,
) -> bool
where
    F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
{
    let access: Vec<_> = access.iter().map(encode_access).collect();
    let mut pending = InitialSlots {
        load: Some(load),
        stacks: Vec::new(),
    };
    invoke(&abi::InventoryMenuOpen {
        player: player.raw,
        kind: kind.0,
        inventory,
        title: abi::Str::from(title),
        access: access.as_ptr(),
        count: access.len(),
        initialize_context: (&raw mut pending).cast(),
        initialize: initialize::<F>,
    })
}

fn encode_access(slot: &Access) -> u8 {
    (u8::from(slot.take) * abi::MENU_TAKE) | (u8::from(slot.insert) * abi::MENU_INSERT)
}

struct InitialSlots<F> {
    load: Option<F>,
    stacks: Vec<Option<Vec<u8>>>,
}

unsafe extern "C" fn initialize<F>(context: *mut c_void, out: *mut abi::Str, count: usize) -> bool
where
    F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
{
    guard("inventory menu initial slots", false, || {
        // SAFETY: the host uses the pending initializer and live output array during open.
        let pending = unsafe { &mut *context.cast::<InitialSlots<F>>() };
        let Some(stacks) = pending.load.take().and_then(|load| load()) else {
            return false;
        };
        if stacks.len() != count {
            return false;
        }
        pending.stacks = stacks;
        let out = unsafe { std::slice::from_raw_parts_mut(out, count) };
        for (out, stack) in out.iter_mut().zip(&pending.stacks) {
            *out = stack.as_deref().map_or(abi::Str::EMPTY, abi::Str::new);
        }
        true
    })
}

unsafe extern "C" fn dispatch(raw: *const abi::InventoryMenuChange) {
    guard("inventory menu change", (), || {
        // SAFETY: the host borrows the context for the duration of this callback.
        let (Some(raw), Some(callback)) = (unsafe { raw.as_ref() }, ON_CHANGE.get()) else {
            return;
        };
        let Some(world) = World::borrowed(raw.world) else {
            return;
        };
        // SAFETY: the host provides a complete borrowed slot array.
        let stacks = unsafe { std::slice::from_raw_parts(raw.stacks, raw.count) };
        let overflow = unsafe { std::slice::from_raw_parts(raw.overflow, raw.overflow_count) };
        callback(Change {
            world,
            player_uuid: raw.player_uuid,
            inventory: raw.inventory,
            stacks,
            overflow,
            raw,
        });
    });
}

unsafe extern "C" fn dispatch_action(raw: *const abi::InventoryMenuAction) {
    dispatch_action_with(raw, ON_ACTION.get());
}

unsafe extern "C" fn dispatch_managed_action(raw: *const abi::InventoryMenuAction) {
    dispatch_action_with(raw, ON_MANAGED_ACTION.get());
}

fn dispatch_action_with(raw: *const abi::InventoryMenuAction, callback: Option<&OnAction>) {
    guard("inventory menu action", (), || {
        // SAFETY: the host borrows the context for the duration of this callback.
        let (Some(action), Some(callback)) = (unsafe { raw.as_ref() }, callback) else {
            return;
        };
        let (Some(player), Some(world)) =
            (Player::new(action.player), World::borrowed(action.world))
        else {
            return;
        };
        callback(Action {
            player,
            world,
            inventory: action.inventory,
            tag: action.tag,
            quick_move: require_result_actions().is_ok_and(|actions| {
                // SAFETY: raw came from this host's live action callback.
                unsafe { (actions.0.action_quick_move)(raw) }
            }),
            hotbar: require_hotbar_actions().ok().and_then(|actions| {
                // SAFETY: raw and the returned bytes live through this host callback.
                let press = unsafe { (actions.0.action_hotbar)(raw) };
                (press.slot < 9).then(|| HotbarPress {
                    slot: press.slot,
                    // SAFETY: the host retains the immutable physical offer for the callback.
                    stack: unsafe { press.stack.bytes() },
                })
            }),
            // SAFETY: raw is the live host action for both optional physical offers.
            offhand: unsafe { require_offhand_press(raw) },
            // SAFETY: the optional suffix borrows the live callback context.
            hotbar_debit_ticket: unsafe { crate::multi_entity_cas::hotbar_debit_ticket(raw) },
            // SAFETY: synthetic contexts never carry this optional raw receipt.
            cursor_debit_ticket: unsafe { crate::multi_entity_cas::cursor_debit_ticket(raw) },
        });
    });
}

unsafe fn require_offhand_press<'a>(
    raw: *const abi::InventoryMenuAction,
) -> Option<HotbarPress<'a>> {
    let api = crate::multi_entity_cas::require_menu_offhand_debit().ok()?;
    // SAFETY: invoked only from dispatch_action_with on a live Host callback.
    unsafe { api.press(raw) }
}

unsafe extern "C" fn dispatch_validity(raw: *const abi::InventoryMenuValidity) -> bool {
    dispatch_validity_with(raw, ON_VALIDITY.get())
}

unsafe extern "C" fn dispatch_ghost_validity(raw: *const abi::InventoryMenuValidity) -> bool {
    dispatch_validity_with(raw, ON_GHOST.get().map(|(validity, _)| validity))
}

unsafe extern "C" fn dispatch_ghost_click(raw: *const abi::InventoryMenuGhostClick) {
    guard("inventory menu ghost click", (), || {
        // SAFETY: the host borrows the complete event for this synchronous call.
        let (Some(raw), Some((_, callback))) = (unsafe { raw.as_ref() }, ON_GHOST.get()) else {
            return;
        };
        let (Some(player), Some(world)) = (Player::new(raw.player), World::borrowed(raw.world))
        else {
            return;
        };
        let kind = match raw.kind {
            abi::MENU_GHOST_PICKUP => GhostClickKind::Pickup,
            abi::MENU_GHOST_QUICK_MOVE => GhostClickKind::QuickMove,
            abi::MENU_GHOST_DRAG => GhostClickKind::Drag,
            _ => return,
        };
        // SAFETY: context and saved stacks remain borrowed until the callback returns.
        let (context, stack, cursor) = unsafe {
            (
                raw.context.bytes(),
                (raw.stack.len != 0).then(|| raw.stack.bytes()),
                (raw.cursor.len != 0).then(|| raw.cursor.bytes()),
            )
        };
        callback(GhostClick {
            player,
            world,
            inventory: raw.inventory,
            context,
            kind,
            slot: usize::try_from(raw.slot).ok(),
            player_slot: usize::try_from(raw.player_slot).ok(),
            button: raw.button,
            drag_slots: raw.drag_slots,
            stack,
            cursor,
        });
    });
}

unsafe extern "C" fn dispatch_managed_validity(raw: *const abi::InventoryMenuValidity) -> bool {
    dispatch_validity_with(raw, ON_MANAGED_VALIDITY.get())
}

fn dispatch_validity_with(
    raw: *const abi::InventoryMenuValidity,
    callback: Option<&OnValidity>,
) -> bool {
    guard("inventory menu validity", false, || {
        // SAFETY: all fields, including the copied context, are borrowed for this call.
        let (Some(raw), Some(callback)) = (unsafe { raw.as_ref() }, callback) else {
            return false;
        };
        let (Some(player), Some(world)) = (Player::new(raw.player), World::borrowed(raw.world))
        else {
            return false;
        };
        callback(Validity {
            player,
            world,
            inventory: raw.inventory,
            context: unsafe { raw.context.bytes() },
        })
    })
}

unsafe extern "C" fn dispatch_managed(raw: *const abi::InventoryMenuManagedChange) {
    guard("managed inventory menu change", (), || {
        // SAFETY: the host borrows the complete extension context for this callback.
        let (Some(raw), Some(callback)) = (unsafe { raw.as_ref() }, ON_MANAGED_CHANGE.get()) else {
            return;
        };
        let base = &raw.base;
        let Some(world) = World::borrowed(base.world) else {
            return;
        };
        // SAFETY: the host provides complete arrays and a context for this synchronous call.
        let stacks = unsafe { std::slice::from_raw_parts(base.stacks, base.count) };
        let overflow = unsafe { std::slice::from_raw_parts(base.overflow, base.overflow_count) };
        callback(ManagedChange {
            change: Change {
                world,
                player_uuid: base.player_uuid,
                inventory: base.inventory,
                stacks,
                overflow,
                raw: base,
            },
            context: unsafe { raw.context.bytes() },
            raw,
        });
    });
}

unsafe extern "C" fn dispatch_accept(context: abi::Str, slot: u8, stack: abi::Str) -> bool {
    guard("inventory menu item predicate", false, || {
        // SAFETY: context and stack are borrowed for this synchronous call.
        ON_ACCEPT
            .get()
            .is_some_and(|callback| unsafe { callback(context.bytes(), slot, stack.bytes()) })
    })
}

unsafe extern "C" fn dispatch_route(context: abi::Str, stack: abi::Str) -> u64 {
    guard("inventory menu quick move route", 0, || {
        // SAFETY: context and stack are borrowed for this synchronous call.
        ON_ROUTE.get().map_or(0, |callback| unsafe {
            callback(context.bytes(), stack.bytes())
        })
    })
}

unsafe extern "C" fn dispatch_route_filter(
    context: abi::Str,
    stack: abi::Str,
    slots: *const abi::Str,
    count: usize,
) -> u64 {
    guard("inventory menu route filter", 0, || {
        let Some(filter) = ROUTE_FILTER.get() else {
            return 0;
        };
        if slots.is_null() || !(9..=54).contains(&count) {
            return 0;
        }
        // SAFETY: the host lends count descriptors and their stack bytes for this call.
        let slots = unsafe { std::slice::from_raw_parts(slots, count) };
        let slots = slots
            .iter()
            .map(|slot| {
                // SAFETY: each nonempty slot points to a live saved stack.
                (slot.len != 0).then(|| unsafe { slot.bytes() })
            })
            .collect::<Vec<_>>();
        // SAFETY: the context and source live as long as the slot descriptors.
        unsafe { filter(context.bytes(), stack.bytes(), &slots) }
    })
}
