//! Vanilla block containers as `NeoForge`'s `IItemHandler`, for mods that move items into and out
//! of chests, hoppers, furnaces and the rest. Stacks are saved `ItemStack` NBT.

use crate::{InterfacePrefix, InterfaceUnavailable, Pos, abi, content::World};

pub use abi::{FurnaceHeat, NO_FACE};

/// How much of a side's immutable pure insertion quote may be settled.
///
/// This never runs a live insertion, removes source stock or authorizes
/// payment. Match the original offer contract and compare the same provider
/// snapshot when settling the returned after-image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfferAdmission {
    /// The entire requested recipe sample must fit, or nothing may be paid.
    Whole,
    /// A partial credit is allowed, keeping the exact rejected remainder.
    Prefix,
}

impl OfferAdmission {
    /// Keep the same item identity, components, provider, face and preimage
    /// across quote calls; change only the requested count. For `Prefix`,
    /// acceptance must be monotone: an accepted count means all smaller
    /// positive counts fit that same immutable destination.
    pub fn plan<T>(self, count: u32, mut quote: impl FnMut(u32) -> Option<T>) -> Option<(u32, T)> {
        if count == 0 {
            return None;
        }
        if let Some(after) = quote(count) {
            return Some((count, after));
        }
        if self == Self::Whole {
            return None;
        }
        let mut best = None;
        let (mut low, mut high) = (0, count - 1);
        while low < high {
            let next = low + (high - low).div_ceil(2);
            if let Some(after) = quote(next) {
                low = next;
                best = Some((next, after));
            } else {
                high = next - 1;
            }
        }
        best
    }
}

#[cfg(test)]
mod offer_admission_tests {
    use super::OfferAdmission;

    #[test]
    fn every_capacity_spends_only_its_retained_prefix() {
        for asked in 0u32..=99 {
            for room in 0u32..=99 {
                let mut probes = 0;
                let paid = OfferAdmission::Prefix.plan(asked, |n| {
                    probes += 1;
                    assert_ne!(n, 0);
                    (n <= room).then_some([n, room - n.min(room)])
                });
                let accepted = asked.min(room);
                assert_eq!(
                    paid,
                    (accepted != 0).then_some((accepted, [accepted, room - accepted]))
                );
                assert!(probes <= 8);
            }
        }
    }

    #[test]
    fn exact_sample_never_probes_or_spends_a_smaller_amount() {
        let mut queries = vec![];
        let quote = OfferAdmission::Whole.plan(4, |n| {
            queries.push(n);
            (n < 4).then_some("not enough room for a sample")
        });
        assert_eq!(queries, [4]);
        assert_eq!(quote, None);
        assert_eq!(OfferAdmission::Whole.plan(4, Some), Some((4, 4)));
    }
}

