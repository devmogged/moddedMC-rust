//! Item overrides for normal clicks in the player inventory and open containers.
use crate::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    content::{self, World},
    entities::{self, Entity},
    guard, require_interface, s,
};

#[derive(Clone, Copy)]
pub struct StackInteractions(&'static abi::StackInteractionsV1);

pub fn require() -> Result<StackInteractions, InterfaceUnavailable> {
    content::require()?;
    entities::require()?;
    // SAFETY: the host publishes the full v1 registration table.
    unsafe { require_interface(abi::STACK_INTERACTIONS, 1) }.map(StackInteractions)
}

/// Both replacements are complete saved stacks. Empty bytes clear that side.
pub struct Change {
    pub stack: Vec<u8>,
    pub other: Vec<u8>,
    /// Pass zero to skip the committed callback.
    pub event: u32,
}

pub trait Interaction {
    /// The registered stack is first, whether on the cursor or in the slot.
    /// This may run on a trial inventory. Do not cause side effects here.
    fn click(stack: &[u8], other: &[u8], on_cursor: bool, secondary: bool) -> Option<Change>;

    /// Feedback for a committed interaction. The menu is locked, so avoid inventory access.
    fn committed(_world: World<'_>, _player: Entity<'_>, _event: u32) {}
}

impl StackInteractions {
    pub fn register<T: Interaction>(
        self,
        reg: &mut Registry<'_>,
        item: &str,
    ) -> Result<(), RegistrationError> {
        unsafe extern "C" fn click<T: Interaction>(
            stack: abi::Str,
            other: abi::Str,
            on_cursor: bool,
            secondary: bool,
            ctx: *mut std::ffi::c_void,
            emit: abi::StackInteractionEmitFn,
        ) {
            guard("item stack click", (), || {
                // SAFETY: the host lends the two stack images and sink for this call.
                let (stack, other) = unsafe { (stack.bytes(), other.bytes()) };
                emit_stack_change(T::click(stack, other, on_cursor, secondary), ctx, emit);
            });
        }
        unsafe extern "C" fn committed<T: Interaction>(
            world: abi::WorldRef,
            player: abi::EntityRef,
            event: u32,
        ) {
            guard("item stack click feedback", (), || {
                if let (Some(world), Some(player)) =
                    (World::borrowed(world), Entity::borrowed(player))
                {
                    T::committed(world, player, event);
                }
            });
        }
        // SAFETY: the registration is live and both callbacks have process lifetime.
        RegistrationError::from_code(unsafe {
            (self.0.register)(reg.reg, s(item), click::<T>, committed::<T>)
        })
    }
}

fn emit_stack_change(
    change: Option<Change>,
    ctx: *mut std::ffi::c_void,
    emit: abi::StackInteractionEmitFn,
) {
    if let Some(change) = change {
        // SAFETY: the supplied receiver copies both complete images before returning.
        unsafe {
            emit(
                ctx,
                abi::Str::new(&change.stack),
                abi::Str::new(&change.other),
                change.event,
            );
        }
    }
}

/// Read an actor's live recipe book while planning an ordinary stack click.
/// A trial must not write the world, advance RNG, or emit a side effect.
pub trait WorldInteraction {
    fn click(
        world: World<'_>,
        stack: &[u8],
        other: &[u8],
        on_cursor: bool,
        secondary: bool,
    ) -> Option<Change>;

    fn committed(_world: World<'_>, _player: Entity<'_>, _event: u32) {}
}

pub fn world_available() -> bool {
    // SAFETY: version 7 provides both optional, append-only world-aware rules.
    unsafe { require_interface::<abi::StackInteractionsV7>(abi::STACK_INTERACTIONS, 7) }.is_ok()
}

/// Register a world-aware inline override for an item staged by this mod.
/// Does not create or mutate a saved archive.
pub fn register_world<T: WorldInteraction>(
    reg: &mut Registry<'_>,
    item: &str,
) -> Result<(), RegistrationError> {
    unsafe extern "C" fn click<T: WorldInteraction>(
        raw: abi::WorldRef,
        stack: abi::Str,
        other: abi::Str,
        on_cursor: bool,
        secondary: bool,
        ctx: *mut std::ffi::c_void,
        emit: abi::StackInteractionEmitFn,
    ) {
        guard("live item stack click", (), || {
            let Some(world) = World::borrowed(raw) else {
                return;
            };
            // SAFETY: the host lends the two saved stacks and sink only during this trial.
            let (stack, other) = unsafe { (stack.bytes(), other.bytes()) };
            emit_stack_change(
                T::click(world, stack, other, on_cursor, secondary),
                ctx,
                emit,
            );
        });
    }

    unsafe extern "C" fn committed<T: WorldInteraction>(
        world: abi::WorldRef,
        player: abi::EntityRef,
        event: u32,
    ) {
        guard("live item stack click feedback", (), || {
            if let (Some(world), Some(player)) = (World::borrowed(world), Entity::borrowed(player))
            {
                T::committed(world, player, event);
            }
        });
    }

    // SAFETY: V7 is size checked and the synchronous callbacks have static lifetime.
    let table: &abi::StackInteractionsV7 = unsafe { require_interface(abi::STACK_INTERACTIONS, 7) }
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: the registrar lends its handle and this staged item only for registration.
    RegistrationError::from_code(unsafe {
        (table.register_world)(reg.reg, s(item), click::<T>, committed::<T>)
    })
}

/// A read-only proposal for the ordinary player-inventory secondary gesture.
/// No world write is allowed here, including on a declined or stale transfer.
pub struct ArchivePress<'a> {
    pub player: [u8; 16],
    pub physical_slot: u32,
    pub cursor: &'a [u8],
    pub slot: &'a [u8],
    pub registered_on_cursor: bool,
    pub archive: Option<&'a [u8]>,
}

pub enum ArchiveDecision {
    /// The item did not handle this gesture. Preserve ordinary vanilla handling.
    Pass,
    /// Suppress a recognized gesture without changing any participant.
    Refuse,
    /// Atomically publish the paid cursor, physical slot and registered archive.
    Commit {
        cursor: Vec<u8>,
        slot: Vec<u8>,
        archive: Vec<u8>,
    },
}

pub trait ArchiveInteraction {
    fn secondary(press: ArchivePress<'_>) -> ArchiveDecision;
}

/// Negotiate the full ordinary-inventory archive capability before registering an optional adopter.
pub fn archive_available() -> bool {
    // SAFETY: version 2 publishes this complete append-only table, or is absent.
    unsafe { require_interface::<abi::StackInteractionsV2>(abi::STACK_INTERACTIONS, 2) }.is_ok()
}

/// Register only an item and a saved key declared by this same module. Absent on older hosts.
pub fn register_archive<T: ArchiveInteraction>(
    reg: &mut Registry<'_>,
    item: &str,
    key: crate::saved_data::Key,
) -> Result<(), RegistrationError> {
    // SAFETY: the separately negotiated V2 version contains the whole append-only prefix.
    let table: &abi::StackInteractionsV2 = unsafe { require_interface(abi::STACK_INTERACTIONS, 2) }
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: registration owns this handle, and the function has static lifetime.
    RegistrationError::from_code(unsafe {
        (table.register_archive)(reg.reg, s(item), key.0, proposal::<T>)
    })
}

unsafe extern "C" fn proposal<T: ArchiveInteraction>(
    player: abi::Str,
    physical_slot: u32,
    cursor: abi::Str,
    slot: abi::Str,
    registered_on_cursor: bool,
    present: bool,
    archive: abi::Str,
    ctx: *mut std::ffi::c_void,
    emit: abi::InventoryArchiveEmitFn,
) -> u8 {
    guard("inventory archive secondary click", 1, || {
        // SAFETY: all slices are borrowed only for this synchronous proposal.
        let (player, cursor, slot, archive) = unsafe {
            (
                player.bytes(),
                cursor.bytes(),
                slot.bytes(),
                archive.bytes(),
            )
        };
        let Ok(player) = player.try_into() else {
            return 1;
        };
        emit_archive_decision(
            T::secondary(ArchivePress {
                player,
                physical_slot,
                cursor,
                slot,
                registered_on_cursor,
                archive: present.then_some(archive),
            }),
            ctx,
            emit,
        )
    })
}

fn emit_archive_decision(
    decision: ArchiveDecision,
    ctx: *mut std::ffi::c_void,
    emit: abi::InventoryArchiveEmitFn,
) -> u8 {
    match decision {
        ArchiveDecision::Pass => 0,
        ArchiveDecision::Refuse => abi::INVENTORY_ARCHIVE_REFUSAL,
        ArchiveDecision::Commit {
            cursor,
            slot,
            archive,
        } => {
            // SAFETY: the receiver copies the returned three images synchronously.
            if unsafe {
                emit(
                    ctx,
                    abi::Str::new(&cursor),
                    abi::Str::new(&slot),
                    abi::Str::new(&archive),
                )
            } {
                2
            } else {
                1
            }
        }
    }
}

/// Ordinary archive proposal with the actual clicking player's borrowed world.
pub trait WorldArchiveInteraction {
    fn secondary(world: World<'_>, press: ArchivePress<'_>) -> ArchiveDecision;
}

/// Register this mod's own item and saved key; legacy binding/split order is unchanged.
pub fn register_world_archive<T: WorldArchiveInteraction>(
    reg: &mut Registry<'_>,
    item: &str,
    key: crate::saved_data::Key,
) -> Result<(), RegistrationError> {
    // SAFETY: V7 contains the complete world-aware archive registration callback.
    let table: &abi::StackInteractionsV7 = unsafe { require_interface(abi::STACK_INTERACTIONS, 7) }
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: registrar, item key and callback are valid for this registration.
    RegistrationError::from_code(unsafe {
        (table.register_world_archive)(reg.reg, s(item), key.0, world_proposal::<T>)
    })
}

unsafe extern "C" fn world_proposal<T: WorldArchiveInteraction>(
    world: abi::WorldRef,
    player: abi::Str,
    physical_slot: u32,
    cursor: abi::Str,
    slot: abi::Str,
    registered_on_cursor: bool,
    present: bool,
    archive: abi::Str,
    ctx: *mut std::ffi::c_void,
    emit: abi::InventoryArchiveEmitFn,
) -> u8 {
    guard("live inventory archive secondary click", 1, || {
        let Some(world) = World::borrowed(world) else {
            return 1;
        };
        // SAFETY: the world and these images are borrowed for the same synchronous trial.
        let (player, cursor, slot, archive) = unsafe {
            (
                player.bytes(),
                cursor.bytes(),
                slot.bytes(),
                archive.bytes(),
            )
        };
        let Ok(player) = player.try_into() else {
            return 1;
        };
        emit_archive_decision(
            T::secondary(
                world,
                ArchivePress {
                    player,
                    physical_slot,
                    cursor,
                    slot,
                    registered_on_cursor,
                    archive: present.then_some(archive),
                },
            ),
            ctx,
            emit,
        )
    })
}

/// Exact registered participant of a successfully committed native archive gesture.
pub struct ArchiveCommitted<'a> {
    pub world: World<'a>,
    pub player: Entity<'a>,
    pub archive: crate::saved_data::Key,
    pub registered_before: &'a [u8],
    pub registered_after: &'a [u8],
}