#[derive(Clone, Copy)]
pub struct CampfireInputs(&'static abi::CampfireInputsV1);

pub fn require_campfire_inputs() -> Result<CampfireInputs, InterfaceUnavailable> {
    // SAFETY: this is the complete typed native Campfire interface.
    unsafe { crate::require_interface(abi::CAMPFIRE_INPUTS, 1) }.map(CampfireInputs)
}

impl CampfireInputs {
    pub fn matches(self, state: u32) -> bool {
        // SAFETY: the host validates the runtime state.
        unsafe { (self.0.matches)(state) }
    }

    pub fn accepts(self, world: World<'_>, pos: Pos, state: u32, ingredient: &[u8]) -> bool {
        // SAFETY: the borrowed world and exact stack live through the call.
        unsafe { (self.0.accepts)(world.raw(), pos, state, abi::Str::new(ingredient)) }
    }

    pub fn insert(
        self,
        world: World<'_>,
        pos: Pos,
        state: u32,
        ingredient: &[u8],
        payment: crate::multi_entity_cas::Participant<'_>,
    ) -> bool {
        let payment = payment.raw();
        // SAFETY: the world, stack and exact owned cell descriptor are borrowed until return.
        unsafe {
            (self.0.insert)(
                world.raw(),
                pos,
                state,
                abi::Str::new(ingredient),
                &raw const payment,
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct JukeboxRecords(&'static abi::JukeboxRecordsV1);

pub fn require_jukebox() -> Result<JukeboxRecords, InterfaceUnavailable> {
    // SAFETY: this is the complete typed native record interface.
    unsafe { crate::require_interface(abi::JUKEBOX_RECORDS, 1) }.map(JukeboxRecords)
}

impl JukeboxRecords {
    /// `None` is not an admitted loaded Jukebox. An empty image is its real empty slot.
    pub fn record(self, world: World<'_>, pos: Pos, state: u32) -> Option<Vec<u8>> {
        let mut record = Vec::new();
        // SAFETY: the borrowed world and result sink live for this call.
        unsafe {
            (self.0.inspect)(
                world.raw(),
                pos,
                state,
                abi::Str::EMPTY,
                crate::content::sink(&mut record),
            )
        }
        .then_some(record)
    }

    /// Pure admission for an exact one-count record, including its native playable component.
    pub fn accepts(self, world: World<'_>, pos: Pos, state: u32, record: &[u8]) -> bool {
        if record.is_empty() {
            return false;
        }
        let mut ignored = Vec::new();
        // SAFETY: the borrowed world, exact record and result sink live for this call.
        unsafe {
            (self.0.inspect)(
                world.raw(),
                pos,
                state,
                abi::Str::new(record),
                crate::content::sink(&mut ignored),
            )
        }
    }

    /// Compare the actual record and owned source/destination together. One record image
    /// must be empty. A refused call does not update either participant or emit any events.
    pub fn compare(
        self,
        world: World<'_>,
        pos: Pos,
        state: u32,
        before: &[u8],
        after: &[u8],
        participant: crate::multi_entity_cas::Participant<'_>,
    ) -> bool {
        let participant = participant.raw();
        // SAFETY: the world, stack bytes and exact participant descriptor are borrowed until return.
        unsafe {
            (self.0.compare)(
                world.raw(),
                pos,
                state,
                abi::Str::new(before),
                abi::Str::new(after),
                &raw const participant,
            )
        }
    }
}

/// Two loaded ordinary or trapped chest halves, in vanilla logical slot order (right, left).
/// Uses only block-state metadata, never opens an inventory or generates its loot.
/// This is a read-side identity, not authorization to edit either half.
pub fn chest_pair(
    content: crate::content::Content,
    world: World<'_>,
    pos: Pos,
    description: &str,
) -> Option<[Pos; 2]> {
    fn property<'a>(properties: &'a str, name: &str) -> Option<&'a str> {
        properties
            .strip_suffix(']')?
            .split(',')
            .filter_map(|p| p.split_once('='))
            .find_map(|(key, value)| (key == name).then_some(value))
    }
    let (kind, properties) = description.split_once('[')?;
    if !matches!(kind, "minecraft:chest" | "minecraft:trapped_chest") {
        return None;
    }
    let facing = property(properties, "facing")?;
    let left = match property(properties, "type")? {
        "left" => true,
        "right" => false,
        _ => return None,
    };
    let sign = if left { 1 } else { -1 };
    let (dx, dz) = match facing {
        "north" => (sign, 0),
        "east" => (0, sign),
        "south" => (-sign, 0),
        "west" => (0, -sign),
        _ => return None,
    };
    let other = Pos {
        x: pos.x.checked_add(dx)?,
        y: pos.y,
        z: pos.z.checked_add(dz)?,
    };
    let mut state = [crate::content::UNLOADED_STATE];
    if !world.read(&[other], &mut state) || state[0] == crate::content::UNLOADED_STATE {
        return None;
    }
    let description = content.describe_state(state[0])?;
    let (other_kind, properties) = description.split_once('[')?;
    let opposite = if left { "right" } else { "left" };
    (other_kind == kind
        && property(properties, "facing") == Some(facing)
        && property(properties, "type") == Some(opposite))
    .then_some(if left { [other, pos] } else { [pos, other] })
}

#[derive(Clone, Copy)]
pub struct ActorHopper(
    &'static abi::ActorHopperV1,
    Option<&'static abi::ActorHopperV2>,
);

pub struct ActorHopperEvent<'a> {
    pub world: World<'a>,
    pub actor: crate::entities::Entity<'a>,
    pub hopper: Pos,
    pub push: bool,
    transaction: &'a abi::ActorHopperEvent,
}

pub type ActorHopperAction = fn(ActorHopperEvent<'_>) -> Option<bool>;
static ACTOR_HOPPER_ACTION: std::sync::OnceLock<ActorHopperAction> = std::sync::OnceLock::new();

pub fn require_actor_hopper_automation() -> Result<ActorHopper, InterfaceUnavailable> {
    crate::entities::require()?;
    // SAFETY: this requests the complete published v2 table.
    let table: &'static abi::ActorHopperV2 =
        unsafe { crate::require_interface(abi::ACTOR_HOPPER, 2) }?;
    Ok(ActorHopper(&table.base, Some(table)))
}

impl ActorHopper {
    pub fn slots(self, event: &ActorHopperEvent<'_>) -> u32 {
        // SAFETY: the token is borrowed from the current automation callback.
        self.1.map_or(0, |table| unsafe {
            (table.slots)(event.transaction.transaction)
        })
    }

    pub fn stack(self, event: &ActorHopperEvent<'_>, slot: u32) -> Option<Vec<u8>> {
        let table = self.1?;
        // SAFETY: the token and result sink are borrowed for the call.
        collect(|sink| unsafe { (table.stack)(event.transaction.transaction, slot, sink) })
    }

    pub fn accepts(self, event: &ActorHopperEvent<'_>, slot: u32, stack: &[u8]) -> bool {
        // SAFETY: the token and stack bytes are borrowed for the call.
        self.1.is_some_and(|table| unsafe {
            (table.accepts)(event.transaction.transaction, slot, abi::Str::new(stack))
        })
    }

    pub fn register(
        self,
        reg: &mut crate::Registry<'_>,
        action: ActorHopperAction,
    ) -> Result<(), crate::RegistrationError> {
        if !std::ptr::fn_addr_eq(*ACTOR_HOPPER_ACTION.get_or_init(|| action), action) {
            return Err(crate::RegistrationError::InvalidDefinition);
        }
        // SAFETY: the registry handle is borrowed for this call.
        crate::RegistrationError::from_code(unsafe {
            (self.0.register)(reg.reg, actor_hopper_action)
        })
    }

    /// Commit an exact native hopper change alongside the archive change.
    pub fn transfer(
        self,
        event: &ActorHopperEvent<'_>,
        slot: u32,
        stack: &[u8],
        payload: &[u8],
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        let raw = abi::OutputArchiveEdit {
            key: archive.key.0,
            expected: archive.expected.map_or(abi::Str::EMPTY, abi::Str::new),
            expected_present: archive.expected.is_some(),
            replacement: abi::Str::new(archive.replacement),
        };
        // SAFETY: the context is valid only in the hook and all inputs are borrowed.
        unsafe {
            (self.0.transfer)(
                event.transaction.transaction,
                slot,
                abi::Str::new(stack),
                abi::Str::new(payload),
                &raw,
            )
        }
    }
}

unsafe extern "C" fn actor_hopper_action(raw: *const abi::ActorHopperEvent) -> u8 {
    crate::guard("actor hopper", 1, || {
        // SAFETY: the host borrows the event and handles through this callback.
        let Some(event) = (unsafe { raw.as_ref() }) else {
            return 0;
        };
        let (Some(action), Some(world), Some(actor)) = (
            ACTOR_HOPPER_ACTION.get(),
            World::borrowed(event.world),
            crate::entities::Entity::borrowed(event.actor),
        ) else {
            return 0;
        };
        action(ActorHopperEvent {
            world,
            actor,
            hopper: event.hopper,
            push: event.push,
            transaction: event,
        })
        .map_or(0, |moved| if moved { 2 } else { 1 })
    })
}

/// A storage endpoint. A content participant encodes
/// its own exact debit or credit. Native slots are checked by the host.
pub enum LinkedItemEnd<'a> {
    Native {
        position: Pos,
        state: u32,
        slot: u32,
        face: u8,
        expected: &'a [u8],
    },
    Content(crate::multi_entity_cas::Participant<'a>),
}

impl LinkedItemEnd<'_> {
    fn raw(&self) -> (Option<abi::LinkedItemSlot>, Option<abi::ContentEntityEdit>) {
        match self {
            Self::Native {
                position,
                state,
                slot,
                face,
                expected,
            } => (
                Some(abi::LinkedItemSlot {
                    position: *position,
                    state: *state,
                    slot: *slot,
                    face: *face,
                    expected: abi::Str::new(expected),
                }),
                None,
            ),
            Self::Content(edit) => (None, Some(edit.raw())),
        }
    }
}

#[derive(Clone, Copy)]
pub struct LinkedItemTransfer(&'static abi::LinkedItemTransferV1);

pub fn require_linked_item_transfer() -> Result<LinkedItemTransfer, InterfaceUnavailable> {
    // SAFETY: version 1 exposes the complete linked transfer table.
    unsafe { crate::require_interface(abi::LINKED_ITEM_TRANSFER, 1) }.map(LinkedItemTransfer)
}

impl LinkedItemTransfer {
    /// Commit both sides or neither. The two worlds must be distinct loaded
    /// dimensions of the same save. A rejected attempt moves no items.
    pub fn compare(
        self,
        source: World<'_>,
        debit: LinkedItemEnd<'_>,
        destination: World<'_>,
        credit: LinkedItemEnd<'_>,
        moved: &[u8],
    ) -> bool {
        if moved.is_empty() || moved.len() > abi::MAX_STACK_BYTES {
            return false;
        }
        let (debit, source_cell) = debit.raw();
        let (credit, destination_cell) = credit.raw();
        // SAFETY: both worlds, descriptors and all NBT are borrowed for this call.
        unsafe {
            (self.0.compare)(
                source.raw(),
                debit.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                source_cell
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
                destination.raw(),
                credit.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                destination_cell
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
                abi::Str::new(moved),
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct LinkedItemActions(&'static abi::LinkedItemActionsV1);

pub fn require_linked_item_actions() -> Result<LinkedItemActions, InterfaceUnavailable> {
    // SAFETY: version 1 exposes both placement and pickup.
    unsafe { crate::require_interface(abi::LINKED_ITEM_ACTIONS, 1) }.map(LinkedItemActions)
}

impl LinkedItemActions {
    /// Spend one item from a different loaded dimension of the player's save.
    /// The host validates the destination in the player's current world.
    pub fn place(
        self,
        source: World<'_>,
        debit: LinkedItemEnd<'_>,
        moved: &[u8],
        player: &crate::Player<'_>,
        (position, before, after): (Pos, u32, u32),
    ) -> bool {
        let (slot, cell) = debit.raw();
        // SAFETY: both handles and all descriptors are borrowed for this call.
        unsafe {
            (self.0.place)(
                source.raw(),
                slot.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                cell.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                abi::Str::new(moved),
                player.raw,
                position,
                before,
                after,
            )
        }
    }

    /// In an on_pickup callback, move part or all of that ground stack to
    /// a native slot or the callback owner's cell in this or a linked world.
    pub fn collect(
        self,
        source: World<'_>,
        entity: crate::entities::Entity<'_>,
        expected: &[u8],
        amount: u32,
        destination: World<'_>,
        credit: LinkedItemEnd<'_>,
    ) -> bool {
        let (slot, cell) = credit.raw();
        // SAFETY: the worlds, ground entity and both images outlive this call.
        unsafe {
            (self.0.collect)(
                source.raw(),
                entity.raw(),
                abi::Str::new(expected),
                amount,
                destination.raw(),
                slot.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                cell.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct LinkedPickupProvider(&'static abi::LinkedItemActionsV2);

pub fn require_linked_pickup_provider() -> Result<LinkedPickupProvider, InterfaceUnavailable> {
    // SAFETY: version 2 negotiates the complete optional ground/provider suffix.
    unsafe { crate::require_interface(abi::LINKED_ITEM_ACTIONS, 2) }.map(LinkedPickupProvider)
}

impl LinkedPickupProvider {
    /// During the genuine pickup callback, commit a prefix of this exact ground stack
    /// to one sided provider in another loaded dimension of the same save. The provider
    /// supplies its own pure afterimage. A stale witness or refusal pays zero.
    /// Caller route witnesses are unchanged and the remote ones include the adjacent Link.
    #[expect(
        clippy::too_many_arguments,
        reason = "one exact borrowed pickup decision"
    )]
    pub fn collect(
        self,
        source: World<'_>,
        entity: crate::entities::Entity<'_>,
        expected: &[u8],
        limit: u32,
        provider: ItemSnapshotCell<'_>,
        local_guards: &[crate::multi_entity_cas::Participant<'_>],
        remote_guards: &[crate::multi_entity_cas::Participant<'_>],
    ) -> u32 {
        if expected.is_empty()
            || limit == 0
            || local_guards.len().saturating_add(remote_guards.len())
                >= abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
        {
            return 0;
        }
        let (Some(local_guards), Some(remote_guards)) = (
            crate::multi_entity_cas::encode_participants(local_guards),
            crate::multi_entity_cas::encode_participants(remote_guards),
        ) else {
            return 0;
        };
        let provider = provider.capacity_witness();
        // SAFETY: the worlds, witnessed entity and all descriptors are borrowed until return.
        unsafe {
            (self.0.collect_provider)(
                source.raw(),
                entity.raw(),
                abi::Str::new(expected),
                limit,
                &provider,
                local_guards.as_ptr(),
                local_guards.len(),
                remote_guards.as_ptr(),
                remote_guards.len(),
            )
        }
    }
}

/// Journal a menu or crafting archive against an inventory in another loaded
/// dimension of this save. Pass the storage world to each operation.
#[derive(Clone, Copy)]
pub struct LinkedInventoryTransfer {
    pub deposit: NativeContainerDeposit,
    pub withdraw: NativeContainerWithdraw,
    pub content: ContentInventoryTransfer,
    pub archive: ArchiveSlotTransfer,
}

pub fn require_linked_inventory_transfer() -> Result<LinkedInventoryTransfer, InterfaceUnavailable>
{
    // SAFETY: the full v1 table contains the four complete embedded tables.
    let table: &abi::LinkedInventoryTransferV1 =
        unsafe { crate::require_interface(abi::LINKED_INVENTORY_TRANSFER, 1)? };
    Ok(LinkedInventoryTransfer {
        deposit: NativeContainerDeposit(&table.deposit),
        withdraw: NativeContainerWithdraw(&table.withdraw),
        content: ContentInventoryTransfer(&table.content),
        archive: ArchiveSlotTransfer(&table.archive),
    })
}

#[derive(Clone, Copy)]
pub struct ContentInventoryTransfer(&'static abi::ContentInventoryTransferV1);

pub fn require_content_inventory_transfer() -> Result<ContentInventoryTransfer, InterfaceUnavailable>
{
    // SAFETY: this is the complete v1 table.
    unsafe { crate::require_interface(abi::CONTENT_INVENTORY_TRANSFER, 1) }
        .map(ContentInventoryTransfer)
}

/// Joint block and player settlement for a managed result action.
#[derive(Clone, Copy)]
pub struct MenuResultTransfer(&'static abi::ContentInventoryTransferV2);

pub fn require_menu_result_transfer() -> Result<MenuResultTransfer, InterfaceUnavailable> {
    // SAFETY: require the complete v2 table including the result extension.
    unsafe { crate::require_interface(abi::CONTENT_INVENTORY_TRANSFER, 2) }.map(MenuResultTransfer)
}

impl MenuResultTransfer {
    /// Pay a result to the exact cursor or inventory of a managed result view.
    /// Extra stacks go to inventory first. Any inventory overflow drops at the
    /// player. A mismatched or full destination cursor rejects the whole edit.
    pub fn withdraw_result(
        self,
        world: World<'_>,
        view: CatalogueView<'_>,
        cell: crate::multi_entity_cas::Participant<'_>,
        result: &[u8],
        into_inventory: bool,
        remainders: &[&[u8]],
    ) -> bool {
        if remainders.len() > abi::MAX_RESULT_REMAINDERS {
            return false;
        }
        let extra: Vec<_> = remainders.iter().map(|raw| abi::Str::new(raw)).collect();
        // SAFETY: all descriptors, handles and bytes are borrowed for this call.
        unsafe {
            (self.0.withdraw_result)(
                world.raw(),
                view.player.raw,
                view.menu.0.0,
                view.menu.1,
                &cell.raw(),
                abi::Str::new(view.cursor),
                abi::Str::new(result),
                into_inventory,
                extra.as_ptr(),
                extra.len(),
            )
        }
    }
}

/// The exact open menu and its current cursor, including an empty cursor.
#[derive(Clone, Copy)]
pub struct CatalogueView<'a> {
    pub player: &'a crate::Player<'a>,
    pub menu: (crate::inventory_menu::MenuKind, u64),
    pub cursor: &'a [u8],
}

impl ContentInventoryTransfer {
    /// Debit a physical main inventory slot or the cursor into a loaded cell.
    /// The caller accounts for the credit inside the cell's replacement image.
    pub fn deposit(
        self,
        world: World<'_>,
        view: CatalogueView<'_>,
        cell: crate::multi_entity_cas::Participant<'_>,
        count: u8,
        from_slot: Option<(u8, &[u8])>,
    ) -> bool {
        let (slot, expected) = from_slot.map_or((-1, abi::Str::EMPTY), |(slot, expected)| {
            (i32::from(slot), abi::Str::new(expected))
        });
        // SAFETY: all descriptors, handles and bytes are borrowed synchronously.
        unsafe {
            (self.0.deposit)(
                world.raw(),
                view.player.raw,
                view.menu.0.0,
                view.menu.1,
                &cell.raw(),
                abi::Str::new(view.cursor),
                slot,
                expected,
                count,
            )
        }
    }

    /// Credit a cursor or inventory with overflow from an exact loaded cell.
    /// The caller accounts for the debit in the replacement image.
    pub fn withdraw(
        self,
        world: World<'_>,
        view: CatalogueView<'_>,
        cell: crate::multi_entity_cas::Participant<'_>,
        moved: &[u8],
        into_inventory: bool,
    ) -> bool {
        // SAFETY: all descriptors, handles and bytes are borrowed synchronously.
        unsafe {
            (self.0.withdraw)(
                world.raw(),
                view.player.raw,
                view.menu.0.0,
                view.menu.1,
                &cell.raw(),
                abi::Str::new(view.cursor),
                abi::Str::new(moved),
                into_inventory,
            )
        }
    }

    /// Deliver an exact credit from a loaded cell across dimensions of one save.
    pub fn to_inventory(
        self,
        source: World<'_>,
        player: &crate::Player<'_>,
        cell: crate::multi_entity_cas::Participant<'_>,
        moved: &[u8],
    ) -> bool {
        // SAFETY: the handles, edit and one stack are borrowed for this call.
        unsafe {
            (self.0.to_inventory)(source.raw(), player.raw, &cell.raw(), abi::Str::new(moved))
        }
    }

    /// Commit one matching block placement and the exact source debit together.
    pub fn place(
        self,
        world: World<'_>,
        player: &crate::Player<'_>,
        cell: crate::multi_entity_cas::Participant<'_>,
        moved: &[u8],
        destination: (Pos, u32, u32),
    ) -> bool {
        // SAFETY: the handles, edit and one stack are borrowed for this call.
        unsafe {
            (self.0.place)(
                world.raw(),
                player.raw,
                &cell.raw(),
                abi::Str::new(moved),
                destination.0,
                destination.1,
                destination.2,
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct NativeContainerDeposit(&'static abi::NativeContainerDepositV1);

pub fn require_native_container_deposit() -> Result<NativeContainerDeposit, InterfaceUnavailable> {
    // SAFETY: this is the published complete v1 table.
    unsafe { crate::require_interface(abi::NATIVE_CONTAINER_DEPOSIT, 1) }
        .map(NativeContainerDeposit)
}

pub struct NativeSlotCredit<'a> {
    pub position: Pos,
    pub state: u32,
    pub slot: u32,
    pub face: u8,
    pub count: u8,
    pub expected: &'a [u8],
}

impl NativeSlotCredit<'_> {
    fn raw(&self) -> abi::NativeContainerCredit {
        abi::NativeContainerCredit {
            position: self.position,
            state: self.state,
            slot: self.slot,
            face: self.face,
            count: self.count,
            expected: abi::Str::new(self.expected),
        }
    }
}

impl NativeContainerDeposit {
    /// Journal a sided slot credit with an exact cursor or main inventory debit.
    /// Use None for the cursor or pass the physical player slot and its complete image.
    pub fn deposit(
        self,
        world: World<'_>,
        player: &crate::Player<'_>,
        menu: (crate::inventory_menu::MenuKind, u64),
        credit: NativeSlotCredit<'_>,
        expected_cursor: &[u8],
        from_slot: Option<(u8, &[u8])>,
    ) -> bool {
        let credit = credit.raw();
        let (slot, expected) = from_slot.map_or((-1, abi::Str::EMPTY), |(slot, expected)| {
            (i32::from(slot), abi::Str::new(expected))
        });
        // SAFETY: the handles, descriptor and stack bytes are borrowed for this call.
        unsafe {
            (self.0.deposit)(
                world.raw(),
                player.raw,
                menu.0.0,
                menu.1,
                &raw const credit,
                abi::Str::new(expected_cursor),
                slot,
                expected,
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct NativeContainerWithdraw(&'static abi::NativeContainerWithdrawV1);

pub fn require_native_container_withdraw() -> Result<NativeContainerWithdraw, InterfaceUnavailable>
{
    // SAFETY: this is the published complete v1 table.
    unsafe { crate::require_interface(abi::NATIVE_CONTAINER_WITHDRAW, 1) }
        .map(NativeContainerWithdraw)
}

pub struct NativeSlotDebit<'a> {
    pub position: Pos,
    pub state: u32,
    pub slot: u32,
    pub face: u8,
    pub count: u8,
    pub expected: &'a [u8],
}

impl NativeSlotDebit<'_> {
    fn raw(&self) -> abi::NativeContainerDebit {
        abi::NativeContainerDebit {
            position: self.position,
            state: self.state,
            slot: self.slot,
            face: self.face,
            count: self.count,
            expected: abi::Str::new(self.expected),
        }
    }
}

/// Optional exact native-source placement by a stationary owned machine.
#[derive(Clone, Copy)]
pub struct MachineNativeItemPlacement(&'static abi::MachineNativeItemPlacementV1);

/// Negotiate the complete optional stationary machine placement capability.
pub fn require_machine_native_item_placement()
-> Result<MachineNativeItemPlacement, InterfaceUnavailable> {
    // SAFETY: the named v1 interface requires the complete placement table.
    unsafe { crate::require_interface(abi::MACHINE_NATIVE_ITEM_PLACEMENT, 1) }
        .map(MachineNativeItemPlacement)
}

impl MachineNativeItemPlacement {
    /// Pay exactly one block item from the actual native sided slot and place
    /// the native-selected block plan in the same loaded world.
    ///
    /// The three immutable witnesses are ordered as the live machine, its
    /// direct powered root, and the root's directly attached provider contact.
    /// Call only within the genuine owning machine tick. No player, caller
    /// supplied replacement block state, foreign archive or detached debit.
    #[allow(clippy::too_many_arguments)]
    pub fn place(
        self,
        world: World<'_>,
        debit: NativeSlotDebit<'_>,
        guard: &[crate::multi_entity_cas::Participant<'_>; 3],
        destination: (Pos, u8),
        hit: [f64; 3],
        yaw: f32,
        pitch: f32,
    ) -> bool {
        if debit.count != 1
            || debit.face >= 6
            || destination.1 >= 6
            || debit.position == destination.0
            || debit.expected.is_empty()
            || debit.expected.len() > abi::MAX_STACK_BYTES
            || !yaw.is_finite()
            || !(-90.0..=90.0).contains(&pitch)
            || hit.iter().any(|value| !(0.0..=1.0).contains(value))
            || guard.iter().enumerate().any(|(index, witness)| {
                witness.replacement != witness.expected.nbt.as_slice()
                    || witness.position == debit.position
                    || witness.position == destination.0
                    || guard[..index]
                        .iter()
                        .any(|previous| previous.position == witness.position)
            })
        {
            return false;
        }
        let debit = debit.raw();
        let guards = guard
            .each_ref()
            .map(crate::multi_entity_cas::Participant::raw);
        // SAFETY: world, complete debit, three exact immutable participants and
        // their stack/NBT borrows stay live through this synchronous call.
        unsafe {
            (self.0.place)(
                world.raw(),
                &raw const debit,
                guards.as_ptr(),
                guards.len(),
                destination.0,
                destination.1,
                abi::Vec3(hit),
                yaw,
                pitch,
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct NativeInventoryTransfer(&'static abi::NativeInventoryTransferV1);

pub fn require_native_inventory_transfer() -> Result<NativeInventoryTransfer, InterfaceUnavailable>
{
    // SAFETY: this is the published v1 table.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 1) }
        .map(NativeInventoryTransfer)
}

/// A catalogue transfer with an optional, independently checked device slot.
#[derive(Clone, Copy)]
pub struct CatalogueTransfer(&'static abi::NativeInventoryTransferV2);

pub fn require_catalogue_transfer() -> Result<CatalogueTransfer, InterfaceUnavailable> {
    // SAFETY: require the complete checked v2 table.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 2) }.map(CatalogueTransfer)
}

/// The clicked player's side of a catalogue transfer.
pub enum CatalogueEnd<'a> {
    ToCursor,
    ToInventory,
    FromCursor,
    FromSlot(u8, &'a [u8]),
}

impl CatalogueTransfer {
    /// Commit one whole stack or reject it. For a partial move, supply just the
    /// accepted count in `moved` and the full preimages on both ends. Inventory
    /// credits never spill. The optional device keeps its item and count.
    pub fn transfer(
        self,
        world: World<'_>,
        view: CatalogueView<'_>,
        storage: LinkedItemEnd<'_>,
        moved: &[u8],
        player: CatalogueEnd<'_>,
        device: Option<crate::player_transactions::SlotEdit<'_>>,
    ) -> bool {
        let (end, expected) = match player {
            CatalogueEnd::ToCursor => (abi::CATALOGUE_TO_CURSOR, abi::Str::EMPTY),
            CatalogueEnd::ToInventory => (abi::CATALOGUE_TO_INVENTORY, abi::Str::EMPTY),
            CatalogueEnd::FromCursor => (abi::CATALOGUE_FROM_CURSOR, abi::Str::EMPTY),
            CatalogueEnd::FromSlot(slot, stack) => (i32::from(slot), abi::Str::new(stack)),
        };
        let (native, cell) = storage.raw();
        let device = device.map(|edit| edit.raw());
        // SAFETY: all handles and preimage bytes stay live for this call.
        unsafe {
            (self.0.transfer_menu)(
                world.raw(),
                view.player.raw,
                view.menu.0.0,
                view.menu.1,
                abi::Str::new(view.cursor),
                native.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                cell.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                abi::Str::new(moved),
                end,
                expected,
                device.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }
}

/// A charged item gesture on a live linked catalogue, paid by one remote owned cell.
#[derive(Clone, Copy)]
pub struct LinkedCatalogueDevice(&'static abi::NativeInventoryTransferV12);

pub fn require_linked_catalogue_device() -> Result<LinkedCatalogueDevice, InterfaceUnavailable> {
    // SAFETY: the whole version-twelve table is required.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 12) }
        .map(LinkedCatalogueDevice)
}

impl LinkedCatalogueDevice {
    /// Settle exactly one remote owned cell with the actual open catalogue gesture
    /// and the independently compared physical device. No spill or uncharged fallback.
    pub fn transfer(
        self,
        remote: World<'_>,
        view: CatalogueView<'_>,
        storage: crate::multi_entity_cas::Participant<'_>,
        moved: &[u8],
        player: CatalogueEnd<'_>,
        device: crate::player_transactions::SlotEdit<'_>,
    ) -> bool {
        let (end, expected) = match player {
            CatalogueEnd::ToCursor => (abi::CATALOGUE_TO_CURSOR, abi::Str::EMPTY),
            CatalogueEnd::ToInventory => (abi::CATALOGUE_TO_INVENTORY, abi::Str::EMPTY),
            CatalogueEnd::FromCursor => (abi::CATALOGUE_FROM_CURSOR, abi::Str::EMPTY),
            CatalogueEnd::FromSlot(slot, stack) => (i32::from(slot), abi::Str::new(stack)),
        };
        // SAFETY: all descriptions, exact images and live handles are borrowed through the call.
        unsafe {
            (self.0.transfer_linked_catalogue_device)(
                remote.raw(),
                view.player.raw,
                view.menu.0.0,
                view.menu.1,
                abi::Str::new(view.cursor),
                &storage.raw(),
                abi::Str::new(moved),
                end,
                expected,
                &device.raw(),
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct LinkedCatalogueCohort(&'static abi::NativeInventoryTransferV13);

pub fn require_linked_catalogue_cohort() -> Result<LinkedCatalogueCohort, InterfaceUnavailable> {
    // SAFETY: v13 adds one complete cohort transaction after the v12 prefix.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 13) }
        .map(LinkedCatalogueCohort)
}

pub struct LinkedCatalogueCharge<'a> {
    pub local_guards: &'a [crate::multi_entity_cas::Participant<'a>],
    pub remote_cells: &'a [crate::multi_entity_cas::Participant<'a>],
    pub moved: &'a [u8],
    pub player: CatalogueEnd<'a>,
    pub device: crate::player_transactions::SlotEdit<'a>,
}

impl LinkedCatalogueCohort {
    /// Settle the exact admitted amount and physical charge once.
    ///
    /// Local witnesses pin the menu owner's antenna and Receiver. Remote
    /// participants supply the unchanged Controller and Transmitter beside
    /// the complete exact opposite digital delta. All cells belong to the
    /// menu owner. No foreign provider or overflow is admitted.
    pub fn transfer(
        self,
        remote: World<'_>,
        view: CatalogueView<'_>,
        charge: LinkedCatalogueCharge<'_>,
    ) -> bool {
        if charge.local_guards.len() < 2
            || charge.remote_cells.len() < 3
            || charge
                .local_guards
                .len()
                .saturating_add(charge.remote_cells.len())
                > abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
        {
            return false;
        }
        let (Some(local), Some(cells)) = (
            crate::multi_entity_cas::encode_participants(charge.local_guards),
            crate::multi_entity_cas::encode_participants(charge.remote_cells),
        ) else {
            return false;
        };
        let (end, expected_slot) = match charge.player {
            CatalogueEnd::ToCursor => (abi::CATALOGUE_TO_CURSOR, abi::Str::EMPTY),
            CatalogueEnd::ToInventory => (abi::CATALOGUE_TO_INVENTORY, abi::Str::EMPTY),
            CatalogueEnd::FromCursor => (abi::CATALOGUE_FROM_CURSOR, abi::Str::EMPTY),
            CatalogueEnd::FromSlot(slot, stack) => (i32::from(slot), abi::Str::new(stack)),
        };
        let descriptor = abi::LinkedCatalogueCohortEdit {
            local_guards: local.as_ptr(),
            local_count: local.len(),
            remote_cells: cells.as_ptr(),
            remote_count: cells.len(),
            moved: abi::Str::new(charge.moved),
            end,
            expected_slot,
            device: charge.device.raw(),
        };
        // SAFETY: the exact images and worlds remain borrowed throughout this call.
        unsafe {
            (self.0.transfer_linked_catalogue_cohort)(
                remote.raw(),
                view.player.raw,
                view.menu.0.0,
                view.menu.1,
                abi::Str::new(view.cursor),
                &descriptor,
            )
        }
    }
}

/// A native empty bucket, measured storage debit and the current result click are one payment.
#[derive(Clone, Copy)]
pub struct CatalogueBucketTransfer(&'static abi::NativeInventoryTransferV4);

pub fn require_catalogue_bucket() -> Result<CatalogueBucketTransfer, InterfaceUnavailable> {
    // SAFETY: the appended bucket operation is negotiated only on complete v4 hosts.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 4) }
        .map(CatalogueBucketTransfer)
}

pub struct CatalogueBucket<'a> {
    pub source: LinkedItemEnd<'a>,
    pub cells: &'a [crate::multi_entity_cas::Participant<'a>],
    pub fluid: &'a str,
    pub quick: bool,
    pub device: Option<crate::player_transactions::SlotEdit<'a>>,
}

impl CatalogueBucketTransfer {
    /// Is this exact loaded native container safe to look up without generating loot?
    /// Does not open its ordinary handler or grant transfer authority.
    pub fn can_inspect_native(self, world: World<'_>, position: Pos, state: u32) -> bool {
        // SAFETY: the world is borrowed and the predicate does not return a retained handle.
        unsafe { (self.0.can_inspect_native)(world.raw(), position, state) }
    }

    /// One unchanged owned bridge beside the sided source and one or more changed
    /// owned storage cells. The normal result click determines where the filled bucket goes.
    pub fn fill(
        self,
        world: World<'_>,
        view: CatalogueView<'_>,
        payment: CatalogueBucket<'_>,
    ) -> bool {
        let CatalogueBucket {
            source,
            cells,
            fluid,
            quick,
            device,
        } = payment;
        let (Some(native), None) = source.raw() else {
            return false;
        };
        if !view.cursor.is_empty()
            || !(2..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cells.len())
        {
            return false;
        }
        let cells = cells
            .iter()
            .map(crate::multi_entity_cas::Participant::raw)
            .collect::<Vec<_>>();
        let device = device.map(|edit| edit.raw());
        // SAFETY: descriptors and bytes remain borrowed and valid until return.
        unsafe {
            (self.0.fill_catalogue_bucket)(
                world.raw(),
                view.player.raw,
                view.menu.0.0,
                view.menu.1,
                &raw const native,
                cells.as_ptr(),
                cells.len(),
                abi::Str::from(fluid),
                quick,
                device.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct PlayerBucketTransfer(&'static abi::NativeInventoryTransferV5);

/// A physical bucket fills from another dimension of the same save.
#[derive(Clone, Copy)]
pub struct LinkedCarriedCatalogueBucket(&'static abi::NativeInventoryTransferV6);

pub fn require_linked_carried_catalogue_bucket()
-> Result<LinkedCarriedCatalogueBucket, InterfaceUnavailable> {
    // SAFETY: negotiate the complete appended linked bucket capability.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 6) }
        .map(LinkedCarriedCatalogueBucket)
}

impl LinkedCarriedCatalogueBucket {
    /// Fill one native water or lava bucket from the actual current typed catalogue gesture.
    /// All exact participants belong to the menu owner in the authoritative `source` world,
    /// which must be another dimension of the Survival player's save. The viewer must have
    /// an empty cursor and a plain bucket in main inventory or offhand. Quick move requires a free
    /// main slot after the exact debit; no ground drop or separate payment is allowed.
    pub fn fill(
        self,
        source: World<'_>,
        view: CatalogueView<'_>,
        cells: &[crate::multi_entity_cas::Participant<'_>],
        fluid: &str,
        quick: bool,
    ) -> bool {
        if !view.cursor.is_empty()
            || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cells.len())
        {
            return false;
        }
        let cells = cells
            .iter()
            .map(crate::multi_entity_cas::Participant::raw)
            .collect::<Vec<_>>();
        // SAFETY: the view, source world, fluid name, and exact participant images are borrowed.
        unsafe {
            (self.0.fill_linked_carried_catalogue_bucket)(
                source.raw(),
                view.player.raw,
                view.menu.0.0,
                view.menu.1,
                abi::Str::new(view.cursor),
                cells.as_ptr(),
                cells.len(),
                abi::Str::from(fluid),
                quick,
            )
        }
    }
}

/// The actually clicked player's plain full bucket. Cursor payment returns the
/// empty bucket to the cursor; the shift-click case replaces the same main slot.
pub enum LinkedBucketPayer<'a> {
    Cursor,
    MainSlot(u8, &'a [u8]),
}

#[derive(Clone, Copy)]
pub struct LinkedCarriedCatalogueDeposit(&'static abi::NativeInventoryTransferV7);

pub fn require_linked_carried_catalogue_deposit()
-> Result<LinkedCarriedCatalogueDeposit, InterfaceUnavailable> {
    // SAFETY: the interface negotiation validates the complete V7 suffix.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 7) }
        .map(LinkedCarriedCatalogueDeposit)
}

impl LinkedCarriedCatalogueDeposit {
    /// Pay one ordinary water/lava bucket during the owner's real typed deposit
    /// gesture, and return the plain empty bucket in one settlement. Every
    /// destination cell must belong to the menu owner in the other dimension.
    /// The caller accounts for exactly one measure in its admitted replacements.
    pub fn deposit(
        self,
        destination: World<'_>,
        view: CatalogueView<'_>,
        cells: &[crate::multi_entity_cas::Participant<'_>],
        fluid: &str,
        payer: LinkedBucketPayer<'_>,
    ) -> bool {
        if !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cells.len()) {
            return false;
        }
        let (source_slot, expected_slot) = match payer {
            LinkedBucketPayer::Cursor if !view.cursor.is_empty() => (-1, abi::Str::EMPTY),
            LinkedBucketPayer::MainSlot(slot, source)
                if slot < 36 && view.cursor.is_empty() && !source.is_empty() =>
            {
                (i32::from(slot), abi::Str::new(source))
            }
            _ => return false,
        };
        let cells = cells
            .iter()
            .map(crate::multi_entity_cas::Participant::raw)
            .collect::<Vec<_>>();
        // SAFETY: the view, destination, payer and participant images are borrowed.
        unsafe {
            (self.0.deposit_linked_carried_catalogue_bucket)(
                destination.raw(),
                view.player.raw,
                view.menu.0.0,
                view.menu.1,
                abi::Str::new(view.cursor),
                cells.as_ptr(),
                cells.len(),
                abi::Str::from(fluid),
                source_slot,
                expected_slot,
            )
        }
    }
}

/// A genuine singleton on the typed catalogue cursor or physically clicked main slot.
pub enum LinkedFluidContainer<'a> {
    Cursor,
    MainSlot(u8, &'a [u8]),
}

#[derive(Clone, Copy)]
pub struct LinkedCatalogueFluidContainer(&'static abi::NativeInventoryTransferV8);

pub fn require_linked_catalogue_fluid_container()
-> Result<LinkedCatalogueFluidContainer, InterfaceUnavailable> {
    // SAFETY: the interface negotiation validates the complete V8 suffix.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 8) }
        .map(LinkedCatalogueFluidContainer)
}

impl LinkedCatalogueFluidContainer {
    /// Settle the exact registered item's one-step, component-bearing fluid plan
    /// against owned cells in another dimension of the same Survival save.
    /// A cursor can fill or drain; a clicked main slot can drain only.
    /// No overflow, held-item fallback, archive or detached slot edit is admitted.
    #[expect(
        clippy::too_many_arguments,
        reason = "consume one scoped catalogue quote"
    )]
    pub fn exchange(
        self,
        remote: World<'_>,
        view: CatalogueView<'_>,
        cells: &[crate::multi_entity_cas::Participant<'_>],
        fluid: &crate::services::item_fluid::Fluid,
        amount: u32,
        fill_container: bool,
        payer: LinkedFluidContainer<'_>,
    ) -> bool {
        if amount == 0 || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cells.len()) {
            return false;
        }
        let (source_slot, expected_slot) = match payer {
            LinkedFluidContainer::Cursor if !view.cursor.is_empty() => (-1, abi::Str::EMPTY),
            LinkedFluidContainer::MainSlot(slot, source)
                if !fill_container && slot < 36 && view.cursor.is_empty() && !source.is_empty() =>
            {
                (i32::from(slot), abi::Str::new(source))
            }
            _ => return false,
        };
        let cells = cells
            .iter()
            .map(crate::multi_entity_cas::Participant::raw)
            .collect::<Vec<_>>();
        let payment = abi::LinkedFluidContainerEdit {
            fluid: abi::Str::from(fluid.id.as_str()),
            components: abi::Str::new(&fluid.components),
            amount,
            fill_container,
            source_slot,
            expected_slot,
        };
        // SAFETY: the view, exact cells and qualified payment stay borrowed for the call.
        unsafe {
            (self.0.exchange_linked_catalogue_fluid_container)(
                remote.raw(),
                view.player.raw,
                view.menu.0.0,
                view.menu.1,
                abi::Str::new(view.cursor),
                cells.as_ptr(),
                cells.len(),
                &raw const payment,
            )
        }
    }
}

/// Charged, exact plain bucket gestures for a linked digital catalogue.
#[derive(Clone, Copy)]
pub struct LinkedCatalogueBucketDevice(&'static abi::NativeInventoryTransferV16);

pub fn require_linked_catalogue_bucket_device()
-> Result<LinkedCatalogueBucketDevice, InterfaceUnavailable> {
    // SAFETY: version 16 extends the complete native inventory transfer prefix.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 16) }
        .map(LinkedCatalogueBucketDevice)
}

pub struct LinkedCatalogueBucketCharge<'a> {
    pub local_guards: &'a [crate::multi_entity_cas::Participant<'a>],
    pub remote_cells: &'a [crate::multi_entity_cas::Participant<'a>],
    pub fluid: &'a str,
    pub player: CatalogueEnd<'a>,
    pub device: crate::player_transactions::SlotEdit<'a>,
}

impl LinkedCatalogueBucketDevice {
    /// Pay one physical opening-device charge and one whole plain water/lava bucket.
    /// The real fill consumes an eligible carried bucket; the real return uses
    /// the exact filled cursor or Shift-clicked main slot. The two unchanged
    /// local and two unchanged remote guards must fence the owned digital route.
    pub fn transfer(
        self,
        remote: World<'_>,
        view: CatalogueView<'_>,
        charge: LinkedCatalogueBucketCharge<'_>,
    ) -> bool {
        if charge.local_guards.len() != 2
            || !(3..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS - 2)
                .contains(&charge.remote_cells.len())
        {
            return false;
        }
        let (Some(local), Some(cells)) = (
            crate::multi_entity_cas::encode_participants(charge.local_guards),
            crate::multi_entity_cas::encode_participants(charge.remote_cells),
        ) else {
            return false;
        };
        let (end, expected_slot) = match charge.player {
            CatalogueEnd::ToCursor => (abi::CATALOGUE_TO_CURSOR, abi::Str::EMPTY),
            CatalogueEnd::ToInventory => (abi::CATALOGUE_TO_INVENTORY, abi::Str::EMPTY),
            CatalogueEnd::FromCursor => (abi::CATALOGUE_FROM_CURSOR, abi::Str::EMPTY),
            CatalogueEnd::FromSlot(slot, stack) => (i32::from(slot), abi::Str::new(stack)),
        };
        let offer = abi::LinkedCatalogueBucketDeviceEdit {
            local_guards: local.as_ptr(),
            local_count: local.len(),
            remote_cells: cells.as_ptr(),
            remote_count: cells.len(),
            fluid: abi::Str::from(charge.fluid),
            end,
            expected_slot,
            device: charge.device.raw(),
        };
        // SAFETY: this synchronous call borrows the view, route and exact stack images.
        unsafe {
            (self.0.transfer_linked_catalogue_bucket_device)(
                remote.raw(),
                view.player.raw,
                view.menu.0.0,
                view.menu.1,
                abi::Str::new(view.cursor),
                &raw const offer,
            )
        }
    }
}

/// Ordinary carried bucket gestures for linked digital stock in both worlds.
#[derive(Clone, Copy)]
pub struct LinkedCatalogueBucketCohort(&'static abi::NativeInventoryTransferV17);

pub fn require_linked_catalogue_bucket_cohort()
-> Result<LinkedCatalogueBucketCohort, InterfaceUnavailable> {
    // SAFETY: v17 supplies the complete appended two-cohort action.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 17) }
        .map(LinkedCatalogueBucketCohort)
}

pub struct LinkedCatalogueBucketCohortPayment<'a> {
    pub local_cells: &'a [crate::multi_entity_cas::Participant<'a>],
    pub remote_cells: &'a [crate::multi_entity_cas::Participant<'a>],
    pub fluid: &'a str,
    pub player: CatalogueEnd<'a>,
}

impl LinkedCatalogueBucketCohort {
    /// Settle one plain held bucket with exact owned fluid cells in both worlds.
    /// Include two unchanged route witnesses per world and at least one funded
    /// owned cell per side. This is not a stored payer, provider or device charge.
    pub fn transfer(
        self,
        remote: World<'_>,
        view: CatalogueView<'_>,
        pay: LinkedCatalogueBucketCohortPayment<'_>,
    ) -> bool {
        if pay.local_cells.len() < 3
            || pay.remote_cells.len() < 3
            || pay.local_cells.len().saturating_add(pay.remote_cells.len())
                > abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
        {
            return false;
        }
        let (Some(local), Some(cells)) = (
            crate::multi_entity_cas::encode_participants(pay.local_cells),
            crate::multi_entity_cas::encode_participants(pay.remote_cells),
        ) else {
            return false;
        };
        let (end, expected_slot) = match pay.player {
            CatalogueEnd::ToCursor => (abi::CATALOGUE_TO_CURSOR, abi::Str::EMPTY),
            CatalogueEnd::ToInventory => (abi::CATALOGUE_TO_INVENTORY, abi::Str::EMPTY),
            CatalogueEnd::FromCursor => (abi::CATALOGUE_FROM_CURSOR, abi::Str::EMPTY),
            CatalogueEnd::FromSlot(slot, stack) => (i32::from(slot), abi::Str::new(stack)),
        };
        let offer = abi::LinkedCatalogueBucketCohortEdit {
            local_cells: local.as_ptr(),
            local_count: local.len(),
            remote_cells: cells.as_ptr(),
            remote_count: cells.len(),
            fluid: abi::Str::from(pay.fluid),
            end,
            expected_slot,
        };
        // SAFETY: this synchronous call borrows the actual view and exact state images.
        unsafe {
            (self.0.transfer_linked_catalogue_bucket_cohort)(
                remote.raw(),
                view.player.raw,
                view.menu.0.0,
                view.menu.1,
                abi::Str::new(view.cursor),
                &raw const offer,
            )
        }
    }
}

/// Charged ordinary item gestures using owned Receiver-side digital stock.
#[derive(Clone, Copy)]
pub struct LinkedCatalogueDeviceSplit(&'static abi::NativeInventoryTransferV18);

pub fn require_linked_catalogue_device_split()
-> Result<LinkedCatalogueDeviceSplit, InterfaceUnavailable> {
    // SAFETY: v18 supplies the complete appended charged split action.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 18) }
        .map(LinkedCatalogueDeviceSplit)
}

pub struct LinkedCatalogueDeviceSplitPayment<'a> {
    pub local_cells: &'a [crate::multi_entity_cas::Participant<'a>],
    pub remote_cells: &'a [crate::multi_entity_cas::Participant<'a>],
    pub moved: &'a [u8],
    pub player: CatalogueEnd<'a>,
    pub device: crate::player_transactions::SlotEdit<'a>,
}

impl LinkedCatalogueDeviceSplit {
    /// Settle one ordinary item gesture with the real opening-device charge.
    /// Include two unchanged route witnesses per world and at least one changed
    /// local owned cell. Remote cells may be guard-only. No foreign provider is admitted.
    pub fn transfer(
        self,
        remote: World<'_>,
        view: CatalogueView<'_>,
        pay: LinkedCatalogueDeviceSplitPayment<'_>,
    ) -> bool {
        if pay.local_cells.len() < 3
            || pay.remote_cells.len() < 2
            || pay.local_cells.len().saturating_add(pay.remote_cells.len())
                > abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
        {
            return false;
        }
        let (Some(local), Some(cells)) = (
            crate::multi_entity_cas::encode_participants(pay.local_cells),
            crate::multi_entity_cas::encode_participants(pay.remote_cells),
        ) else {
            return false;
        };
        let (end, expected_slot) = match pay.player {
            CatalogueEnd::ToCursor => (abi::CATALOGUE_TO_CURSOR, abi::Str::EMPTY),
            CatalogueEnd::ToInventory => (abi::CATALOGUE_TO_INVENTORY, abi::Str::EMPTY),
            CatalogueEnd::FromCursor => (abi::CATALOGUE_FROM_CURSOR, abi::Str::EMPTY),
            CatalogueEnd::FromSlot(slot, stack) => (i32::from(slot), abi::Str::new(stack)),
        };
        let offer = abi::LinkedCatalogueDeviceSplitEdit {
            local_cells: local.as_ptr(),
            local_count: local.len(),
            remote_cells: cells.as_ptr(),
            remote_count: cells.len(),
            moved: abi::Str::new(pay.moved),
            end,
            expected_slot,
            device: pay.device.raw(),
        };
        // SAFETY: this synchronous call borrows the actual view and exact state images.
        unsafe {
            (self.0.transfer_linked_catalogue_device_split)(
                remote.raw(),
                view.player.raw,
                view.menu.0.0,
                view.menu.1,
                abi::Str::new(view.cursor),
                &raw const offer,
            )
        }
    }
}

/// Charged carried bucket gestures for linked digital stock in both worlds.
#[derive(Clone, Copy)]
pub struct LinkedCatalogueBucketDeviceSplit(&'static abi::NativeInventoryTransferV19);

pub fn require_linked_catalogue_bucket_device_split()
-> Result<LinkedCatalogueBucketDeviceSplit, InterfaceUnavailable> {
    // SAFETY: v19 supplies the complete appended charged bucket action.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 19) }
        .map(LinkedCatalogueBucketDeviceSplit)
}

pub struct LinkedCatalogueBucketDeviceSplitPayment<'a> {
    pub local_cells: &'a [crate::multi_entity_cas::Participant<'a>],
    pub remote_cells: &'a [crate::multi_entity_cas::Participant<'a>],
    pub fluid: &'a str,
    pub player: CatalogueEnd<'a>,
    pub device: crate::player_transactions::SlotEdit<'a>,
}

impl LinkedCatalogueBucketDeviceSplit {
    /// Settle one plain held bucket and the exact physical opening-device charge.
    /// Include two unchanged route witnesses per world and at least one changed
    /// owned cell per side. This is not a stored payer or provider transfer.
    pub fn transfer(
        self,
        remote: World<'_>,
        view: CatalogueView<'_>,
        pay: LinkedCatalogueBucketDeviceSplitPayment<'_>,
    ) -> bool {
        if pay.local_cells.len() < 3
            || pay.remote_cells.len() < 3
            || pay.local_cells.len().saturating_add(pay.remote_cells.len())
                > abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
        {
            return false;
        }
        let (Some(local), Some(cells)) = (
            crate::multi_entity_cas::encode_participants(pay.local_cells),
            crate::multi_entity_cas::encode_participants(pay.remote_cells),
        ) else {
            return false;
        };
        let (end, expected_slot) = match pay.player {
            CatalogueEnd::ToCursor => (abi::CATALOGUE_TO_CURSOR, abi::Str::EMPTY),
            CatalogueEnd::ToInventory => (abi::CATALOGUE_TO_INVENTORY, abi::Str::EMPTY),
            CatalogueEnd::FromCursor => (abi::CATALOGUE_FROM_CURSOR, abi::Str::EMPTY),
            CatalogueEnd::FromSlot(slot, stack) => (i32::from(slot), abi::Str::new(stack)),
        };
        let offer = abi::LinkedCatalogueBucketDeviceSplitEdit {
            bucket: abi::LinkedCatalogueBucketCohortEdit {
                local_cells: local.as_ptr(),
                local_count: local.len(),
                remote_cells: cells.as_ptr(),
                remote_count: cells.len(),
                fluid: abi::Str::from(pay.fluid),
                end,
                expected_slot,
            },
            device: pay.device.raw(),
        };
        // SAFETY: this synchronous call borrows the actual view and exact state images.
        unsafe {
            (self.0.transfer_linked_catalogue_bucket_device_split)(
                remote.raw(),
                view.player.raw,
                view.menu.0.0,
                view.menu.1,
                abi::Str::new(view.cursor),
                &raw const offer,
            )
        }
    }
}

/// Exact plain item payment through one real two-card relay.
#[derive(Clone, Copy)]
pub struct RelayedCatalogue(&'static abi::NativeInventoryTransferV20);

/// Negotiate the complete uncharged relay gesture, not an arbitrary route walker.
pub fn require_relayed_catalogue() -> Result<RelayedCatalogue, InterfaceUnavailable> {
    // SAFETY: version 20 includes the complete appended call after all previous prefixes.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 20) }.map(RelayedCatalogue)
}

pub struct RelayedCataloguePayment<'a> {
    /// Grid, terminal Receiver, root Transmitter, Controller, changed ordinary bank.
    pub local: &'a [crate::multi_entity_cas::Participant<'a>; 5],
    /// Transit Receiver and Transmitter; both are immutable physical witnesses.
    pub transit: &'a [crate::multi_entity_cas::Participant<'a>; 2],
    pub moved: &'a [u8],
    pub player: CatalogueEnd<'a>,
}

impl RelayedCatalogue {
    /// Settle one actual ordinary cursor or Shift gesture with one exact digital payer.
    ///
    /// The payer and the player are in the same loaded world. The opt-in mod
    /// resolves both installed cards and the one powered root. The host fences
    /// the exact adjacent route, both worlds in the same save, and the current action before writing.
    pub fn transfer(
        self,
        transit_world: World<'_>,
        view: CatalogueView<'_>,
        payment: RelayedCataloguePayment<'_>,
    ) -> bool {
        let (Some(local), Some(transit)) = (
            crate::multi_entity_cas::encode_participants(payment.local),
            crate::multi_entity_cas::encode_participants(payment.transit),
        ) else {
            return false;
        };
        let (Ok(local), Ok(transit)) = (local.try_into(), transit.try_into()) else {
            return false;
        };
        let (end, expected_slot) = match payment.player {
            CatalogueEnd::ToCursor => (abi::CATALOGUE_TO_CURSOR, abi::Str::EMPTY),
            CatalogueEnd::ToInventory => (abi::CATALOGUE_TO_INVENTORY, abi::Str::EMPTY),
            CatalogueEnd::FromCursor => (abi::CATALOGUE_FROM_CURSOR, abi::Str::EMPTY),
            CatalogueEnd::FromSlot(slot, stack) => (i32::from(slot), abi::Str::new(stack)),
        };
        let offer = abi::RelayedCatalogueEdit {
            local,
            transit,
            moved: abi::Str::new(payment.moved),
            end,
            expected_slot,
        };
        // SAFETY: both worlds, the menu and the marked exact participants stay live until return.
        unsafe {
            (self.0.transfer_relayed_catalogue)(
                transit_world.raw(),
                view.player.raw,
                view.menu.0.0,
                view.menu.1,
                abi::Str::new(view.cursor),
                &offer,
            )
        }
    }
}

/// One ordinary uncharged gesture against an adjacent Storage Block on each side.
#[derive(Clone, Copy)]
pub struct LinkedCatalogueItemPair(&'static abi::NativeInventoryTransferV23);

pub fn require_linked_catalogue_item_pair()
-> Result<LinkedCatalogueItemPair, InterfaceUnavailable> {
    // SAFETY: version 23 includes the complete appended item-pair operation.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 23) }
        .map(LinkedCatalogueItemPair)
}

pub struct LinkedCatalogueItemPairPayment<'a> {
    pub local: &'a [crate::multi_entity_cas::Participant<'a>; 3],
    pub remote: &'a [crate::multi_entity_cas::Participant<'a>; 3],
    pub moved: &'a [u8],
    pub player: CatalogueEnd<'a>,
}

impl LinkedCatalogueItemPair {
    /// The first two images on each side are immutable physical route witnesses.
    /// A Storage Block that contributes zero is still fenced; at least one bank
    /// pays. Both worlds and the exact live ordinary catalogue action settle
    /// once, with no device debit, foreign callback or item overflow.
    pub fn transfer(
        self,
        remote: World<'_>,
        view: CatalogueView<'_>,
        payment: LinkedCatalogueItemPairPayment<'_>,
    ) -> bool {
        let (Some(local), Some(source)) = (
            crate::multi_entity_cas::encode_participants(payment.local),
            crate::multi_entity_cas::encode_participants(payment.remote),
        ) else {
            return false;
        };
        let (Ok(local), Ok(source)) = (local.try_into(), source.try_into()) else {
            return false;
        };
        let (end, expected_slot) = match payment.player {
            CatalogueEnd::ToCursor => (abi::CATALOGUE_TO_CURSOR, abi::Str::EMPTY),
            CatalogueEnd::ToInventory => (abi::CATALOGUE_TO_INVENTORY, abi::Str::EMPTY),
            CatalogueEnd::FromCursor => (abi::CATALOGUE_FROM_CURSOR, abi::Str::EMPTY),
            CatalogueEnd::FromSlot(slot, stack) => (i32::from(slot), abi::Str::new(stack)),
        };
        let offer = abi::LinkedCatalogueItemPairEdit {
            local,
            remote: source,
            moved: abi::Str::new(payment.moved),
            end,
            expected_slot,
        };
        // SAFETY: the exact images, active view and world remain borrowed through return.
        unsafe {
            (self.0.transfer_linked_catalogue_item_pair)(
                remote.raw(),
                view.player.raw,
                view.menu.0.0,
                view.menu.1,
                abi::Str::new(view.cursor),
                &raw const offer,
            )
        }
    }
}

/// Exact sided resource and amount consumed or supplied by the linked provider.
pub struct LinkedFluidProvider<'a> {
    pub target: (Pos, u8, &'a crate::content::EntitySnapshot),
    pub fluid: &'a crate::services::item_fluid::Fluid,
    pub amount: u32,
    pub insert: bool,
}

/// Fill a carried bucket with one opted-in physical reservoir and owned fluid.
#[derive(Clone, Copy)]
pub struct PlayerBucketProvider(&'static abi::NativeInventoryTransferV15);

pub fn require_player_bucket_provider() -> Result<PlayerBucketProvider, InterfaceUnavailable> {
    // SAFETY: the version supplies the complete optional suffix after the V14 prefix.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 15) }
        .map(PlayerBucketProvider)
}

pub struct PlayerBucketProviderPayment<'a> {
    pub provider: LinkedFluidProvider<'a>,
    /// Unchanged interaction block, Controller, and directly adjacent External.
    pub local_guards: &'a [crate::multi_entity_cas::Participant<'a>],
    pub cells: &'a [crate::multi_entity_cas::Participant<'a>],
    pub owned_amount: u32,
}

impl PlayerBucketProvider {
    /// Re-plan the native provider from its exact physical face and saved image.
    /// Pays only from a genuine carried bucket, including overflow to a native drop.
    pub fn fill(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        pay: PlayerBucketProviderPayment<'_>,
    ) -> bool {
        if pay.local_guards.len() != 3
            || pay.cells.is_empty()
            || pay.cells.len() + 3 >= abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
        {
            return false;
        }
        let (Some(guards), Some(cells)) = (
            crate::multi_entity_cas::encode_participants(pay.local_guards),
            crate::multi_entity_cas::encode_participants(pay.cells),
        ) else {
            return false;
        };
        let provider = crate::fluid_world::provider_edit(
            pay.provider.target,
            pay.provider.fluid,
            pay.provider.amount,
            pay.provider.insert,
        );
        let request = abi::PlayerBucketProviderEdit {
            provider,
            local_guards: guards.as_ptr(),
            local_count: guards.len(),
            cells: cells.as_ptr(),
            cell_count: cells.len(),
            owned_amount: pay.owned_amount,
        };
        // SAFETY: the world, player, typed fluid and exact route images outlive the synchronous call.
        unsafe {
            (self.0.fill_player_bucket_provider)(world.raw(), player.raw(), &raw const request)
        }
    }
}

/// One front interaction paid from independent registered item and fluid faces.
#[derive(Clone, Copy)]
pub struct PlayerRegisteredBucketProvider(&'static abi::NativeInventoryTransferV21);

pub fn require_player_registered_bucket_provider()
-> Result<PlayerRegisteredBucketProvider, InterfaceUnavailable> {
    // SAFETY: version 21 includes the entire optional registered payer suffix.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 21) }
        .map(PlayerRegisteredBucketProvider)
}

pub struct PlayerRegisteredBucketProviderPayment<'a> {
    pub provider: LinkedFluidProvider<'a>,
    pub payer: ItemSnapshotCell<'a>,
    pub slot: u32,
    /// Monitor, Controller, the physical fluid contact, then the physical item contact.
    pub guards: &'a [crate::multi_entity_cas::Participant<'a>; 4],
    pub cells: &'a [crate::multi_entity_cas::Participant<'a>],
    pub owned_amount: u32,
}

impl PlayerRegisteredBucketProvider {
    /// Re-plan both admitted foreign faces and fill one real result.
    ///
    /// No eligible carried bucket may exist. Exactly one plain network bucket
    /// and one complete measure are spent, with a native overflow drop if needed.
    pub fn fill(
        self,
        world: World<'_>,
        actor: crate::entities::Entity<'_>,
        pay: PlayerRegisteredBucketProviderPayment<'_>,
    ) -> bool {
        if pay.payer.world.raw() != world.raw()
            || pay.slot >= abi::MAX_CONTAINER_PAGE_SLOTS
            || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS - 6).contains(&pay.cells.len())
        {
            return false;
        }
        let (Some(guards), Some(cells)) = (
            crate::multi_entity_cas::encode_participants(pay.guards),
            crate::multi_entity_cas::encode_participants(pay.cells),
        ) else {
            return false;
        };
        let Ok(guards) = guards.try_into() else {
            return false;
        };
        let request = abi::PlayerRegisteredBucketProviderEdit {
            provider: crate::fluid_world::provider_edit(
                pay.provider.target,
                pay.provider.fluid,
                pay.provider.amount,
                pay.provider.insert,
            ),
            payer: pay.payer.capacity_witness(),
            slot: pay.slot,
            guards,
            cells: cells.as_ptr(),
            cell_count: cells.len(),
            owned_amount: pay.owned_amount,
        };
        // SAFETY: the two exact provider proposals, world and player stay live until return.
        unsafe {
            (self.0.fill_player_registered_bucket_provider)(
                world.raw(),
                actor.raw(),
                &raw const request,
            )
        }
    }
}

/// A front interaction paid from one shared pure registered item/fluid cell.
#[derive(Clone, Copy)]
pub struct PlayerJointBucketProvider(&'static abi::NativeInventoryTransferV24);

pub fn require_player_joint_bucket_provider()
-> Result<PlayerJointBucketProvider, InterfaceUnavailable> {
    // SAFETY: version 24 includes the complete optional joint provider suffix.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 24) }
        .map(PlayerJointBucketProvider)
}

pub struct PlayerJointBucketProviderPayment<'a> {
    pub provider: LinkedFluidProvider<'a>,
    pub slot: u32,
    /// Monitor, Controller, one shared physical contact.
    pub guards: &'a [crate::multi_entity_cas::Participant<'a>; 3],
    pub cells: &'a [crate::multi_entity_cas::Participant<'a>],
    pub owned_amount: u32,
}

impl PlayerJointBucketProvider {
    /// Both owner quotes are staged against the same exact physical preimage.
    /// No eligible carried bucket may exist; no caller-provided foreign replacement.
    pub fn fill(
        self,
        world: World<'_>,
        actor: crate::entities::Entity<'_>,
        pay: PlayerJointBucketProviderPayment<'_>,
    ) -> bool {
        if pay.slot >= abi::MAX_CONTAINER_PAGE_SLOTS
            || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS - 4).contains(&pay.cells.len())
        {
            return false;
        }
        let (Some(guards), Some(cells)) = (
            crate::multi_entity_cas::encode_participants(pay.guards),
            crate::multi_entity_cas::encode_participants(pay.cells),
        ) else {
            return false;
        };
        let Ok(guards) = guards.try_into() else {
            return false;
        };
        let request = abi::PlayerJointBucketProviderEdit {
            provider: crate::fluid_world::provider_edit(
                pay.provider.target,
                pay.provider.fluid,
                pay.provider.amount,
                pay.provider.insert,
            ),
            slot: pay.slot,
            guards,
            cells: cells.as_ptr(),
            cell_count: cells.len(),
            owned_amount: pay.owned_amount,
        };
        // SAFETY: the world, actor, exact descriptors and spans remain borrowed until return.
        unsafe {
            (self.0.fill_player_joint_bucket_provider)(
                world.raw(),
                actor.raw(),
                &raw const request,
            )
        }
    }
}

/// A real front strike draws an exact registered plain blank and one whole
/// owned water/lava measure, with the same live player give/drop decision.
#[derive(Clone, Copy)]
pub struct PlayerOwnedRegisteredBucket(&'static abi::NativeInventoryTransferV25);

pub fn require_player_owned_registered_bucket()
-> Result<PlayerOwnedRegisteredBucket, InterfaceUnavailable> {
    // SAFETY: v25 appends the complete owned-fluid registered-payer suffix.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 25) }
        .map(PlayerOwnedRegisteredBucket)
}

pub struct PlayerOwnedRegisteredBucketPayment<'a> {
    pub payer: ItemSnapshotCell<'a>,
    pub slot: u32,
    /// Monitor, Controller and actual item External contact, all unchanged.
    pub guards: &'a [crate::multi_entity_cas::Participant<'a>; 3],
    /// One adjacent owned fluid cell paying exactly one full measure.
    pub cell: &'a crate::multi_entity_cas::Participant<'a>,
    pub fluid: &'a str,
}

impl PlayerOwnedRegisteredBucket {
    /// The Host re-plans the opted-in plain blank, checks the real player
    /// has no carried bucket, and journals the owned measure and result.
    pub fn fill(
        self,
        world: World<'_>,
        actor: crate::entities::Entity<'_>,
        pay: PlayerOwnedRegisteredBucketPayment<'_>,
    ) -> bool {
        if pay.slot >= abi::MAX_CONTAINER_PAGE_SLOTS
            || !matches!(pay.fluid, "minecraft:water" | "minecraft:lava")
        {
            return false;
        }
        let (Some(guards), Some(mut cells)) = (
            crate::multi_entity_cas::encode_participants(pay.guards),
            crate::multi_entity_cas::encode_participants(std::slice::from_ref(pay.cell)),
        ) else {
            return false;
        };
        let (Ok(guards), Some(cell)) = (guards.try_into(), cells.pop()) else {
            return false;
        };
        let request = abi::PlayerOwnedRegisteredBucketEdit {
            payer: pay.payer.capacity_witness(),
            slot: pay.slot,
            guards,
            cell,
            fluid: abi::Str::from(pay.fluid),
        };
        // SAFETY: the world, actor, payer preimage and bounded spans are lent through this call.
        unsafe {
            (self.0.fill_player_owned_registered_bucket)(world.raw(), actor.raw(), &raw const request)
        }
    }
}

/// One front interaction paid by an already selected native or owned network bucket.
#[derive(Clone, Copy)]
pub struct PlayerNetworkBucketProvider(&'static abi::NativeInventoryTransferV22);

pub fn require_player_network_bucket_provider()
-> Result<PlayerNetworkBucketProvider, InterfaceUnavailable> {
    // SAFETY: version 22 includes the complete optional network payer suffix.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 22) }
        .map(PlayerNetworkBucketProvider)
}

pub struct PlayerNetworkBucketProviderPayment<'a> {
    pub provider: LinkedFluidProvider<'a>,
    /// A current sided `LinkedItemEnd::Native`, or `None` if the owned plan debits the bucket.
    pub native: Option<LinkedItemEnd<'a>>,
    /// Monitor, Controller, fluid External and (only for a native payer) item External.
    pub guards: &'a [crate::multi_entity_cas::Participant<'a>],
    /// Changed owned fluid cells and, without a native payer, the one plain bucket debit.
    pub cells: &'a [crate::multi_entity_cas::Participant<'a>],
    pub owned_amount: u32,
}

impl PlayerNetworkBucketProvider {
    /// Fill one result from a whole source measure, including actual inventory overflow.
    ///
    /// The mod chooses the ordered payer; a current carried bucket rejects this path.
    /// The selected native slot or owned changes and the foreign fluid plan settle together.
    pub fn fill(
        self,
        world: World<'_>,
        actor: crate::entities::Entity<'_>,
        pay: PlayerNetworkBucketProviderPayment<'_>,
    ) -> bool {
        let native = if let Some(end) = pay.native {
            let (Some(slot), None) = end.raw() else {
                return false;
            };
            Some(slot)
        } else {
            None
        };
        let has_native = usize::from(native.is_some());
        let required = 3 + has_native;
        if pay.guards.len() != required
            || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS - required - 1 - has_native)
                .contains(&pay.cells.len())
        {
            return false;
        }
        let (Some(guards), Some(cells)) = (
            crate::multi_entity_cas::encode_participants(pay.guards),
            crate::multi_entity_cas::encode_participants(pay.cells),
        ) else {
            return false;
        };
        let request = abi::PlayerNetworkBucketProviderEdit {
            provider: crate::fluid_world::provider_edit(
                pay.provider.target,
                pay.provider.fluid,
                pay.provider.amount,
                pay.provider.insert,
            ),
            native: native.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
            guards: guards.as_ptr(),
            guard_count: guards.len(),
            cells: cells.as_ptr(),
            cell_count: cells.len(),
            owned_amount: pay.owned_amount,
        };
        // SAFETY: the world, actor, optional exact native slot and borrowed arrays stay live.
        unsafe {
            (self.0.fill_player_network_bucket_provider)(
                world.raw(),
                actor.raw(),
                &raw const request,
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct LinkedCatalogueFluidProvider(&'static abi::NativeInventoryTransferV10);

pub fn require_linked_catalogue_fluid_provider()
-> Result<LinkedCatalogueFluidProvider, InterfaceUnavailable> {
    // SAFETY: negotiation validates the complete optional V10 suffix.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 10) }
        .map(LinkedCatalogueFluidProvider)
}

impl LinkedCatalogueFluidProvider {
    /// Only the provider's explicitly opted-in, exact-resource side is visible.
    pub fn supports(self, remote: World<'_>, position: Pos, face: u8) -> bool {
        // SAFETY: this synchronous call borrows the loaded world.
        unsafe { (self.0.supports_linked_fluid_provider)(remote.raw(), position, face) }
    }

    /// Read-only quote. It lends neither tick ownership nor permission to pay.
    pub fn quote(
        self,
        remote: World<'_>,
        provider: LinkedFluidProvider<'_>,
    ) -> crate::fluid_world::LiveFluidQuote {
        use crate::fluid_world::LiveFluidQuote;
        let edit = crate::fluid_world::provider_edit(
            provider.target,
            provider.fluid,
            provider.amount,
            provider.insert,
        );
        // SAFETY: the typed resource and observed provider image outlive the call.
        let quote = unsafe { (self.0.quote_linked_fluid_provider)(remote.raw(), &raw const edit) };
        match quote.status {
            abi::LIVE_FLUID_UNSUPPORTED => LiveFluidQuote::Unsupported,
            abi::LIVE_FLUID_ADMITTED
                if (1..=provider.amount).contains(&quote.amount)
                    && (1..abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS)
                        .contains(&usize::from(quote.provider_cells)) =>
            {
                LiveFluidQuote::Amount {
                    amount: quote.amount,
                    provider_cells: usize::from(quote.provider_cells),
                }
            }
            _ => LiveFluidQuote::Refused,
        }
    }

    /// Re-plan the physical side and commit with the exact carried container,
    /// menu-owner route guards, and any owned digital remainder in one payment.
    pub fn exchange(
        self,
        remote: World<'_>,
        view: CatalogueView<'_>,
        cells: &[crate::multi_entity_cas::Participant<'_>],
        provider: LinkedFluidProvider<'_>,
        amount: u32,
        payer: LinkedFluidContainer<'_>,
    ) -> bool {
        self.exchange_with(remote, view, cells, provider, amount, payer, None)
    }

    #[expect(clippy::too_many_arguments, reason = "one borrowed catalogue payment")]
    fn exchange_with(
        self,
        remote: World<'_>,
        view: CatalogueView<'_>,
        cells: &[crate::multi_entity_cas::Participant<'_>],
        provider: LinkedFluidProvider<'_>,
        amount: u32,
        payer: LinkedFluidContainer<'_>,
        bucket: Option<&abi::NativeInventoryTransferV11>,
    ) -> bool {
        let fill_container = !provider.insert;
        let (source_slot, expected_slot) = match payer {
            LinkedFluidContainer::Cursor if !view.cursor.is_empty() => (-1, abi::Str::EMPTY),
            LinkedFluidContainer::MainSlot(slot, source)
                if !fill_container && slot < 36 && view.cursor.is_empty() && !source.is_empty() =>
            {
                (i32::from(slot), abi::Str::new(source))
            }
            _ => return false,
        };
        let Some(cells) = crate::multi_entity_cas::encode_participants(cells) else {
            return false;
        };
        if provider.amount == 0 || provider.amount > amount {
            return false;
        }
        let payment = abi::LinkedFluidContainerEdit {
            fluid: abi::Str::from(provider.fluid.id.as_str()),
            components: abi::Str::new(&provider.fluid.components),
            amount,
            fill_container,
            source_slot,
            expected_slot,
        };
        let provider = crate::fluid_world::provider_edit(
            provider.target,
            provider.fluid,
            provider.amount,
            provider.insert,
        );
        let exchange = bucket.map_or(self.0.exchange_linked_provider_container, |table| {
            table.exchange_linked_provider_bucket
        });
        // SAFETY: all exact preimages, world and scoped catalogue handles are lent until return.
        unsafe {
            exchange(
                remote.raw(),
                view.player.raw,
                view.menu.0.0,
                view.menu.1,
                abi::Str::new(view.cursor),
                cells.as_ptr(),
                cells.len(),
                &raw const payment,
                &raw const provider,
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct LinkedCatalogueBucketProvider(&'static abi::NativeInventoryTransferV11);

pub fn require_linked_catalogue_bucket_provider()
-> Result<LinkedCatalogueBucketProvider, InterfaceUnavailable> {
    // SAFETY: negotiation validates the complete optional V11 suffix.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 11) }
        .map(LinkedCatalogueBucketProvider)
}

impl LinkedCatalogueBucketProvider {
    /// Pay one ordinary water or lava bucket through a genuine linked catalogue gesture.
    /// The opted-in physical side must supply/receive a positive part of the whole 1000 mB;
    /// any remainder must be covered by exact owned digital edits. No network or hand payment.
    /// The cursor may fill or drain; an authenticated main slot may only drain.
    pub fn exchange(
        self,
        remote: World<'_>,
        view: CatalogueView<'_>,
        cells: &[crate::multi_entity_cas::Participant<'_>],
        provider: LinkedFluidProvider<'_>,
        payer: LinkedFluidContainer<'_>,
    ) -> bool {
        if !provider.fluid.components.is_empty()
            || !matches!(
                provider.fluid.id.as_str(),
                "minecraft:water" | "minecraft:lava"
            )
        {
            return false;
        }
        LinkedCatalogueFluidProvider(&self.0.base).exchange_with(
            remote,
            view,
            cells,
            provider,
            1000,
            payer,
            Some(self.0),
        )
    }
}

#[derive(Clone, Copy)]
pub struct LinkedNetworkCatalogueBucket(&'static abi::NativeInventoryTransferV9);

pub fn require_linked_network_catalogue_bucket()
-> Result<LinkedNetworkCatalogueBucket, InterfaceUnavailable> {
    // SAFETY: the interface negotiation validates the complete V9 suffix.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 9) }
        .map(LinkedNetworkCatalogueBucket)
}

impl LinkedNetworkCatalogueBucket {
    /// The current typed gesture pays a network-provided plain bucket and its
    /// whole fluid measure in the same owned remote cells. The Survival player
    /// must have an empty cursor and no eligible carried bucket. Quick move
    /// requires a free main-inventory slot. No ground drop is admitted.
    pub fn fill(
        self,
        remote: World<'_>,
        view: CatalogueView<'_>,
        cells: &[crate::multi_entity_cas::Participant<'_>],
        fluid: &str,
        quick: bool,
    ) -> bool {
        if !view.cursor.is_empty()
            || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cells.len())
        {
            return false;
        }
        let cells = cells
            .iter()
            .map(crate::multi_entity_cas::Participant::raw)
            .collect::<Vec<_>>();
        // SAFETY: the remote world, exact view and cell descriptors remain borrowed.
        unsafe {
            (self.0.fill_linked_network_catalogue_bucket)(
                remote.raw(),
                view.player.raw,
                view.menu.0.0,
                view.menu.1,
                abi::Str::EMPTY,
                cells.as_ptr(),
                cells.len(),
                abi::Str::from(fluid),
                quick,
            )
        }
    }
}

pub fn require_player_bucket() -> Result<PlayerBucketTransfer, InterfaceUnavailable> {
    // SAFETY: require the complete table with the non-menu bucket operation.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 5) }.map(PlayerBucketTransfer)
}

pub struct PlayerBucket<'a> {
    /// When present, this must describe a plain bucket in a native sided slot.
    pub source: Option<LinkedItemEnd<'a>>,
    pub cells: &'a [crate::multi_entity_cas::Participant<'a>],
    pub fluid: &'a str,
    /// Pay the player's first main-inventory or offhand bucket instead.
    /// False requires no carried bucket. With no native slot, pay from the cells.
    pub carried: bool,
}

impl PlayerBucketTransfer {
    /// During the owning mod's world tick, compare exact owned cells and fill
    /// one bucket. The result is inserted after the debit, or dropped once at
    /// the real player if it does not fit. A native slot also needs the mod's
    /// unchanged adjacent bridge among the cells. No menu or cursor is used.
    pub fn fill(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        payment: PlayerBucket<'_>,
    ) -> bool {
        let PlayerBucket {
            source,
            cells,
            fluid,
            carried,
        } = payment;
        let native = match source {
            None => None,
            Some(source) if !carried && cells.len() >= 2 => {
                let (Some(native), None) = source.raw() else {
                    return false;
                };
                Some(native)
            }
            Some(_) => return false,
        };
        let Some(cells) = crate::multi_entity_cas::encode_participants(cells) else {
            return false;
        };
        // SAFETY: the handles, descriptors and borrowed bytes are valid through return.
        unsafe {
            (self.0.fill_player_bucket)(
                world.raw(),
                player.raw(),
                native.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                cells.as_ptr(),
                cells.len(),
                abi::Str::from(fluid),
                carried,
            )
        }
    }
}

/// An exact carried-source deposit into a loaded same-save storage endpoint.
#[derive(Clone, Copy)]
pub struct CarriedInventoryTransfer(&'static abi::NativeInventoryTransferV3);

pub fn require_carried_inventory_transfer() -> Result<CarriedInventoryTransfer, InterfaceUnavailable>
{
    // SAFETY: require the complete appended v3 table.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 3) }
        .map(CarriedInventoryTransfer)
}

impl CarriedInventoryTransfer {
    /// Move the accepted exact stack into one sided native slot or checked
    /// content cell. The source is the physical slot and its complete current
    /// stack, not just the moved count. Main slots 0 through 35 and offhand 40
    /// are supported. The caller owns access checks and opaque cell accounting.
    pub fn deposit(
        self,
        world: World<'_>,
        player: &crate::Player<'_>,
        storage: LinkedItemEnd<'_>,
        moved: &[u8],
        source: (u8, &[u8]),
    ) -> bool {
        let (native, cell) = storage.raw();
        // SAFETY: every handle and stack image is borrowed for this call.
        unsafe {
            (self.0.deposit_carried)(
                world.raw(),
                player.raw,
                native.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                cell.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                abi::Str::new(moved),
                source.0,
                abi::Str::new(source.1),
            )
        }
    }
}

impl NativeInventoryTransfer {
    /// Debit an exact main inventory slot and optionally update another held device.
    pub fn deposit(
        self,
        world: World<'_>,
        player: &crate::Player<'_>,
        credit: NativeSlotCredit<'_>,
        source: (u32, &[u8]),
        device: Option<crate::player_transactions::SlotEdit<'_>>,
    ) -> bool {
        let credit = credit.raw();
        let device = device.map(|edit| edit.raw());
        // SAFETY: all handles, descriptors and stack bytes are live through the call.
        unsafe {
            (self.0.deposit)(
                world.raw(),
                player.raw,
                &raw const credit,
                source.0,
                abi::Str::new(source.1),
                device.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }

    /// Deliver an exact native slot debit, preserving the cursor and journaling overflow.
    pub fn withdraw(
        self,
        world: World<'_>,
        player: &crate::Player<'_>,
        debit: NativeSlotDebit<'_>,
        device: Option<crate::player_transactions::SlotEdit<'_>>,
    ) -> bool {
        let debit = debit.raw();
        let device = device.map(|edit| edit.raw());
        // SAFETY: all handles, descriptors and stack bytes are live through the call.
        unsafe {
            (self.0.withdraw)(
                world.raw(),
                player.raw,
                &raw const debit,
                device.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }
}

impl NativeContainerWithdraw {
    /// Commit a sided source debit with cursor credit or player inventory and overflow.
    /// Pass the complete clicked cursor image, including empty bytes for an empty cursor.
    pub fn withdraw(
        self,
        world: World<'_>,
        player: &crate::Player<'_>,
        menu: (crate::inventory_menu::MenuKind, u64),
        debit: NativeSlotDebit<'_>,
        expected_cursor: &[u8],
        into_inventory: bool,
    ) -> bool {
        let debit = debit.raw();
        // SAFETY: the world, player, debit and stack bytes are borrowed for the call.
        unsafe {
            (self.0.withdraw)(
                world.raw(),
                player.raw,
                menu.0.0,
                menu.1,
                &raw const debit,
                abi::Str::new(expected_cursor),
                into_inventory,
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct NativeContainerCellWithdraw(&'static abi::NativeContainerWithdrawV3);

pub fn require_native_container_cell_withdraw()
-> Result<NativeContainerCellWithdraw, InterfaceUnavailable> {
    // SAFETY: this is the published complete v3 table.
    unsafe { crate::require_interface(abi::NATIVE_CONTAINER_WITHDRAW, 3) }
        .map(NativeContainerCellWithdraw)
}

impl NativeContainerCellWithdraw {
    /// Debit one matching block item and replace a reachable air or liquid cell.
    pub fn to_cell(
        self,
        world: World<'_>,
        player: &crate::Player<'_>,
        debit: NativeSlotDebit<'_>,
        destination: (Pos, u32, u32),
    ) -> bool {
        let debit = debit.raw();
        // SAFETY: the world, player, descriptor and stack bytes are borrowed for the call.
        unsafe {
            (self.0.withdraw_to_cell)(
                world.raw(),
                player.raw,
                &raw const debit,
                destination.0,
                destination.1,
                destination.2,
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct NativeContainerDeliveries(&'static abi::NativeContainerWithdrawV4);

pub fn require_native_container_deliveries()
-> Result<NativeContainerDeliveries, InterfaceUnavailable> {
    // SAFETY: this is the published complete v4 table.
    unsafe { crate::require_interface(abi::NATIVE_CONTAINER_WITHDRAW, 4) }
        .map(NativeContainerDeliveries)
}

impl NativeContainerDeliveries {
    /// Deliver an exact native slot debit to a player, including across loaded dimensions of the same save.
    pub fn to_inventory(
        self,
        source: World<'_>,
        player: &crate::Player<'_>,
        debit: NativeSlotDebit<'_>,
    ) -> bool {
        let debit = debit.raw();
        // SAFETY: the source world, player, and debit preimage are borrowed during the call.
        unsafe { (self.0.withdraw_to_remote_inventory)(source.raw(), player.raw, &raw const debit) }
    }

    /// Place a matching native block and initialize its default block entity when replayable.
    pub fn place(
        self,
        world: World<'_>,
        player: &crate::Player<'_>,
        debit: NativeSlotDebit<'_>,
        destination: (Pos, u32, u32),
    ) -> bool {
        let debit = debit.raw();
        // SAFETY: the world, player, and debit preimage are borrowed during the call.
        unsafe {
            (self.0.place_from_container)(
                world.raw(),
                player.raw,
                &raw const debit,
                destination.0,
                destination.1,
                destination.2,
            )
        }
    }
}

/// One exact input into a previously observed native slot. No extraction or arbitrary after-image.
pub struct BatchCredit<'a> {
    pub slot: u32,
    pub expected: &'a [u8],
    pub offered: &'a [u8],
}

#[derive(Clone, Copy)]
pub struct MixedItemBatch(&'static abi::MixedItemBatchV1);

pub fn require_mixed_item_batch() -> Result<MixedItemBatch, InterfaceUnavailable> {
    // SAFETY: this is the published complete credits-only version 1 table.
    unsafe { crate::require_interface::<abi::MixedItemBatchV1>(abi::MIXED_ITEM_BATCH, 1) }
        .map(MixedItemBatch)
}

/// Require full-vector credits across the two physical halves of one native chest.
pub fn require_paired_mixed_item_batch() -> Result<MixedItemBatch, InterfaceUnavailable> {
    // SAFETY: v2 preserves the v1 table layout and extends receiver admission.
    unsafe { crate::require_interface::<abi::MixedItemBatchV2>(abi::MIXED_ITEM_BATCH, 2) }
        .map(MixedItemBatch)
}

impl MixedItemBatch {
    /// One loaded ordinary Barrel or Chest/Trapped Chest, through its real face.
    /// A reciprocal 54-slot chest requires the v2 table and uses right-before-left order.
    /// At least one exact content participant must touch that face. The existing single-slot
    /// API is unchanged, including when this optional interface is unavailable.
    #[allow(clippy::too_many_arguments)]
    pub fn credit(
        self,
        world: World<'_>,
        position: Pos,
        face: u8,
        state: u32,
        require_empty: bool,
        credits: &[BatchCredit<'_>],
        participants: &[crate::multi_entity_cas::Participant<'_>],
    ) -> bool {
        let offered: Vec<_> = credits
            .iter()
            .map(|credit| abi::MixedItemCredit {
                slot: credit.slot,
                expected: abi::Str::new(credit.expected),
                offered: abi::Str::new(credit.offered),
            })
            .collect();
        let cells: Vec<_> = participants
            .iter()
            .map(crate::multi_entity_cas::Participant::raw)
            .collect();
        // SAFETY: both arrays and every referenced byte slice remain borrowed for this call.
        unsafe {
            (self.0.compare)(
                world.raw(),
                position,
                face,
                state,
                require_empty,
                offered.as_ptr(),
                offered.len(),
                cells.as_ptr(),
                cells.len(),
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct MixedItemTransfer(abi::MixedItemCompare);

pub fn require_mixed_item_transfer() -> Result<MixedItemTransfer, InterfaceUnavailable> {
    // SAFETY: this is the published complete v1 table.
    unsafe { crate::require_interface::<abi::MixedItemTransferV1>(abi::MIXED_ITEM_TRANSFER, 1) }
        .map(|table| MixedItemTransfer(table.compare))
}

/// Require the v2 transfer contract, which also supports loaded hoppers and
/// furnace-family inventories.
pub fn require_ticking_mixed_item_transfer() -> Result<MixedItemTransfer, InterfaceUnavailable> {
    // SAFETY: version 2 extends admission and preserves the complete v1 layout.
    unsafe { crate::require_interface::<abi::MixedItemTransferV2>(abi::MIXED_ITEM_TRANSFER, 2) }
        .map(|table| MixedItemTransfer(table.compare))
}

/// Require the v3 transfer contract for exact Crafter slots as well as v2 inventories.
pub fn require_crafter_mixed_item_transfer() -> Result<MixedItemTransfer, InterfaceUnavailable> {
    // SAFETY: version 3 preserves the complete v2 layout.
    unsafe { crate::require_interface::<abi::MixedItemTransferV3>(abi::MIXED_ITEM_TRANSFER, 3) }
        .map(|table| MixedItemTransfer(table.compare))
}

/// Optional live native vehicle alternative for mods with adjacent automation.
#[derive(Clone, Copy)]
pub struct AdjacentItemTransfer(&'static abi::MixedItemTransferV4);

pub struct AdjacentInventory<'a> {
    api: AdjacentItemTransfer,
    world: World<'a>,
    position: Pos,
    face: u8,
    selected: abi::AdjacentItemInventory,
    stacks: Vec<(u32, Vec<u8>)>,
}

pub fn require_adjacent_item_transfer() -> Result<AdjacentItemTransfer, InterfaceUnavailable> {
    // SAFETY: this requests the complete published v4 table.
    unsafe { crate::require_interface(abi::MIXED_ITEM_TRANSFER, 4) }.map(AdjacentItemTransfer)
}

impl AdjacentItemTransfer {
    /// Find a native automation vehicle in the cell when there is no block handler on this face.
    pub fn at(self, world: World<'_>, position: Pos, face: u8) -> Option<AdjacentInventory<'_>> {
        let mut selected = abi::AdjacentItemInventory::default();
        let mut stacks = Vec::<(u32, Vec<u8>)>::new();
        let out = abi::Sink {
            ctx: (&raw mut stacks).cast(),
            put: collect_page,
        };
        // SAFETY: the live world, output descriptor and sink are borrowed until return.
        unsafe { (self.0.adjacent)(world.raw(), position, face, &raw mut selected, out) }.then_some(
            AdjacentInventory {
                api: self,
                world,
                position,
                face,
                selected,
                stacks,
            },
        )
    }
}

impl AdjacentInventory<'_> {
    pub fn slots(&self) -> u32 {
        self.selected.slots
    }

    pub fn stack(&self, slot: u32) -> Option<&[u8]> {
        self.stacks
            .iter()
            .find_map(|(index, bytes)| (*index == slot).then_some(bytes.as_slice()))
    }

    pub fn accepts(&self, slot: u32, offered: &[u8]) -> u32 {
        // SAFETY: the world, selection and offered stack are borrowed for this call.
        unsafe {
            (self.api.0.adjacent_accepts)(
                self.world.raw(),
                self.position,
                &raw const self.selected,
                slot,
                abi::Str::new(offered),
            )
        }
    }

    /// At least one content participant must still be the neighbour on the selected face.
    pub fn compare(
        &self,
        slot: u32,
        expected: &[u8],
        moved: &[u8],
        insert: bool,
        participants: &[crate::multi_entity_cas::Participant<'_>],
    ) -> bool {
        let raw: Vec<_> = participants
            .iter()
            .map(crate::multi_entity_cas::Participant::raw)
            .collect();
        // SAFETY: all descriptors and bytes are borrowed synchronously, and the world stays live.
        unsafe {
            (self.api.0.compare_adjacent)(
                self.world.raw(),
                self.position,
                self.face,
                &raw const self.selected,
                slot,
                abi::Str::new(expected),
                abi::Str::new(moved),
                insert,
                raw.as_ptr(),
                raw.len(),
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct AdjacentArchiveTransfer(&'static abi::MixedItemTransferV5);

pub fn require_adjacent_archive_transfer() -> Result<AdjacentArchiveTransfer, InterfaceUnavailable>
{
    // SAFETY: request the complete table with the archive-backed vehicle operation.
    unsafe { crate::require_interface(abi::MIXED_ITEM_TRANSFER, 5) }.map(AdjacentArchiveTransfer)
}

impl AdjacentArchiveTransfer {
    /// In the owning mod's tick, settle the chosen exact vehicle slot and the
    /// mod's existing archive. At least one unchanged loaded cell must still
    /// be adjacent on the selected face. The archive accounts for the moved
    /// stack: `insert` credits the vehicle; otherwise the vehicle is debited.
    #[allow(clippy::too_many_arguments)]
    pub fn compare(
        self,
        vehicle: &AdjacentInventory<'_>,
        slot: u32,
        expected: &[u8],
        moved: &[u8],
        insert: bool,
        participants: &[crate::multi_entity_cas::Participant<'_>],
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        let Some(cells) = crate::multi_entity_cas::encode_participants(participants) else {
            return false;
        };
        let Some(preimage) = archive.expected else {
            return false;
        };
        let raw_archive = abi::OutputArchiveEdit {
            key: archive.key.0,
            expected_present: true,
            expected: abi::Str::new(preimage),
            replacement: abi::Str::new(archive.replacement),
        };
        // SAFETY: the selection, world, descriptors and their bytes are borrowed until return.
        unsafe {
            (self.0.compare_adjacent_archive)(
                vehicle.world.raw(),
                vehicle.position,
                vehicle.face,
                &raw const vehicle.selected,
                slot,
                abi::Str::new(expected),
                abi::Str::new(moved),
                insert,
                cells.as_ptr(),
                cells.len(),
                &raw const raw_archive,
            )
        }
    }
}

/// Settle a fully discarded offer from an exactly observed adjacent vehicle.
#[derive(Clone, Copy)]
pub struct AdjacentArchiveDebit(&'static abi::MixedItemTransferV6);

pub fn require_adjacent_archive_debit() -> Result<AdjacentArchiveDebit, InterfaceUnavailable> {
    // SAFETY: request the complete table for the read-witness debit suffix.
    unsafe { crate::require_interface(abi::MIXED_ITEM_TRANSFER, 6) }.map(AdjacentArchiveDebit)
}

impl AdjacentArchiveDebit {
    /// The vehicle, exact slot, adjacent owned members and existing saved bank
    /// must all still match. Only the vehicle is debited, never the archive.
    pub fn compare(
        self,
        vehicle: &AdjacentInventory<'_>,
        slot: u32,
        expected: &[u8],
        moved: &[u8],
        participants: &[crate::multi_entity_cas::Participant<'_>],
        archive: ArchiveWitness<'_>,
    ) -> bool {
        let Some(cells) = crate::multi_entity_cas::encode_participants(participants) else {
            return false;
        };
        let raw_archive = abi::GuardedArchiveWitness {
            key: archive.key.0,
            expected: abi::Str::new(archive.expected),
        };
        // SAFETY: the world, selected vehicle, cells and their byte slices are borrowed.
        unsafe {
            (self.0.compare_adjacent_archive_debit)(
                vehicle.world.raw(),
                vehicle.position,
                vehicle.face,
                &raw const vehicle.selected,
                slot,
                abi::Str::new(expected),
                abi::Str::new(moved),
                cells.as_ptr(),
                cells.len(),
                &raw const raw_archive,
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct GuardedArchiveTransfer(&'static abi::GuardedArchiveTransferV1);

pub fn require_guarded_archive_transfer() -> Result<GuardedArchiveTransfer, InterfaceUnavailable> {
    // SAFETY: this is the complete published v1 table.
    unsafe { crate::require_interface(abi::GUARDED_ARCHIVE_TRANSFER, 1) }
        .map(GuardedArchiveTransfer)
}

impl GuardedArchiveTransfer {
    /// Journal the native slot and archive together. The placed carrier must
    /// still match its full snapshot and stays unchanged. The archive edit
    /// accounts for the exact moved stack. Set `insert` to credit the native
    /// slot or clear it to debit the slot. Returns true only on commit.
    #[allow(clippy::too_many_arguments)]
    pub fn compare_at(
        self,
        world: World<'_>,
        position: Pos,
        face: u8,
        slot: u32,
        state: u32,
        expected: &[u8],
        moved: &[u8],
        insert: bool,
        carrier: (Pos, &crate::content::EntitySnapshot),
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        self.compare_carrier_at(
            world, position, face, slot, state, expected, moved, insert, carrier, None, archive,
        )
    }

    /// Settle an ordinary native transfer with either a V1 single guard, or
    /// both unchanged physical halves of the registered, linked chest guarding
    /// the existing archive. Older Hosts refuse the paired path without touching
    /// any participant. Neither branch credits a second inventory or rolls loot.
    #[allow(clippy::too_many_arguments)]
    pub fn compare_carrier_at(
        self,
        world: World<'_>,
        position: Pos,
        face: u8,
        slot: u32,
        state: u32,
        expected: &[u8],
        moved: &[u8],
        insert: bool,
        carrier: (Pos, &crate::content::EntitySnapshot),
        partner: Option<(Pos, &crate::content::EntitySnapshot)>,
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        let native = abi::LinkedItemSlot {
            position,
            state,
            face,
            slot,
            expected: abi::Str::new(expected),
        };
        let guard =
            |(position, snapshot): (Pos, &crate::content::EntitySnapshot)| abi::OutputCellGuard {
                position,
                state: snapshot.state,
                incarnation: snapshot.incarnation,
                expected: abi::Str::new(&snapshot.nbt),
            };
        let archive = crate::block_output::raw_archive(archive);
        let first = guard(carrier);
        if let Some(partner) = partner {
            // SAFETY: request the complete V2 table; absence has no V1 fallback.
            let Ok(api) = (unsafe {
                crate::require_interface::<abi::GuardedArchiveTransferV2>(
                    abi::GUARDED_ARCHIVE_TRANSFER,
                    2,
                )
            }) else {
                return false;
            };
            let second = guard(partner);
            // SAFETY: the native slot, both cells and archive borrow live snapshots through this call.
            return unsafe {
                (api.compare_pair)(
                    world.raw(),
                    &raw const native,
                    abi::Str::new(moved),
                    insert,
                    &raw const first,
                    &raw const second,
                    &raw const archive,
                )
            };
        }
        // SAFETY: the three descriptors, their byte slices and the world live through this call.
        unsafe {
            (self.0.compare)(
                world.raw(),
                &raw const native,
                abi::Str::new(moved),
                insert,
                &raw const first,
                &raw const archive,
            )
        }
    }
}

/// Opt into exact native debits guarded by otherwise unchanged content cells.
/// Use only when the caller deliberately consumes the offered stack. Insertion rejects.
pub fn require_guarded_item_debit() -> Result<MixedItemTransfer, InterfaceUnavailable> {
    // SAFETY: this is the complete v1 table.
    unsafe { crate::require_interface::<abi::GuardedItemDebitV1>(abi::GUARDED_ITEM_DEBIT, 1) }
        .map(|table| MixedItemTransfer(table.compare))
}

pub struct ArchiveWitness<'a> {
    pub key: crate::saved_data::Key,
    pub expected: &'a [u8],
}

/// A deliberately consumed native offer with a read-only canonical archive witness.
#[derive(Clone, Copy)]
pub struct GuardedArchiveDebit(&'static abi::GuardedItemDebitV2);

pub fn require_guarded_archive_debit() -> Result<GuardedArchiveDebit, InterfaceUnavailable> {
    // SAFETY: this is the complete v2 suffix of the stable native debit table.
    unsafe { crate::require_interface(abi::GUARDED_ITEM_DEBIT, 2) }.map(GuardedArchiveDebit)
}

impl GuardedArchiveDebit {
    /// Debit only this exact native slot, with the member cells and present
    /// owner archive unchanged. The caller has already admitted disposal.
    #[allow(clippy::too_many_arguments)]
    pub fn compare_at(
        self,
        world: World<'_>,
        position: Pos,
        face: u8,
        slot: u32,
        expected_state: u32,
        expected: &[u8],
        removed: &[u8],
        members: &[crate::multi_entity_cas::Participant<'_>],
        archive: ArchiveWitness<'_>,
    ) -> bool {
        if !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&members.len())
            || removed.is_empty()
            || archive.expected.is_empty()
            || members
                .iter()
                .any(|cell| cell.replacement != cell.expected.nbt)
        {
            return false;
        }
        let native = abi::LinkedItemSlot {
            position,
            state: expected_state,
            face,
            slot,
            expected: abi::Str::new(expected),
        };
        let archive = abi::GuardedArchiveWitness {
            key: archive.key.0,
            expected: abi::Str::new(archive.expected),
        };
        let cells: Vec<_> = members
            .iter()
            .map(|member| abi::ContentEntityEdit {
                position: member.position,
                state: member.expected.state,
                incarnation: member.expected.incarnation,
                expected: abi::Str::new(&member.expected.nbt),
                replacement: abi::Str::new(member.replacement),
            })
            .collect();
        // SAFETY: the slot and read-only participant descriptors borrow exact images for this call.
        unsafe {
            (self.0.compare_archive)(
                world.raw(),
                &raw const native,
                abi::Str::new(removed),
                cells.as_ptr(),
                cells.len(),
                &raw const archive,
            )
        }
    }
}

impl MixedItemTransfer {
    /// Settle the exact requested physical slot delta together with all opaque
    /// digital participants. The caller accounts for the moved stack in their
    /// replacement images. Re-read and retry if the operation rejects.
    #[allow(clippy::too_many_arguments)]
    pub fn compare(
        self,
        container: &Container<'_>,
        slot: u32,
        expected_state: u32,
        expected: &[u8],
        moved: &[u8],
        insert: bool,
        participants: &[crate::multi_entity_cas::Participant<'_>],
    ) -> bool {
        self.compare_at(
            container.world,
            container.position,
            container.face,
            slot,
            expected_state,
            expected,
            moved,
            insert,
            participants,
        )
    }

    /// Coordinate-based variant: avoids discovering a live handler before
    /// the transaction validates the loaded native endpoint.
    #[allow(clippy::too_many_arguments)]
    pub fn compare_at(
        self,
        world: World<'_>,
        position: Pos,
        face: u8,
        slot: u32,
        expected_state: u32,
        expected: &[u8],
        moved: &[u8],
        insert: bool,
        participants: &[crate::multi_entity_cas::Participant<'_>],
    ) -> bool {
        if moved.is_empty()
            || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&participants.len())
        {
            return false;
        }
        let edits: Vec<_> = participants
            .iter()
            .map(|participant| abi::ContentEntityEdit {
                position: participant.position,
                state: participant.expected.state,
                incarnation: participant.expected.incarnation,
                expected: abi::Str::new(&participant.expected.nbt),
                replacement: abi::Str::new(participant.replacement),
            })
            .collect();
        // SAFETY: the world, descriptors and their images are borrowed for this call.
        unsafe {
            (self.0)(
                world.raw(),
                position,
                face,
                slot,
                expected_state,
                abi::Str::new(expected),
                abi::Str::new(moved),
                insert,
                edits.as_ptr(),
                edits.len(),
            )
        }
    }
}

/// Exact native block inventory debit coupled to a durable mod mob state change.
#[derive(Clone, Copy)]
pub struct MobExtract(&'static abi::ContainerMobExtractV1);

/// Exact entity inventory debit coupled to durable mod mob state.
#[derive(Clone, Copy)]
pub struct EntityMobExtract(&'static abi::EntityContainerMobExtractV1);

pub fn require_entity_mob_extract() -> Result<EntityMobExtract, InterfaceUnavailable> {
    // SAFETY: this is the complete published v1 table.
    unsafe { crate::require_interface(abi::ENTITY_CONTAINER_MOB_EXTRACT, 1) }.map(EntityMobExtract)
}

impl EntityMobExtract {
    /// Zero for an unavailable or unsupported inventory.
    pub fn slots(self, source: crate::entities::Entity<'_>) -> u32 {
        // SAFETY: the entity is borrowed for the call.
        unsafe { (self.0.slots)(source.raw()) }
    }

    pub fn stack(self, source: crate::entities::Entity<'_>, slot: u32) -> Option<Vec<u8>> {
        // SAFETY: the entity and output sink are borrowed for the call.
        collect(|out| unsafe { (self.0.stack)(source.raw(), slot, out) })
    }

    /// Debit only if the complete source stack and destination state still match.
    #[allow(clippy::too_many_arguments)]
    pub fn extract(
        self,
        mob: crate::entities::Entity<'_>,
        source: crate::entities::Entity<'_>,
        slot: u32,
        stack: &[u8],
        amount: u32,
        before: &[u8],
        after: &[u8],
    ) -> bool {
        // SAFETY: both entities and all byte slices are borrowed for this call.
        unsafe {
            (self.0.extract)(
                mob.raw(),
                source.raw(),
                slot,
                abi::Str::new(stack),
                amount,
                abi::Str::new(before),
                abi::Str::new(after),
            )
        }
    }
}

pub fn require_mob_extract() -> Result<MobExtract, InterfaceUnavailable> {
    // SAFETY: this is the complete published v1 table.
    unsafe { crate::require_interface(abi::CONTAINER_MOB_EXTRACT, 1) }.map(MobExtract)
}

impl MobExtract {
    /// The caller owns the opaque destination state and must account for the
    /// exact number of items removed, including their components.
    #[allow(clippy::too_many_arguments)]
    pub fn extract(
        self,
        mob: crate::entities::Entity<'_>,
        position: Pos,
        face: u8,
        slot: u32,
        stack: &[u8],
        amount: u32,
        before: &[u8],
        after: &[u8],
    ) -> bool {
        // SAFETY: the entity and all byte slices are borrowed for this call.
        unsafe {
            (self.0.extract)(
                mob.raw(),
                position,
                face,
                slot,
                abi::Str::new(stack),
                amount,
                abi::Str::new(before),
                abi::Str::new(after),
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct MobInsert(&'static abi::ContainerMobExtractV1Insert);

pub fn require_mob_insert() -> Result<MobInsert, InterfaceUnavailable> {
    // SAFETY: the checked table includes the complete optional extension.
    unsafe { crate::require_interface(abi::CONTAINER_MOB_EXTRACT, 1) }.map(MobInsert)
}

impl MobInsert {
    /// Journal a native container slot insertion with the exact mod mob state change.
    /// The caller accounts for the complete offered stack in the replacement mob state.
    #[allow(clippy::too_many_arguments)]
    pub fn insert(
        self,
        mob: crate::entities::Entity<'_>,
        position: Pos,
        face: u8,
        slot: u32,
        expected_stack: Option<&[u8]>,
        offered: &[u8],
        before: &[u8],
        after: &[u8],
    ) -> bool {
        // SAFETY: the entity and byte slices are borrowed for the synchronous call.
        unsafe {
            (self.0.insert)(
                mob.raw(),
                position,
                face,
                slot,
                abi::Str::new(expected_stack.unwrap_or_default()),
                abi::Str::new(offered),
                abi::Str::new(before),
                abi::Str::new(after),
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct MobPlannedInsert(&'static abi::ContainerMobExtractV1Planned);

pub fn require_mob_planned_insert() -> Result<MobPlannedInsert, InterfaceUnavailable> {
    // SAFETY: the checked table includes both appended planned receiver callbacks.
    unsafe { crate::require_interface(abi::CONTAINER_MOB_EXTRACT, 1) }.map(MobPlannedInsert)
}

impl MobPlannedInsert {
    /// A loaded block exposes a pure insertion plan owned by another mod.
    /// This does not run the receiver or guarantee that it accepts an item.
    pub fn receiver(self, mob: crate::entities::Entity<'_>, position: Pos, face: u8) -> bool {
        // SAFETY: the borrowed mob is live for this synchronous query.
        unsafe { (self.0.planned_receiver)(mob.raw(), position, face) }
    }

    /// Journal one exact item and the caller's opaque mob state together with
    /// a custom receiver's pure replacement block-entity image.
    pub fn insert(
        self,
        mob: crate::entities::Entity<'_>,
        position: Pos,
        face: u8,
        offered: &[u8],
        before: &[u8],
        after: &[u8],
    ) -> bool {
        // SAFETY: entity and slices are borrowed for this synchronous call.
        unsafe {
            (self.0.insert_planned)(
                mob.raw(),
                position,
                face,
                abi::Str::new(offered),
                abi::Str::new(before),
                abi::Str::new(after),
            )
        }
    }
}

/// Opt-in durable extraction into a registered saved-data stack key.
#[derive(Clone, Copy)]
pub struct JournaledExtract(&'static abi::JournaledContainerExtractV1);

/// The complete source image and the selected logical output slot.
pub struct ExtractPlan<'a> {
    pub state: u32,
    pub face: u8,
    pub slot: u32,
    pub entity: &'a [u8],
}

/// Complete replacement entity NBT and exactly one saved item.
pub struct ExtractedItem {
    pub entity: Vec<u8>,
    pub stack: Vec<u8>,
}

#[derive(Clone, Copy)]
pub struct ContainerItemPlans(&'static abi::ContainerItemPlansV1);

pub fn require_item_plans() -> Result<ContainerItemPlans, InterfaceUnavailable> {
    // SAFETY: this is the complete published v1 table.
    unsafe { crate::require_interface(abi::CONTAINER_ITEM_PLANS, 1) }.map(ContainerItemPlans)
}

impl ContainerItemPlans {
    /// Returns the complete replacement if the entire offered stack is accepted.
    pub fn insert(
        self,
        container: &Container<'_>,
        expected: &crate::content::EntitySnapshot,
        stack: &[u8],
    ) -> Option<Vec<u8>> {
        let mut result = Vec::new();
        // SAFETY: descriptors and sink are borrowed synchronously.
        unsafe {
            (self.0.insert)(
                container.world.raw(),
                container.position,
                container.face,
                expected.state,
                abi::Str::new(&expected.nbt),
                abi::Str::new(stack),
                crate::content::sink(&mut result),
            )
        }
        .then_some(result)
    }

    /// Returns the complete replacement and the actual extracted stack, at most amount.
    pub fn extract(
        self,
        container: &Container<'_>,
        expected: &crate::content::EntitySnapshot,
        slot: u32,
        amount: u8,
    ) -> Option<ExtractedItem> {
        let mut fields: [Option<Vec<u8>>; 2] = [None, None];
        // SAFETY: descriptors and sink are borrowed synchronously.
        if !unsafe {
            (self.0.extract)(
                container.world.raw(),
                container.position,
                container.face,
                expected.state,
                slot,
                amount,
                abi::Str::new(&expected.nbt),
                abi::Sink {
                    ctx: (&raw mut fields).cast(),
                    put: collect_planned_extract,
                },
            )
        } {
            return None;
        }
        let [entity, stack] = fields;
        Some(ExtractedItem {
            entity: entity?,
            stack: stack?,
        })
    }
}

unsafe extern "C" fn collect_planned_extract(ctx: *mut std::ffi::c_void, key: u64, raw: abi::Str) {
    // SAFETY: the sink context and bytes live until the synchronous call returns.
    let fields = unsafe { &mut *ctx.cast::<[Option<Vec<u8>>; 2]>() };
    if let Some(field) = fields.get_mut(key as usize) {
        *field = Some(unsafe { raw.bytes() }.to_vec());
    }
}

#[derive(Clone, Copy)]
pub struct SnapshotItemPlans(&'static abi::ContainerItemPlansV2);

/// Pure read/quotes for a different opted-in provider in a loaded dimension of
/// this save. In addition to serial content callbacks, an exact registered
/// native Hopper dispatch can view a remote snapshot and quote its offered
/// singleton in the callback's direction. Preflight never pays a slot.
/// No provider live callback is entered outside its own world tick.
pub fn require_snapshot_item_plans() -> Result<SnapshotItemPlans, InterfaceUnavailable> {
    // SAFETY: v2 appends all snapshot operations to the stable v1 table.
    unsafe { crate::require_interface(abi::CONTAINER_ITEM_PLANS, 2) }.map(SnapshotItemPlans)
}

/// A physically sided registered provider and an exact live saved preimage.
#[derive(Clone, Copy)]
pub struct ItemSnapshotCell<'a> {
    pub world: World<'a>,
    pub position: Pos,
    pub face: u8,
    pub before: &'a crate::content::EntitySnapshot,
}

/// One real empty-cursor result paid by a registered sided bucket provider.
#[derive(Clone, Copy)]
pub struct LinkedRegisteredBucket(&'static abi::NativeInventoryTransferV14);

pub fn require_linked_registered_bucket() -> Result<LinkedRegisteredBucket, InterfaceUnavailable> {
    // SAFETY: v14 appends the exact registered payer action after the v13 prefix.
    unsafe { crate::require_interface(abi::NATIVE_INVENTORY_TRANSFER, 14) }
        .map(LinkedRegisteredBucket)
}

pub struct LinkedRegisteredBucketPayment<'a> {
    pub local_guards: &'a [crate::multi_entity_cas::Participant<'a>],
    pub remote_cells: &'a [crate::multi_entity_cas::Participant<'a>],
    pub provider: ItemSnapshotCell<'a>,
    pub slot: u32,
    pub fluid: &'a str,
    pub quick_move: bool,
}

impl LinkedRegisteredBucket {
    /// Consume one native plain bucket and one whole water/lava measure.
    ///
    /// Requires the current linked catalogue gesture, no eligible carried bucket,
    /// and one direct opposite-world opted-in provider. The host re-plans its
    /// exact slot from the frozen preimage, independently of the caller's quote.
    /// Both local route guards and three remote route guards remain unchanged.
    pub fn fill(
        self,
        remote: World<'_>,
        view: CatalogueView<'_>,
        pay: LinkedRegisteredBucketPayment<'_>,
    ) -> bool {
        if !view.cursor.is_empty()
            || pay.local_guards.len() < 2
            || pay.remote_cells.len() < 4
            || pay
                .local_guards
                .len()
                .saturating_add(pay.remote_cells.len())
                >= abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
        {
            return false;
        }
        let (Some(local), Some(cells)) = (
            crate::multi_entity_cas::encode_participants(pay.local_guards),
            crate::multi_entity_cas::encode_participants(pay.remote_cells),
        ) else {
            return false;
        };
        let edit = abi::LinkedRegisteredBucketEdit {
            local_guards: local.as_ptr(),
            local_count: local.len(),
            remote_cells: cells.as_ptr(),
            remote_count: cells.len(),
            provider: pay.provider.capacity_witness(),
            slot: pay.slot,
            fluid: abi::Str::new(pay.fluid.as_bytes()),
            quick_move: pay.quick_move,
        };
        // SAFETY: both worlds, the current menu, and all exact bytes are lent for this call.
        unsafe {
            (self.0.fill_linked_registered_bucket)(
                remote.raw(),
                view.player.raw,
                view.menu.0.0,
                view.menu.1,
                abi::Str::new(view.cursor),
                &edit,
            )
        }
    }
}

pub struct ItemSnapshotView {
    pub slots: u32,
    pub occupied: Vec<(u32, Vec<u8>)>,
}

pub struct ItemSnapshotQuery<'a> {
    pub state: u32,
    pub face: u8,
    pub entity: &'a [u8],
}

#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SnapshotCapacity {
    Unknown = abi::SNAPSHOT_CAPACITY_UNKNOWN,
    AcceptsOne = abi::SNAPSHOT_CAPACITY_ACCEPTS_ONE,
    Full = abi::SNAPSHOT_CAPACITY_FULL,
}

/// An opt-in provider reports whether one exact component-bearing unit can fit.
/// Unsupported types, invalid images and policy refusal are not full stores.
#[derive(Clone, Copy)]
pub struct SnapshotItemCapacity(&'static abi::ContainerItemPlansV3);

pub fn require_snapshot_item_capacity() -> Result<SnapshotItemCapacity, InterfaceUnavailable> {
    // SAFETY: this is the complete v3 append-only table.
    unsafe { crate::require_interface(abi::CONTAINER_ITEM_PLANS, 3) }.map(SnapshotItemCapacity)
}

pub type SnapshotCapacityFn = fn(ItemSnapshotQuery<'_>, &[u8]) -> SnapshotCapacity;
static SNAPSHOT_ITEM_CAPACITY: std::sync::OnceLock<SnapshotCapacityFn> = std::sync::OnceLock::new();

unsafe extern "C" fn snapshot_item_capacity(
    state: u32,
    face: u8,
    entity: abi::Str,
    stack: abi::Str,
) -> i32 {
    let Some(capacity) = SNAPSHOT_ITEM_CAPACITY.get() else {
        return abi::SNAPSHOT_CAPACITY_UNKNOWN;
    };
    let query = ItemSnapshotQuery {
        state,
        face,
        // SAFETY: the pointer and bytes are borrowed by the native host for this callback.
        entity: unsafe { entity.bytes() },
    };
    crate::guard("snapshot item capacity", SnapshotCapacity::Unknown, || {
        // SAFETY: the host lends an exact saved one-unit stack image.
        capacity(query, unsafe { stack.bytes() })
    }) as i32
}

impl ItemSnapshotCell<'_> {
    fn capacity_witness(self) -> abi::ItemCapacityWitness {
        abi::ItemCapacityWitness {
            world: self.world.raw(),
            position: self.position,
            face: self.face,
            state: self.before.state,
            incarnation: self.before.incarnation,
            expected: abi::Str::new(&self.before.nbt),
        }
    }
}

impl SnapshotItemCapacity {
    pub fn register_capacity(
        self,
        registry: &mut crate::Registry<'_>,
        blocks: &[&str],
        capacity: SnapshotCapacityFn,
    ) -> Result<(), crate::RegistrationError> {
        SNAPSHOT_ITEM_CAPACITY
            .set(capacity)
            .map_err(|_| crate::RegistrationError::DuplicateId)?;
        for block in blocks {
            // SAFETY: the registration and id are borrowed for this call.
            crate::RegistrationError::from_code(unsafe {
                (self.0.register_capacity)(
                    registry.reg,
                    abi::Str::from(*block),
                    snapshot_item_capacity,
                )
            })?;
        }
        Ok(())
    }

    /// Normalize only the offered count to one; exact item and components are preserved.
    pub fn capacity(self, cell: ItemSnapshotCell<'_>, offered: &[u8]) -> SnapshotCapacity {
        let witness = cell.capacity_witness();
        // SAFETY: the cell snapshot, offer and descriptor are borrowed for this call.
        match unsafe { (self.0.capacity)(&raw const witness, abi::Str::new(offered)) } {
            abi::SNAPSHOT_CAPACITY_ACCEPTS_ONE => SnapshotCapacity::AcceptsOne,
            abi::SNAPSHOT_CAPACITY_FULL => SnapshotCapacity::Full,
            _ => SnapshotCapacity::Unknown,
        }
    }
}

pub struct LinkedItemDebit<'a> {
    pub container: &'a Container<'a>,
    pub slot: u32,
    pub expected_state: u32,
    pub expected: &'a [u8],
    pub removed: &'a [u8],
}

#[derive(Clone, Copy)]
pub struct LinkedOverflowDebit(&'static abi::LinkedOverflowDebitV1);

pub fn require_linked_overflow_debit() -> Result<LinkedOverflowDebit, InterfaceUnavailable> {
    // SAFETY: the host publishes the complete v1 table for this interface.
    unsafe { crate::require_interface(abi::LINKED_OVERFLOW_DEBIT, 1) }.map(LinkedOverflowDebit)
}

impl LinkedOverflowDebit {
    /// Debit the physical native donor only while the one exact foreign provider is full.
    /// The caller establishes route eligibility and rules out all other insertion paths.
    pub fn compare(
        self,
        donor: LinkedItemDebit<'_>,
        witness: ItemSnapshotCell<'_>,
        local_guards: &[crate::multi_entity_cas::Participant<'_>],
        remote_guards: &[crate::multi_entity_cas::Participant<'_>],
    ) -> bool {
        fn guards(
            participants: &[crate::multi_entity_cas::Participant<'_>],
        ) -> Option<Vec<abi::ContentEntityEdit>> {
            if !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&participants.len()) {
                return None;
            }
            participants
                .iter()
                .map(|guard| {
                    (guard.replacement == guard.expected.nbt).then_some(abi::ContentEntityEdit {
                        position: guard.position,
                        state: guard.expected.state,
                        incarnation: guard.expected.incarnation,
                        expected: abi::Str::new(&guard.expected.nbt),
                        replacement: abi::Str::new(guard.replacement),
                    })
                })
                .collect()
        }

        let (Some(local), Some(remote)) = (guards(local_guards), guards(remote_guards)) else {
            return false;
        };
        let native = abi::LinkedItemSlot {
            position: donor.container.position,
            state: donor.expected_state,
            face: donor.container.face,
            slot: donor.slot,
            expected: abi::Str::new(donor.expected),
        };
        let witness = witness.capacity_witness();
        // SAFETY: the exact slot, capacity witness and all route cells borrow live handles and bytes.
        unsafe {
            (self.0.compare)(
                donor.container.world.raw(),
                &raw const native,
                abi::Str::new(donor.removed),
                &raw const witness,
                local.as_ptr(),
                local.len(),
                remote.as_ptr(),
                remote.len(),
            )
        }
    }
}

pub type ItemSnapshotViewFn = fn(ItemSnapshotQuery<'_>, &mut dyn FnMut(u32, &[u8])) -> Option<u32>;
static SNAPSHOT_ITEM_VIEW: std::sync::OnceLock<ItemSnapshotViewFn> = std::sync::OnceLock::new();

unsafe extern "C" fn snapshot_item_view(
    state: u32,
    face: u8,
    entity: abi::Str,
    out: abi::Sink,
) -> i32 {
    let Some(view) = SNAPSHOT_ITEM_VIEW.get() else {
        return -1;
    };
    let query = ItemSnapshotQuery {
        state,
        face,
        // SAFETY: the native host lends the exact bounded entity for this callback.
        entity: unsafe { entity.bytes() },
    };
    view(query, &mut |slot, stack| {
        // SAFETY: the stack and native sink are borrowed synchronously.
        unsafe { (out.put)(out.ctx, u64::from(slot), abi::Str::new(stack)) };
    })
    .and_then(|count| i32::try_from(count).ok())
    .unwrap_or(-1)
}

impl SnapshotItemPlans {
    /// Opt a provider's existing pure Insert/Extract plans into snapshot use.
    /// The view receives no live world, may decline unsupported inventory
    /// shapes and must agree with both plans for the supplied physical side.
    pub fn register_view(
        self,
        registry: &mut crate::Registry<'_>,
        blocks: &[&str],
        view: ItemSnapshotViewFn,
    ) -> Result<(), crate::RegistrationError> {
        SNAPSHOT_ITEM_VIEW
            .set(view)
            .map_err(|_| crate::RegistrationError::DuplicateId)?;
        for block in blocks {
            // SAFETY: the registration and block id are borrowed for the call.
            crate::RegistrationError::from_code(unsafe {
                (self.0.register_snapshot_view)(
                    registry.reg,
                    abi::Str::from(*block),
                    snapshot_item_view,
                )
            })?;
        }
        Ok(())
    }

    /// Read the exact provider's sided occupied rows without mutating its cell.
    pub fn view(self, cell: ItemSnapshotCell<'_>) -> Option<ItemSnapshotView> {
        unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, key: u64, raw: abi::Str) {
            // SAFETY: the host validates key and bytes and borrows the collector for this call.
            let rows = unsafe { &mut *ctx.cast::<Vec<(u32, Vec<u8>)>>() };
            rows.push((key as u32, unsafe { raw.bytes() }.to_vec()));
        }
        let mut occupied = Vec::new();
        // SAFETY: the exact cell and synchronous collection sink are borrowed.
        let count = unsafe {
            (self.0.view_snapshot)(
                cell.world.raw(),
                cell.position,
                cell.face,
                cell.before.state,
                cell.before.incarnation,
                abi::Str::new(&cell.before.nbt),
                abi::Sink {
                    ctx: (&raw mut occupied).cast(),
                    put: collect,
                },
            )
        };
        Some(ItemSnapshotView {
            slots: u32::try_from(count).ok()?,
            occupied,
        })
    }

    /// Quote an entire native-sized offer. Callers settle the returned image
    /// with the exact paying source; a quote alone moves nothing.
    pub fn insert(self, cell: ItemSnapshotCell<'_>, stack: &[u8]) -> Option<Vec<u8>> {
        let mut result = Vec::new();
        // SAFETY: the cell, stack and synchronous collection sink are borrowed.
        unsafe {
            (self.0.insert_snapshot)(
                cell.world.raw(),
                cell.position,
                cell.face,
                cell.before.state,
                cell.before.incarnation,
                abi::Str::new(&cell.before.nbt),
                abi::Str::new(stack),
                crate::content::sink(&mut result),
            )
        }
        .then_some(result)
    }

    /// Quote the actual item paid by one exact sided slot, at most `amount`.
    /// Callers journal this replacement and the matching receiver together.
    pub fn extract(
        self,
        cell: ItemSnapshotCell<'_>,
        slot: u32,
        amount: u8,
    ) -> Option<ExtractedItem> {
        let mut fields: [Option<Vec<u8>>; 2] = [None, None];
        // SAFETY: the exact cell and the result storage are borrowed synchronously.
        if !unsafe {
            (self.0.extract_snapshot)(
                cell.world.raw(),
                cell.position,
                cell.face,
                cell.before.state,
                cell.before.incarnation,
                slot,
                amount,
                abi::Str::new(&cell.before.nbt),
                abi::Sink {
                    ctx: (&raw mut fields).cast(),
                    put: collect_planned_extract,
                },
            )
        } {
            return None;
        }
        let [entity, stack] = fields;
        Some(ExtractedItem {
            entity: entity?,
            stack: stack?,
        })
    }
}

type ExtractPlanner = fn(ExtractPlan<'_>) -> Option<ExtractedItem>;
static EXTRACT_PLAN: std::sync::OnceLock<ExtractPlanner> = std::sync::OnceLock::new();

pub fn require_journaled_extract() -> Result<JournaledExtract, InterfaceUnavailable> {
    // SAFETY: this is the published complete v1 table.
    unsafe { crate::require_interface(abi::JOURNALED_CONTAINER_EXTRACT, 1) }.map(JournaledExtract)
}

impl JournaledExtract {
    /// Register a pure plan for blocks with a legacy output.
    /// The callback computes the replacement and item without side effects.
    pub fn register(
        self,
        registry: &mut crate::Registry<'_>,
        blocks: &[&str],
        plan: ExtractPlanner,
    ) -> Result<(), crate::RegistrationError> {
        EXTRACT_PLAN
            .set(plan)
            .map_err(|_| crate::RegistrationError::DuplicateId)?;
        for block in blocks {
            // SAFETY: registration and the block id are borrowed for this call.
            crate::RegistrationError::from_code(unsafe {
                (self.0.register)(registry.reg, abi::Str::from(*block), plan_extract)
            })?;
        }
        Ok(())
    }

    /// Atomically extract one item into a durably saved destination stack.
    /// Expected bytes must match the key exactly (empty bytes for an empty stack).
    /// On success the key already contains the credited stack.
    pub fn extract(
        self,
        container: &Container<'_>,
        slot: u32,
        destination: crate::saved_data::Key,
        expected: &[u8],
    ) -> bool {
        // SAFETY: the world and expected bytes are borrowed for this call.
        unsafe {
            (self.0.extract)(
                container.world.raw(),
                container.position,
                container.face,
                slot,
                destination.0,
                abi::Str::new(expected),
            )
        }
    }
}

unsafe extern "C" fn plan_extract(
    state: u32,
    face: u8,
    slot: u32,
    entity: abi::Str,
    out: abi::Sink,
) -> bool {
    let Some(plan) = EXTRACT_PLAN.get() else {
        return false;
    };
    // SAFETY: the image is borrowed for the synchronous callback.
    let entity = unsafe { entity.bytes() };
    let Some(replacement) = std::panic::catch_unwind(|| {
        plan(ExtractPlan {
            state,
            face,
            slot,
            entity,
        })
    })
    .ok()
    .flatten() else {
        return false;
    };
    // SAFETY: the host copies both images before the sink returns.
    unsafe {
        (out.put)(out.ctx, 0, abi::Str::new(&replacement.entity));
        (out.put)(out.ctx, 1, abi::Str::new(&replacement.stack));
    }
    true
}

/// Atomically move a ground stack into a native or opted-in mod container.
#[derive(Clone, Copy)]
pub struct GroundInsert(&'static abi::GroundContainerInsertV1);

#[derive(Clone, Copy)]
pub struct GroundBlockEntityInsert(&'static abi::GroundContainerInsertV1BlockEntity);

pub fn require_ground_block_entity_insert() -> Result<GroundBlockEntityInsert, InterfaceUnavailable>
{
    // SAFETY: require the complete table including the appended block-entity callback.
    unsafe { crate::require_interface(abi::GROUND_CONTAINER_INSERT, 1) }
        .map(GroundBlockEntityInsert)
}

impl GroundBlockEntityInsert {
    /// Settle the exact ground debit and replacement of an owned custom block entity.
    /// Call from its mod's world tick. The caller must account for the credited items.
    pub fn compare(
        self,
        world: World<'_>,
        source: crate::entities::Entity<'_>,
        expected_stack: &[u8],
        amount: u32,
        block: crate::player_transactions::BlockEntityEdit<'_>,
    ) -> bool {
        let edit = abi::ContentEntityEdit {
            position: block.position,
            state: block.expected.state,
            incarnation: block.expected.incarnation,
            expected: abi::Str::new(&block.expected.nbt),
            replacement: abi::Str::new(block.replacement),
        };
        // SAFETY: handles, descriptor and byte slices are borrowed for this call.
        unsafe {
            (self.0.block_entity)(
                world.raw(),
                source.raw(),
                abi::Str::new(expected_stack),
                amount,
                &raw const edit,
            )
        }
    }
}

pub fn require_ground_insert() -> Result<GroundInsert, InterfaceUnavailable> {
    // SAFETY: this is the published complete v1 table.
    unsafe { crate::require_interface(abi::GROUND_CONTAINER_INSERT, 1) }.map(GroundInsert)
}

impl GroundInsert {
    /// Move exactly amount items; an empty receiver preimage denotes an empty slot.
    #[allow(clippy::too_many_arguments)]
    pub fn native(
        self,
        world: World<'_>,
        destination: (Pos, u8, u32),
        source: crate::entities::Entity<'_>,
        expected: &[u8],
        receiver: &[u8],
        amount: u32,
    ) -> bool {
        // SAFETY: all handles and byte slices are borrowed for this call.
        unsafe {
            (self.0.native)(
                world.raw(),
                destination.0,
                destination.1,
                destination.2,
                source.raw(),
                abi::Str::new(expected),
                abi::Str::new(receiver),
                amount,
            )
        }
    }

    /// Move exactly amount items through the registered pure receiver plan.
    pub fn custom(
        self,
        container: &Container<'_>,
        slot: Option<u32>,
        source: crate::entities::Entity<'_>,
        expected: &[u8],
        amount: u32,
    ) -> bool {
        // SAFETY: all handles and byte slices are borrowed for this call.
        unsafe {
            (self.0.custom)(
                container.world.raw(),
                container.position,
                container.face,
                slot.unwrap_or(u32::MAX),
                source.raw(),
                abi::Str::new(expected),
                amount,
            )
        }
    }
}

/// Opt-in durable insertion from a registered saved-data stack key.
#[derive(Clone, Copy)]
pub struct JournaledInsert(&'static abi::JournaledContainerInsertV1);

/// The complete receiver image and one offered item, both saved NBT.
pub struct InsertPlan<'a> {
    pub state: u32,
    pub face: u8,
    pub entity: &'a [u8],
    pub stack: &'a [u8],
}

type Plan = fn(InsertPlan<'_>) -> Option<Vec<u8>>;
static INSERT_PLAN: std::sync::OnceLock<Plan> = std::sync::OnceLock::new();

pub fn require_journaled_insert() -> Result<JournaledInsert, InterfaceUnavailable> {
    // SAFETY: this is the published complete v1 table.
    unsafe { crate::require_interface(abi::JOURNALED_CONTAINER_INSERT, 1) }.map(JournaledInsert)
}

impl JournaledInsert {
    /// Register a pure plan for blocks that already registered a legacy input.
    /// The callback must only compute replacement entity NBT, without effects.
    pub fn register(
        self,
        registry: &mut crate::Registry<'_>,
        blocks: &[&str],
        plan: Plan,
    ) -> Result<(), crate::RegistrationError> {
        INSERT_PLAN
            .set(plan)
            .map_err(|_| crate::RegistrationError::DuplicateId)?;
        for block in blocks {
            // SAFETY: registration and the block id are borrowed for this call.
            crate::RegistrationError::from_code(unsafe {
                (self.0.register)(registry.reg, abi::Str::from(*block), plan_insert)
            })?;
        }
        Ok(())
    }

    /// Atomically debit one item from the key's exact stack NBT and insert it
    /// into the receiver. None selects stacked insertion; Some selects a slot.
    /// On success the key already contains the remainder (empty bytes if empty).
    pub fn insert(
        self,
        container: &Container<'_>,
        slot: Option<u32>,
        source: crate::saved_data::Key,
        expected: &[u8],
    ) -> bool {
        // SAFETY: the world and expected bytes are borrowed for this call.
        unsafe {
            (self.0.insert)(
                container.world.raw(),
                container.position,
                container.face,
                slot.unwrap_or(u32::MAX),
                source.0,
                abi::Str::new(expected),
            )
        }
    }
}

unsafe extern "C" fn plan_insert(
    state: u32,
    face: u8,
    entity: abi::Str,
    stack: abi::Str,
    out: abi::Sink,
) -> bool {
    let Some(plan) = INSERT_PLAN.get() else {
        return false;
    };
    // SAFETY: both images are borrowed for the synchronous callback.
    let (entity, stack) = unsafe { (entity.bytes(), stack.bytes()) };
    let Some(replacement) = std::panic::catch_unwind(|| {
        plan(InsertPlan {
            state,
            face,
            entity,
            stack,
        })
    })
    .ok()
    .flatten() else {
        return false;
    };
    // SAFETY: the host copies the replacement before the sink returns.
    unsafe { (out.put)(out.ctx, 0, abi::Str::new(&replacement)) };
    true
}

#[derive(Clone, Copy)]
pub struct Containers(InterfacePrefix<abi::ContainersV1>);

pub fn require() -> Result<Containers, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:containers v1.
    unsafe {
        InterfacePrefix::require(
            abi::CONTAINERS,
            1,
            std::mem::offset_of!(abi::ContainersV1, furnace_heat),
        )
    }
    .map(Containers)
}

/// `Capabilities.ItemHandler.BLOCK` at a position, seen from one side. Each call looks the
/// container up again, so a handle stays correct when the block changes.
#[derive(Clone, Copy)]
pub struct Container<'a> {
    api: *const abi::ContainersV1,
    page_api: Option<*const abi::ContainersV1>,
    world: World<'a>,
    position: Pos,
    face: u8,
}

/// A bounded scan of a container's logical slots.
pub struct ContainerPage {
    pub next: u32,
    pub stacks: Vec<(u32, Vec<u8>)>,
}

/// Runs a host call that answers through a byte sink.
fn collect(call: impl FnOnce(abi::Sink) -> bool) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    let sink = abi::Sink {
        ctx: (&raw mut data).cast(),
        put: crate::content::bytes,
    };
    call(sink).then_some(data)
}

impl Containers {
    pub fn require_handler_probe(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContainersV1, has_handler))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::CONTAINERS,
                version: 1,
            })
    }

    /// Discover a loaded native inventory or declared item handler without
    /// invoking a provider. Use this to route a deferred interaction. This
    /// grants no access. Recheck permission and obtain the actual container
    /// on the serial world tick. Older hosts return false.
    pub fn has_handler(self, world: World<'_>, position: Pos, face: u8) -> bool {
        self.0
            .upto(std::mem::offset_of!(abi::ContainersV1, has_handler))
            .is_some_and(|api| {
                // SAFETY: the checked extension is present and the world borrow is live.
                unsafe { ((&raw const (*api).has_handler).read())(world.raw(), position, face) }
            })
    }

    /// Check reach, world border, and block protection before a player-driven transfer.
    pub fn player_may_access(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        pos: Pos,
    ) -> bool {
        self.0
            .upto(std::mem::offset_of!(abi::ContainersV1, player_may_access))
            .is_some_and(|api| {
                // SAFETY: the appended function and both borrowed handles are valid.
                unsafe {
                    ((&raw const (*api).player_may_access).read())(world.raw(), player.raw(), pos)
                }
            })
    }

    /// Present a native chest as open without creating a player menu. Older
    /// hosts and unsupported or unloaded containers return false.
    pub fn open_chest_for(self, world: World<'_>, position: Pos, ticks: u16) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::ContainersV1, open_chest_for))
        else {
            return false;
        };
        // SAFETY: the table extension and the live world borrow are checked.
        unsafe { ((*api).open_chest_for)(world.raw(), position, ticks) }
    }

    pub fn require_furnace_heat(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContainersV1, furnace_heat))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::CONTAINERS,
                version: 1,
            })
    }

    /// Read (both increments zero) or advance the loaded furnace's progress and minimum lit time.
    /// Mutations are accepted only inside this world's serial content tick callback.
    pub fn furnace_heat(
        self,
        world: World<'_>,
        position: Pos,
        boost: u16,
        min_lit: u16,
    ) -> Option<FurnaceHeat> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ContainersV1, furnace_heat))?;
        let mut out = FurnaceHeat::default();
        // SAFETY: the checked extension is present and both borrows live through this call.
        unsafe { ((*api).furnace_heat)(world.raw(), position, boost, min_lit, &mut out) }
            .then_some(out)
    }
    /// The container at `position`, accessed from `face` (vanilla direction order, or `NO_FACE`).
    /// `None` when there isn't one.
    pub fn at(self, world: World<'_>, position: Pos, face: u8) -> Option<Container<'_>> {
        let container = Container {
            api: self
                .0
                .upto(std::mem::offset_of!(abi::ContainersV1, extract))?,
            page_api: self.0.upto(std::mem::offset_of!(abi::ContainersV1, page)),
            world,
            position,
            face,
        };
        (container.slots().is_some()).then_some(container)
    }
}

impl Container<'_> {
    /// Read occupied slots and the next logical slot to visit. A page scans at
    /// most MAX_CONTAINER_PAGE_SLOTS slots; empty slots are omitted.
    pub fn page(&self, start: u32, max: u32) -> Option<ContainerPage> {
        let api = self.page_api?;
        let mut entries = Vec::<(u32, Vec<u8>)>::new();
        let out = abi::Sink {
            ctx: (&raw mut entries).cast(),
            put: collect_page,
        };
        // SAFETY: the appended field is present and the sink borrows entries for this call.
        let next =
            unsafe { ((*api).page)(self.world.raw(), self.position, self.face, start, max, out) };
        Some(ContainerPage {
            next: u32::try_from(next).ok()?,
            stacks: entries,
        })
    }

    /// `getSlots`; `None` once the container is gone.
    pub fn slots(&self) -> Option<u32> {
        // SAFETY: the world is live for the call.
        let slots = unsafe { ((*self.api).slots)(self.world.raw(), self.position, self.face) };
        u32::try_from(slots).ok()
    }

    /// `getStackInSlot`, `None` for an empty slot.
    pub fn stack(&self, slot: u32) -> Option<Vec<u8>> {
        // SAFETY: the world is live and the sink fills a local Vec during the call.
        collect(|out| unsafe {
            ((*self.api).stack)(self.world.raw(), self.position, self.face, slot, out)
        })
    }

    /// `getSlotLimit`.
    pub fn slot_limit(&self, slot: u32) -> u32 {
        // SAFETY: the world is live for the call.
        unsafe { ((*self.api).slot_limit)(self.world.raw(), self.position, self.face, slot) }
    }

    /// `insertItem`: the remainder, empty when everything went in. `None` when the container is
    /// gone or the stack is unreadable.
    pub fn insert(&self, slot: u32, stack: &[u8], simulate: bool) -> Option<Vec<u8>> {
        // SAFETY: the world and stack are borrowed for the call; the sink fills a local Vec.
        collect(|out| unsafe {
            ((*self.api).insert)(
                self.world.raw(),
                self.position,
                self.face,
                slot,
                abi::Str::new(stack),
                simulate,
                out,
            )
        })
    }

    /// `ItemHandlerHelper.insertItemStacked`, with the remainder as for `insert`.
    pub fn insert_stacked(&self, stack: &[u8], simulate: bool) -> Option<Vec<u8>> {
        // SAFETY: the world and stack are borrowed for the call; the sink fills a local Vec.
        collect(|out| unsafe {
            ((*self.api).insert_stacked)(
                self.world.raw(),
                self.position,
                self.face,
                abi::Str::new(stack),
                simulate,
                out,
            )
        })
    }

    /// `extractItem`: the stack taken, `None` when nothing was.
    pub fn extract(&self, slot: u32, amount: u32, simulate: bool) -> Option<Vec<u8>> {
        // SAFETY: the world is live and the sink fills a local Vec during the call.
        collect(|out| unsafe {
            ((*self.api).extract)(
                self.world.raw(),
                self.position,
                self.face,
                slot,
                amount,
                simulate,
                out,
            )
        })
    }
}

unsafe extern "C" fn collect_page(ctx: *mut std::ffi::c_void, key: u64, bytes: abi::Str) {
    let Ok(slot) = u32::try_from(key) else { return };
    // SAFETY: the synchronous sink borrows the entries vector and stack bytes.
    unsafe { (&mut *ctx.cast::<Vec<(u32, Vec<u8>)>>()).push((slot, bytes.bytes().to_vec())) };
}

/// Live atomic vanilla-container transactions.
#[derive(Clone, Copy)]
pub struct Transfers(&'static abi::ContainerTransferV1);

pub fn require_transfers() -> Result<Transfers, InterfaceUnavailable> {
    // SAFETY: this is the published complete V1 table.
    unsafe { crate::require_interface(abi::CONTAINER_TRANSFER, 1) }.map(Transfers)
}

impl Transfers {
    /// Move up to amount only if the source saved-stack preimage still matches.
    /// Zero is a no-op. Does not promise cross-file crash durability.
    pub fn transfer(
        self,
        world: World<'_>,
        source: (Pos, u8, u32),
        expected: &[u8],
        destination: (Pos, u8, u32),
        amount: u32,
    ) -> u32 {
        // SAFETY: world and expected bytes are borrowed for the synchronous call.
        unsafe {
            (self.0.transfer)(
                world.raw(),
                source.0,
                source.1,
                source.2,
                abi::Str::new(expected),
                destination.0,
                destination.1,
                destination.2,
                amount,
            )
        }
    }
}

/// Opt-in durable insertion from a registered saved-data owner.
#[derive(Clone, Copy)]
pub struct ArchiveInsert(&'static abi::ContainerArchiveInsertV1);

#[derive(Clone, Copy)]
pub struct ArchiveSlotTransfer(&'static abi::ContainerArchiveInsertV2);

pub fn require_archive_slot_transfer() -> Result<ArchiveSlotTransfer, InterfaceUnavailable> {
    // SAFETY: this is the published complete v2 table.
    unsafe { crate::require_interface(abi::CONTAINER_ARCHIVE_INSERT, 2) }.map(ArchiveSlotTransfer)
}

/// Require an archive slot transfer that can checkpoint native ticking inventories.
pub fn require_ticking_archive_slot_transfer() -> Result<ArchiveSlotTransfer, InterfaceUnavailable>
{
    // SAFETY: v3 has the exact v2 layout and adds ticking inventory admission.
    unsafe { crate::require_interface(abi::CONTAINER_ARCHIVE_INSERT, 3) }.map(ArchiveSlotTransfer)
}

impl ArchiveSlotTransfer {
    pub fn checkpointable(self, container: &Container<'_>, slot: u32) -> bool {
        self.checkpointable_at(container.world, container.position, container.face, slot)
    }

    /// Inspect one physical inventory participant without resolving an ordinary
    /// hopper handler. Looking up that handler can generate unopened native loot.
    /// A caller that will resolve a compound chest must admit both halves first.
    pub fn checkpointable_at(self, world: World<'_>, position: Pos, face: u8, slot: u32) -> bool {
        // SAFETY: the same published predicate borrows the live world only for this call.
        unsafe { (self.0.checkpointable)(world.raw(), position, face, slot) }
    }

    pub fn insert(
        self,
        container: &Container<'_>,
        slot: u32,
        expected: &[u8],
        offered: &[u8],
        edit: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        self.insert_at(
            container.world,
            (container.position, container.face, slot),
            expected,
            offered,
            edit,
        )
    }

    /// Compare and settle a previously planned physical slot without constructing
    /// an ordinary hopper handler. The native checkpoint revalidates the target.
    pub fn insert_at(
        self,
        world: World<'_>,
        destination: (Pos, u8, u32),
        expected: &[u8],
        offered: &[u8],
        edit: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        ArchiveInsert(&self.0.base).insert(
            world,
            destination,
            expected,
            offered,
            edit.key,
            edit.expected,
            edit.replacement,
        )
    }

    /// Compare a native source stack, debit exactly `amount`, and journal the destination archive.
    pub fn extract(
        self,
        container: &Container<'_>,
        slot: u32,
        expected: &[u8],
        amount: u8,
        edit: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        let archive = abi::OutputArchiveEdit {
            key: edit.key.0,
            expected_present: edit.expected.is_some(),
            expected: abi::Str::new(edit.expected.unwrap_or_default()),
            replacement: abi::Str::new(edit.replacement),
        };
        // SAFETY: the world, stack and archive descriptor are borrowed for the call.
        unsafe {
            (self.0.extract)(
                container.world.raw(),
                container.position,
                container.face,
                slot,
                abi::Str::new(expected),
                amount,
                &raw const archive,
            )
        }
    }
}

impl ArchiveInsert {
    /// Insert the entire offered stack into the exact destination preimage.
    /// An empty expected slice denotes an empty slot. The archive replacement
    /// must debit the offered stack; do not write the archive separately.
    #[allow(clippy::too_many_arguments)]
    pub fn insert(
        self,
        world: World<'_>,
        destination: (Pos, u8, u32),
        expected: &[u8],
        offered: &[u8],
        key: crate::saved_data::Key,
        archive_before: Option<&[u8]>,
        archive_after: &[u8],
    ) -> bool {
        let archive = abi::OutputArchiveEdit {
            key: key.0,
            expected_present: archive_before.is_some(),
            expected: abi::Str::new(archive_before.unwrap_or_default()),
            replacement: abi::Str::new(archive_after),
        };
        // SAFETY: the world, stack bytes and archive descriptor live through the call.
        unsafe {
            (self.0.insert)(
                world.raw(),
                destination.0,
                destination.1,
                destination.2,
                abi::Str::new(expected),
                abi::Str::new(offered),
                &raw const archive,
            )
        }
    }
}