pub trait ArchiveCommitObserver {
    /// Runs after the source player's save, cursor and screen guards have been released.
    fn committed(event: ArchiveCommitted<'_>);
}

pub fn archive_commit_available() -> bool {
    // SAFETY: this requests the full V5 prefix, without reinterpreting older tables.
    unsafe { require_interface::<abi::StackInteractionsV5>(abi::STACK_INTERACTIONS, 5) }.is_ok()
}

/// Observe committed ordinary single-item archive presses on this registrar's own archive.
/// Explicit pair enrollment or binding does not emit this event.
/// An observer never runs for an old, rejected or uncommitted action.
pub fn on_archive_committed<T: ArchiveCommitObserver>(
    reg: &mut Registry<'_>,
    key: crate::saved_data::Key,
) -> Result<(), RegistrationError> {
    // SAFETY: the V5 table is exact and every callback has static lifetime.
    let table: &abi::StackInteractionsV5 = unsafe { require_interface(abi::STACK_INTERACTIONS, 5) }
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    RegistrationError::from_code(unsafe {
        (table.on_archive_committed)(reg.reg, key.0, archive_committed::<T>)
    })
}

unsafe extern "C" fn archive_committed<T: ArchiveCommitObserver>(
    world: abi::WorldRef,
    player: abi::EntityRef,
    key: u64,
    before: abi::Str,
    after: abi::Str,
) {
    guard("inventory archive commit observation", (), || {
        if let (Some(world), Some(player)) = (World::borrowed(world), Entity::borrowed(player)) {
            // SAFETY: the world, actor and canonical stack slices are borrowed for this callback.
            let (registered_before, registered_after) = unsafe { (before.bytes(), after.bytes()) };
            T::committed(ArchiveCommitted {
                world,
                player,
                archive: crate::saved_data::Key(key),
                registered_before,
                registered_after,
            });
        }
    });
}

/// Authenticated, read-only input pair from one finished physical archive gesture.
pub struct ArchiveFeedback<'a> {
    pub world: World<'a>,
    pub player: Entity<'a>,
    pub archive: crate::saved_data::Key,
    pub press: ArchivePress<'a>,
    /// False only for an explicit refusal, never a failed validation or save.
    pub paid: bool,
}

pub trait ArchiveFeedbackObserver {
    /// Runs after the outcome, without any inventory, cursor or archive guard.
    fn present(event: ArchiveFeedback<'_>);
}

pub fn archive_feedback_available() -> bool {
    // SAFETY: negotiate the complete V9 prefix.
    unsafe { require_interface::<abi::StackInteractionsV9>(abi::STACK_INTERACTIONS, 9) }.is_ok()
}

/// Observe explicit refusals and actual payments to this archive with one exact opposing item.
pub fn on_archive_feedback<T: ArchiveFeedbackObserver>(
    reg: &mut Registry<'_>,
    key: crate::saved_data::Key,
    peer: &str,
) -> Result<(), RegistrationError> {
    // SAFETY: V9 publishes this complete append-only table and the callback is static.
    let table: &abi::StackInteractionsV9 = unsafe { require_interface(abi::STACK_INTERACTIONS, 9) }
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: the registrar handle is lent for registration only.
    RegistrationError::from_code(unsafe {
        (table.on_archive_feedback)(reg.reg, key.0, s(peer), archive_feedback::<T>)
    })
}

unsafe extern "C" fn archive_feedback<T: ArchiveFeedbackObserver>(
    raw: *const abi::InventoryArchiveFeedback,
) {
    guard("inventory archive gesture feedback", (), || {
        // SAFETY: the authenticated event and borrowed slices live throughout this callback.
        let raw = unsafe { raw.as_ref() };
        let Some(raw) = raw else { return };
        let (Some(world), Some(player)) =
            (World::borrowed(raw.world), Entity::borrowed(raw.player))
        else {
            return;
        };
        // SAFETY: every image and the UUID are lent for this synchronous call.
        let (actor, cursor, slot, archive) = unsafe {
            (
                raw.actor_id.bytes(),
                raw.cursor_before.bytes(),
                raw.slot_before.bytes(),
                raw.archive_before.bytes(),
            )
        };
        let Ok(player_id) = actor.try_into() else {
            return;
        };
        T::present(ArchiveFeedback {
            world,
            player,
            archive: crate::saved_data::Key(raw.key),
            press: ArchivePress {
                player: player_id,
                physical_slot: raw.physical_slot,
                cursor,
                slot,
                registered_on_cursor: raw.registered_on_cursor,
                archive: raw.archive_present.then_some(archive),
            },
            paid: raw.paid,
        });
    });
}

/// Grant a distinct exact additional payload on this registrar's peer item.
/// The first V4 grant is still required and no existing prefix can be widened.
pub fn allow_additional_archive_binding(
    reg: &mut Registry<'_>,
    peer: &str,
    archive_owner: &str,
    prefix: [u8; 4],
    payload_bytes: u32,
) -> Result<(), RegistrationError> {
    // SAFETY: V9 contains this suffix and all strings are borrowed for this call.
    let table: &abi::StackInteractionsV9 = unsafe { require_interface(abi::STACK_INTERACTIONS, 9) }
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    RegistrationError::from_code(unsafe {
        (table.allow_additional_archive_binding)(
            reg.reg,
            s(peer),
            s(archive_owner),
            u32::from_le_bytes(prefix),
            payload_bytes,
        )
    })
}

/// Optional V4: an owned archive and singleton carrier can bind an explicitly granted peer.
pub fn archive_binding_available() -> bool {
    // SAFETY: the V4 negotiation checks the complete appended table.
    unsafe { require_interface::<abi::StackInteractionsV4>(abi::STACK_INTERACTIONS, 4) }.is_ok()
}

/// Grant one archive owner permission to add a previously absent native stack payload to
/// this registrar's peer item. The complete payload must match the prefix and byte count.
pub fn allow_archive_binding(
    reg: &mut Registry<'_>,
    peer: &str,
    archive_owner: &str,
    prefix: [u8; 4],
    payload_bytes: u32,
) -> Result<(), RegistrationError> {
    // SAFETY: the V4 table and all input borrows live through this registration call.
    let table: &abi::StackInteractionsV4 = unsafe { require_interface(abi::STACK_INTERACTIONS, 4) }
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    RegistrationError::from_code(unsafe {
        (table.allow_archive_binding)(
            reg.reg,
            s(peer),
            s(archive_owner),
            u32::from_le_bytes(prefix),
            payload_bytes,
        )
    })
}

/// Register a symmetric two-singleton secondary click. The carrier may update its own
/// components; retaining the peer may only add its granted, previously absent payload.
/// The host checks the peer's separate registrar grant before calling the proposal.
/// Already bound peers are left to existing V2 rules.
pub fn register_archive_binding<T: ArchiveInteraction>(
    reg: &mut Registry<'_>,
    carrier: &str,
    peer: &str,
    key: crate::saved_data::Key,
) -> Result<(), RegistrationError> {
    // SAFETY: the V4 table is complete, and the pure proposal has process lifetime.
    let table: &abi::StackInteractionsV4 = unsafe { require_interface(abi::STACK_INTERACTIONS, 4) }
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    RegistrationError::from_code(unsafe {
        (table.register_archive_binding)(reg.reg, s(carrier), s(peer), key.0, proposal::<T>)
    })
}

/// Optional V3: both ordered items and the saved key must be declared by this registrar.
pub fn fresh_pair_available() -> bool {
    // SAFETY: V3 includes the complete append-only table.
    unsafe { require_interface::<abi::StackInteractionsV3>(abi::STACK_INTERACTIONS, 3) }.is_ok()
}

/// Only an absent mod payload may be added to each singleton; other components and counts stay exact.
/// Return Pass to defer to the ordinary cursor item and slot item's other handlers.
pub fn register_fresh_pair<T: ArchiveInteraction>(
    reg: &mut Registry<'_>,
    cursor: &str,
    slot: &str,
    key: crate::saved_data::Key,
) -> Result<(), RegistrationError> {
    // SAFETY: request the exact optional V3 table and keep the borrowed IDs within registration.
    let table: &abi::StackInteractionsV3 = unsafe { require_interface(abi::STACK_INTERACTIONS, 3) }
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: registration owns the handle and the pure callback has process lifetime.
    RegistrationError::from_code(unsafe {
        (table.register_fresh_pair)(reg.reg, s(cursor), s(slot), key.0, proposal::<T>)
    })
}

pub enum ArchiveSplitBindingDecision {
    Pass,
    Refuse,
    /// Transform one unit of the registered carrier and one fresh granted peer.
    /// These singleton images use carrier/peer order, independent of orientation.
    Commit {
        carrier: Vec<u8>,
        peer: Vec<u8>,
        archive: Vec<u8>,
    },
}

pub trait SplitArchiveBinding {
    /// The press carries the exact unmodified source stacks with their original counts.
    fn secondary(press: ArchivePress<'_>) -> ArchiveSplitBindingDecision;
}

pub fn archive_split_binding_available() -> bool {
    // SAFETY: V8 contains the complete independently negotiated prefix.
    unsafe { require_interface::<abi::StackInteractionsV8>(abi::STACK_INTERACTIONS, 8) }.is_ok()
}

/// Register a split binding for an owned carrier+archive and a separately
/// granted peer. Each singleton participant changes in place, while a stacked
/// participant leaves its original remainder and delivers its transformed unit.
pub fn register_archive_split_binding<T: SplitArchiveBinding>(
    reg: &mut Registry<'_>,
    carrier: &str,
    peer: &str,
    key: crate::saved_data::Key,
) -> Result<(), RegistrationError> {
    // SAFETY: the V8 table is complete and the pure callback is process-lived.
    let table: &abi::StackInteractionsV8 = unsafe { require_interface(abi::STACK_INTERACTIONS, 8) }
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: the registrar borrows the exact item identifiers for this call.
    RegistrationError::from_code(unsafe {
        (table.register_archive_split_binding)(
            reg.reg,
            s(carrier),
            s(peer),
            key.0,
            split_binding_proposal::<T>,
        )
    })
}

unsafe extern "C" fn split_binding_proposal<T: SplitArchiveBinding>(
    player: abi::Str,
    physical_slot: u32,
    cursor: abi::Str,
    slot: abi::Str,
    registered_on_cursor: bool,
    present: bool,
    archive: abi::Str,
    ctx: *mut std::ffi::c_void,
    emit: abi::InventoryArchiveEmitFn,
) -> u8 {
    guard("fresh split archive binding", 1, || {
        // SAFETY: the stack images, archive and actor are borrowed only for this trial.
        let (player, cursor, slot, archive) = unsafe {
            (
                player.bytes(),
                cursor.bytes(),
                slot.bytes(),
                archive.bytes(),
            )
        };
        let Ok(player) = player.try_into() else {
            return 1;
        };
        let result = match T::secondary(ArchivePress {
            player,
            physical_slot,
            cursor,
            slot,
            registered_on_cursor,
            archive: present.then_some(archive),
        }) {
            ArchiveSplitBindingDecision::Pass => ArchiveDecision::Pass,
            ArchiveSplitBindingDecision::Refuse => ArchiveDecision::Refuse,
            ArchiveSplitBindingDecision::Commit {
                carrier,
                peer,
                archive,
            } => {
                let (cursor, slot) = if registered_on_cursor {
                    (carrier, peer)
                } else {
                    (peer, carrier)
                };
                ArchiveDecision::Commit {
                    cursor,
                    slot,
                    archive,
                }
            }
        };
        emit_archive_decision(result, ctx, emit)
    })
}

pub enum SplitArchiveDecision {
    /// Continue to the existing secondary interaction rules.
    Pass,
    /// Stop this press without changing any participant or delivering an item.
    Refuse,
    /// Pay one unit from each input and deliver a singleton of the registered item.
    /// Both remainders keep their original components. The owned output may update
    /// its components to reflect the new archive membership. The Host places it
    /// using the inventory after both debits, with one ordinary drop on overflow.
    Commit {
        cursor: Vec<u8>,
        slot: Vec<u8>,
        archive: Vec<u8>,
        output: Vec<u8>,
    },
}

pub trait SplitArchiveInteraction {
    /// Pure proposal for an exact paid item and an owned input stack of two or more.
    fn secondary(press: ArchivePress<'_>) -> SplitArchiveDecision;
}

pub fn archive_split_available() -> bool {
    // SAFETY: request the complete optional V6 prefix.
    unsafe { require_interface::<abi::StackInteractionsV6>(abi::STACK_INTERACTIONS, 6) }.is_ok()
}

/// Split one owned stack unit into an archive-bound singleton, spending one exact peer item.
/// A different item, a singleton input, or an older Host uses the preceding rules.
pub fn register_archive_split<T: SplitArchiveInteraction>(
    reg: &mut Registry<'_>,
    owned_item: &str,
    exact_paid_item: &str,
    key: crate::saved_data::Key,
) -> Result<(), RegistrationError> {
    // SAFETY: the V6 table is complete and the callback has process lifetime.
    let table: &abi::StackInteractionsV6 = unsafe { require_interface(abi::STACK_INTERACTIONS, 6) }
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    RegistrationError::from_code(unsafe {
        (table.register_archive_split)(
            reg.reg,
            s(owned_item),
            s(exact_paid_item),
            key.0,
            split_proposal::<T>,
        )
    })
}

unsafe extern "C" fn split_proposal<T: SplitArchiveInteraction>(
    player: abi::Str,
    physical_slot: u32,
    cursor: abi::Str,
    slot: abi::Str,
    registered_on_cursor: bool,
    present: bool,
    archive: abi::Str,
    ctx: *mut std::ffi::c_void,
    emit: abi::InventoryArchiveSplitEmitFn,
) -> u8 {
    guard("inventory archive split secondary click", 1, || {
        // SAFETY: the Host borrows all slices and the sink only for this call.
        let (player, cursor, slot, archive) = unsafe {
            (
                player.bytes(),
                cursor.bytes(),
                slot.bytes(),
                archive.bytes(),
            )
        };
        let Ok(player) = player.try_into() else {
            return 1;
        };
        match T::secondary(ArchivePress {
            player,
            physical_slot,
            cursor,
            slot,
            registered_on_cursor,
            archive: present.then_some(archive),
        }) {
            SplitArchiveDecision::Pass => 0,
            SplitArchiveDecision::Refuse => abi::INVENTORY_ARCHIVE_REFUSAL,
            SplitArchiveDecision::Commit {
                cursor,
                slot,
                archive,
                output,
            } => {
                // SAFETY: the sink copies all four images while they are live.
                if unsafe {
                    emit(
                        ctx,
                        abi::Str::new(&cursor),
                        abi::Str::new(&slot),
                        abi::Str::new(&archive),
                        abi::Str::new(&output),
                    )
                } {
                    2
                } else {
                    1
                }
            }
        }
    })
}
