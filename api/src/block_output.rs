//! Crash-durable custom cell transitions with a native item output.
use crate::{
    InterfacePrefix, InterfaceUnavailable, Player, Pos, RegistrationError, Registry, abi,
    content::World, saved_data::Key,
};
use std::sync::OnceLock;

#[derive(Clone, Copy)]
pub struct BlockOutputs(InterfacePrefix<abi::BlockOutputV1PlayerBreak>);

#[derive(Clone, Copy)]
pub struct PositionedBlockOutput(&'static abi::BlockOutputV1ItemAt);

pub fn require_positioned() -> Result<PositionedBlockOutput, InterfaceUnavailable> {
    // SAFETY: this operation requires the complete appended chunk output interface.
    unsafe { crate::require_interface(abi::BLOCK_OUTPUT, 1) }.map(PositionedBlockOutput)
}

impl PositionedBlockOutput {
    /// Replace the exact cell and queue a persistent item with the supplied position and motion.
    pub fn item(
        self,
        world: World<'_>,
        edit: crate::player_transactions::BlockEntityEdit<'_>,
        stack: &[u8],
        position: [f64; 3],
        velocity: [f64; 3],
    ) -> bool {
        let cell = abi::OutputCellEdit {
            position: edit.position,
            state: edit.expected.state,
            incarnation: edit.expected.incarnation,
            expected: abi::Str::new(&edit.expected.nbt),
            replacement_state: edit.expected.state,
            replacement: abi::Str::new(edit.replacement),
        };
        // SAFETY: the world, descriptor and borrowed byte images are live for this call.
        unsafe {
            (self.0.item_at)(
                world.raw(),
                &raw const cell,
                abi::Str::new(stack),
                abi::Vec3(position),
                abi::Vec3(velocity),
            )
        }
    }
}

fn break_output() -> Result<&'static abi::BlockBreakOutputV1, InterfaceUnavailable> {
    // SAFETY: the host publishes this complete v1 table under its own name.
    unsafe { crate::require_interface(abi::BLOCK_BREAK_OUTPUT, 1) }
}

pub fn require() -> Result<BlockOutputs, InterfaceUnavailable> {
    // SAFETY: the whole published v1 table is required.
    unsafe {
        InterfacePrefix::require(
            abi::BLOCK_OUTPUT,
            1,
            std::mem::offset_of!(abi::BlockOutputV1, item),
        )
    }
    .map(BlockOutputs)
}

pub type Break = fn(World<'_>, Pos, u32) -> bool;
static BREAK: OnceLock<Break> = OnceLock::new();

unsafe extern "C" fn protected_break(raw: abi::WorldRef, pos: Pos, state: u32) -> bool {
    crate::guard("protected block break", false, || {
        World::borrowed(raw)
            .zip(BREAK.get())
            .is_some_and(|(world, callback)| callback(world, pos, state))
    })
}

pub struct PlayerBreak<'a> {
    pub world: World<'a>,
    pub player: crate::entities::Entity<'a>,
    pub position: Pos,
    pub state: u32,
    pub allowed: bool,
    pub drop_block: bool,
    pub sneaking: bool,
}

pub enum BreakDecision {
    Pass,
    Committed,
    Denied,
}

type PlayerBreakCallback = fn(PlayerBreak<'_>) -> BreakDecision;
static PLAYER_BREAK: OnceLock<PlayerBreakCallback> = OnceLock::new();

unsafe extern "C" fn player_break(
    world: abi::WorldRef,
    player: abi::EntityRef,
    position: Pos,
    state: u32,
    allowed: bool,
    drop_block: bool,
    sneaking: bool,
) -> i32 {
    crate::guard("player break output", abi::PLAYER_BREAK_DENIED, || {
        let (Some(world), Some(player), Some(callback)) = (
            World::borrowed(world),
            crate::entities::Entity::borrowed(player),
            PLAYER_BREAK.get(),
        ) else {
            return abi::PLAYER_BREAK_DENIED;
        };
        match callback(PlayerBreak {
            world,
            player,
            position,
            state,
            allowed,
            drop_block,
            sneaking,
        }) {
            BreakDecision::Pass => abi::PLAYER_BREAK_PASS,
            BreakDecision::Committed => abi::PLAYER_BREAK_COMMITTED,
            BreakDecision::Denied => abi::PLAYER_BREAK_DENIED,
        }
    })
}

/// A non-player destruction attempt for a custom cell owned by this mod.
/// The caller may pass through to normal destruction, deny it, or commit its
/// own exact block output. Registration does not protect ordinary writes.
pub struct NonPlayerBreak<'a> {
    pub world: World<'a>,
    pub position: Pos,
    pub state: u32,
    pub drop_items: bool,
    pub explosion: bool,
    pub explosion_radius: Option<f32>,
    context: &'a abi::NonPlayerBreakContext,
}

impl NonPlayerBreak<'_> {
    /// Roll loot once for an exact loaded cell owned by this mod, preserving
    /// the native destruction context. Empty when the native policy disallows
    /// drops; None on a stale/unavailable cell. No items are spawned here.
    pub fn drops_at(&self, position: Pos, state: u32) -> Option<Vec<Vec<u8>>> {
        unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, _: u64, value: abi::Str) {
            // SAFETY: the sink owns the live output vector; bytes are borrowed.
            unsafe { (&mut *ctx.cast::<Vec<Vec<u8>>>()).push(value.bytes().to_vec()) };
        }
        let mut stacks: Vec<Vec<u8>> = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut stacks).cast(),
            put: collect,
        };
        // SAFETY: context and output vector remain live within this callback.
        unsafe { (self.context.loot_at)(self.context.loot_context, position, state, sink) }
            .then_some(stacks)
    }
}

type NonPlayerBreakCallback = fn(NonPlayerBreak<'_>) -> BreakDecision;

#[derive(Clone, Copy)]
pub struct NonPlayerBreakSplit(&'static abi::NonPlayerBreakSplitV1);

pub fn require_non_player_split() -> Result<NonPlayerBreakSplit, InterfaceUnavailable> {
    // SAFETY: the separately negotiated v1 contains only the scoped split callback.
    unsafe { crate::require_interface(abi::NON_PLAYER_BREAK_SPLIT, 1) }.map(NonPlayerBreakSplit)
}

impl NonPlayerBreakSplit {
    /// Remove the actual clicked cell to its native fluid or air, preserve the
    /// other loaded, connected instances of the same registered block, and settle
    /// their exact images with the optional, already-funded owner archive.
    /// The host rolls the clicked cell's ordinary loot once; don't call
    /// `drops_at` first or publish anything separately. A refused split does not
    /// authorize a second attempt or vanilla fallback from this event.
    pub fn split(
        self,
        event: &NonPlayerBreak<'_>,
        cells: &[CellEdit<'_>],
        archive: Option<ArchiveEdit<'_>>,
    ) -> bool {
        if !(2..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cells.len()) {
            return false;
        }
        let cells: Vec<_> = cells.iter().map(split_cell).collect();
        let archive = archive.map(raw_archive);
        // SAFETY: the real callback and all edit descriptors are borrowed for this call only.
        unsafe {
            (self.0.split)(
                event.context,
                cells.as_ptr(),
                cells.len(),
                archive
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }
}
fn split_cell(cell: &CellEdit<'_>) -> abi::OutputCellEdit {
    abi::OutputCellEdit {
        position: cell.position,
        state: cell.state,
        incarnation: cell.incarnation,
        expected: abi::Str::new(cell.expected.unwrap_or_default()),
        replacement_state: cell.replacement_state,
        replacement: abi::Str::new(cell.replacement.unwrap_or_default()),
    }
}

#[derive(Clone, Copy)]
pub struct PlayerBreakSplit(&'static abi::PlayerBreakSplitV1);

pub fn require_player_split() -> Result<PlayerBreakSplit, InterfaceUnavailable> {
    // SAFETY: the named v1 table is negotiated as a complete prefix.
    unsafe { crate::require_interface(abi::PLAYER_BREAK_SPLIT, 1) }.map(PlayerBreakSplit)
}

impl PlayerBreakSplit {
    /// Split the clicked cell from its face-connected same-kind survivors during
    /// its original permitted player mining callback. The host owns loot and the
    /// selected tool; this operation never takes caller-supplied drops or wear.
    /// Any unsupported tool/loot or changed input refuses the entire decision.
    pub fn split(
        self,
        event: &PlayerBreak<'_>,
        cells: &[CellEdit<'_>],
        archive: Option<ArchiveEdit<'_>>,
    ) -> bool {
        if !(2..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cells.len()) {
            return false;
        }
        let cells: Vec<_> = cells.iter().map(split_cell).collect();
        let archive = archive.map(raw_archive);
        // SAFETY: these handles and descriptors are borrowed only for this call.
        unsafe {
            (self.0.split)(
                event.world.raw(),
                event.player.raw(),
                event.position,
                event.state,
                cells.as_ptr(),
                cells.len(),
                archive
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }
}

static NON_PLAYER_BREAK: OnceLock<NonPlayerBreakCallback> = OnceLock::new();

unsafe extern "C" fn non_player_break(raw: *const abi::NonPlayerBreakContext) -> i32 {
    crate::guard("non-player break output", abi::PLAYER_BREAK_DENIED, || {
        // SAFETY: the host borrows the initialized context for this callback.
        let Some(context) = (unsafe { raw.as_ref() }) else {
            return abi::PLAYER_BREAK_DENIED;
        };
        let (Some(world), Some(callback)) =
            (World::borrowed(context.world), NON_PLAYER_BREAK.get())
        else {
            return abi::PLAYER_BREAK_DENIED;
        };
        match callback(NonPlayerBreak {
            world,
            position: context.position,
            state: context.state,
            drop_items: context.drop_items,
            explosion: context.explosion,
            explosion_radius: (context.explosion_radius > 0.0).then_some(context.explosion_radius),
            context,
        }) {
            BreakDecision::Pass => abi::PLAYER_BREAK_PASS,
            BreakDecision::Committed => abi::PLAYER_BREAK_COMMITTED,
            BreakDecision::Denied => abi::PLAYER_BREAK_DENIED,
        }
    })
}

pub struct BreakContext<'a> {
    pub world: World<'a>,
    pub position: Pos,
    pub state: u32,
    pub player: Option<Player<'a>>,
    pub drop_items: bool,
}

pub type BreakWithContext = fn(BreakContext<'_>) -> bool;
static BREAK_CONTEXT: OnceLock<BreakWithContext> = OnceLock::new();

unsafe extern "C" fn protected_break_with_context(
    raw: abi::WorldRef,
    position: Pos,
    state: u32,
    player: abi::PlayerRef,
    drop_items: bool,
) -> bool {
    crate::guard("protected block break", false, || {
        World::borrowed(raw)
            .zip(BREAK_CONTEXT.get())
            .is_some_and(|(world, handler)| {
                handler(BreakContext {
                    world,
                    position,
                    state,
                    player: Player::new(player),
                    drop_items,
                })
            })
    })
}

pub struct CellEdit<'a> {
    pub position: Pos,
    pub state: u32,
    pub incarnation: u64,
    pub expected: Option<&'a [u8]>,
    pub replacement_state: u32,
    pub replacement: Option<&'a [u8]>,
}

pub struct ArchiveEdit<'a> {
    pub key: Key,
    pub expected: Option<&'a [u8]>,
    pub replacement: &'a [u8],
}

#[derive(Clone, Copy)]
pub struct ArchiveDrops(&'static abi::ArchiveDropsV1);

pub fn require_archive_drops() -> Result<ArchiveDrops, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:archive_drops v1.
    unsafe { crate::require_interface(abi::ARCHIVE_DROPS, 1) }.map(ArchiveDrops)
}

pub use abi::EvaporatedBlockSite;

#[derive(Clone, Copy)]
pub struct EvaporationDrops(&'static abi::ArchiveDropsV1Evaporation);

/// Require the optional native evaporation settlement without changing the
/// original v1 spawn or independently versioned v2/v3 archive operations.
pub fn require_evaporation_drops() -> Result<EvaporationDrops, InterfaceUnavailable> {
    // SAFETY: require the whole appended v1 table; older hosts fail closed.
    unsafe { crate::require_interface(abi::ARCHIVE_DROPS, 1) }.map(EvaporationDrops)
}

impl EvaporationDrops {
    /// Check the exact currently loaded proposed evaporation before payment.
    /// This neither rolls loot nor changes the archive or world.
    pub fn admits(self, world: World<'_>, site: EvaporatedBlockSite) -> bool {
        // SAFETY: the world and descriptor live through this synchronous query.
        unsafe { (self.0.admit_evaporation)(world.raw(), &raw const site) }
    }

    /// Settle the paid archive and native loot from the same guarded decision.
    /// Neither the carrier nor the destination is placed, removed or replaced.
    pub fn settle(
        self,
        world: World<'_>,
        site: EvaporatedBlockSite,
        archive: ArchiveEdit<'_>,
        source: &crate::content::EntitySnapshot,
    ) -> bool {
        let archive = raw_archive(archive);
        let source = raw_source((site.carrier, source));
        // SAFETY: the world, exact descriptor and borrowed images stay live.
        unsafe {
            (self.0.settle_evaporation)(
                world.raw(),
                &raw const site,
                &raw const archive,
                &raw const source,
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct ArchiveDiscard(&'static abi::ArchiveDropsV2);

#[derive(Clone, Copy)]
pub struct ActorDiscardDrop(&'static abi::ArchiveDropsV2Actor);

pub fn require_actor_discard_drop() -> Result<ActorDiscardDrop, InterfaceUnavailable> {
    // SAFETY: require the complete append-only table with the actor drop operation.
    unsafe { crate::require_interface(abi::ARCHIVE_DROPS, 2) }.map(ActorDiscardDrop)
}

impl ActorDiscardDrop {
    /// During the serial world tick, remove the root actor with this exact
    /// payload and publish the supplied saved stack from the same decision.
    pub fn discard(
        self,
        world: World<'_>,
        actor: crate::entities::Entity<'_>,
        expected: &[u8],
        stack: &[u8],
    ) -> bool {
        // SAFETY: the handles and both byte slices are borrowed for the call.
        unsafe {
            (self.0.discard_actor)(
                world.raw(),
                actor.raw(),
                abi::Str::new(expected),
                abi::Str::new(stack),
            )
        }
    }
}

pub fn require_archive_discard() -> Result<ArchiveDiscard, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:archive_drops v2.
    unsafe { crate::require_interface(abi::ARCHIVE_DROPS, 2) }.map(ArchiveDiscard)
}

#[derive(Clone, Copy)]
pub struct HeldArchiveDrops(&'static abi::ArchiveDropsV3);

pub fn require_held_archive_drops() -> Result<HeldArchiveDrops, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:archive_drops v3.
    unsafe { crate::require_interface(abi::ARCHIVE_DROPS, 3) }.map(HeldArchiveDrops)
}

pub struct HeldEdit<'a, 'stack> {
    pub player: crate::entities::Entity<'a>,
    pub stack: &'a mut crate::interaction::Stack<'stack>,
    pub expected: &'a [u8],
    pub replacement: &'a [u8],
}

impl HeldArchiveDrops {
    /// Checkpoint the source and commit the archive, hand and deferred drops together.
    pub fn spawn(
        self,
        world: World<'_>,
        origin: [f64; 3],
        stacks: &[&[u8]],
        archive: ArchiveEdit<'_>,
        source: (Pos, &crate::content::EntitySnapshot),
        held: HeldEdit<'_, '_>,
    ) -> bool {
        if stacks.len() > abi::MAX_BLOCK_BREAK_DROPS {
            return false;
        }
        let stacks = stacks
            .iter()
            .map(|bytes| abi::Str::new(bytes))
            .collect::<Vec<_>>();
        let archive = raw_archive(archive);
        let source = raw_source(source);
        let held = abi::OutputHeldEdit {
            player: held.player.raw(),
            stack: held.stack.raw(),
            expected: abi::Str::new(held.expected),
            replacement: abi::Str::new(held.replacement),
        };
        // SAFETY: the stack, source, hand and archive descriptors live for this call.
        unsafe {
            (self.0.spawn_with_held)(
                world.raw(),
                abi::Vec3(origin),
                stacks.as_ptr(),
                stacks.len(),
                &raw const archive,
                &raw const source,
                &raw const held,
            )
        }
    }
}

pub(crate) fn raw_archive(archive: ArchiveEdit<'_>) -> abi::OutputArchiveEdit {
    abi::OutputArchiveEdit {
        key: archive.key.0,
        expected_present: archive.expected.is_some(),
        expected: abi::Str::new(archive.expected.unwrap_or_default()),
        replacement: abi::Str::new(archive.replacement),
    }
}

fn raw_source(
    (position, snapshot): (Pos, &crate::content::EntitySnapshot),
) -> abi::OutputCellGuard {
    abi::OutputCellGuard {
        position,
        state: snapshot.state,
        incarnation: snapshot.incarnation,
        expected: abi::Str::new(&snapshot.nbt),
    }
}

impl ArchiveDiscard {
    /// Remove one root entity, replace its claim archive and queue exact drops
    /// from a single durable decision. The planner must not perform side effects.
    pub fn discard<F>(
        self,
        world: World<'_>,
        entity: crate::entities::Entity<'_>,
        key: Key,
        expected: Option<&[u8]>,
        plan: F,
    ) -> bool
    where
        F: FnOnce(&[u8]) -> Option<(Vec<u8>, Vec<Vec<u8>>)>,
    {
        unsafe extern "C" fn visit<F>(
            ctx: *mut std::ffi::c_void,
            record: abi::Str,
            sink: abi::Sink,
        ) -> bool
        where
            F: FnOnce(&[u8]) -> Option<(Vec<u8>, Vec<Vec<u8>>)>,
        {
            // SAFETY: the host calls synchronously with the borrowed record.
            let slot = unsafe { &mut *ctx.cast::<Option<F>>() };
            crate::guard("archive discard plan", false, || {
                let Some(plan) = slot.take() else {
                    return false;
                };
                // SAFETY: the checkpointed bytes are valid until this call returns.
                let Some((archive, stacks)) = plan(unsafe { record.bytes() }) else {
                    return false;
                };
                if stacks.len() > abi::MAX_BLOCK_BREAK_DROPS {
                    return false;
                }
                // SAFETY: each byte slice is borrowed for the synchronous sink.
                unsafe {
                    (sink.put)(sink.ctx, 0, abi::Str::new(&archive));
                    for (index, stack) in stacks.iter().enumerate() {
                        (sink.put)(sink.ctx, index as u64 + 1, abi::Str::new(stack));
                    }
                }
                true
            })
        }
        let mut plan = Some(plan);
        // SAFETY: handles, expected bytes and planner context live for the call.
        unsafe {
            (self.0.discard)(
                world.raw(),
                entity.raw(),
                key.0,
                expected.is_some(),
                abi::Str::new(expected.unwrap_or_default()),
                (&raw mut plan).cast(),
                visit::<F>,
            )
        }
    }
}

impl ArchiveDrops {
    /// Compare a claim archive and queue every output from the same decision.
    /// An optional source snapshot guards an unchanged loaded content entity.
    /// An empty output list still commits the claim. The mod owns the contents
    /// of the archive and must not separately credit it or spawn the items.
    pub fn spawn(
        self,
        world: World<'_>,
        origin: [f64; 3],
        stacks: &[&[u8]],
        archive: ArchiveEdit<'_>,
        source: Option<(Pos, &crate::content::EntitySnapshot)>,
    ) -> bool {
        if stacks.len() > abi::MAX_BLOCK_BREAK_DROPS {
            return false;
        }
        let stacks = stacks
            .iter()
            .map(|bytes| abi::Str::new(bytes))
            .collect::<Vec<_>>();
        let archive = raw_archive(archive);
        let source = source.map(raw_source);
        // SAFETY: world, stack array, archive and the optional guard are borrowed for this call.
        unsafe {
            (self.0.spawn)(
                world.raw(),
                abi::Vec3(origin),
                stacks.as_ptr(),
                stacks.len(),
                &raw const archive,
                source.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }
}

impl BlockOutputs {
    pub fn require_non_player_break(self) -> Result<(), InterfaceUnavailable> {
        break_output().map(|_| ())
    }

    /// Observe non-player native destruction of owned custom cells without
    /// changing ordinary writes or placement. Return Committed only after the
    /// original cell is durably removed. Pass must leave the world unchanged.
    pub fn on_non_player_break(
        self,
        reg: &mut Registry<'_>,
        callback: NonPlayerBreakCallback,
    ) -> Result<(), RegistrationError> {
        let table = break_output().map_err(|_| RegistrationError::InvalidDefinition)?;
        NON_PLAYER_BREAK
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the registration handle is borrowed for this call.
        RegistrationError::from_code(unsafe {
            (table.on_non_player_break)(reg.reg, non_player_break)
        })
    }

    pub fn on_player_break(
        self,
        reg: &mut Registry<'_>,
        callback: PlayerBreakCallback,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(
                abi::BlockOutputV1PlayerBreak,
                break_drops_archive
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        PLAYER_BREAK
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: checked extension and borrowed registration handle.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_player_break).read())(reg.reg, player_break)
        })
    }

    pub fn break_drops_archive(
        self,
        world: World<'_>,
        cell: CellEdit<'_>,
        stacks: &[&[u8]],
        archive: ArchiveEdit<'_>,
    ) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::BlockOutputV1PlayerBreak,
            break_drops_archive
        )) else {
            return false;
        };
        if cell.incarnation == 0
            || cell.expected.is_none_or(<[u8]>::is_empty)
            || cell.state == cell.replacement_state
            || cell.replacement.is_some()
            || stacks.len() > abi::MAX_BLOCK_BREAK_DROPS
            || stacks.iter().any(|stack| stack.is_empty())
        {
            return false;
        }
        let cell = abi::OutputCellEdit {
            position: cell.position,
            state: cell.state,
            incarnation: cell.incarnation,
            expected: abi::Str::new(cell.expected.unwrap_or_default()),
            replacement_state: cell.replacement_state,
            replacement: abi::Str::EMPTY,
        };
        let archive = abi::OutputArchiveEdit {
            key: archive.key.0,
            expected_present: archive.expected.is_some(),
            expected: abi::Str::new(archive.expected.unwrap_or_default()),
            replacement: abi::Str::new(archive.replacement),
        };
        let stacks: Vec<_> = stacks.iter().map(|stack| abi::Str::new(stack)).collect();
        // SAFETY: checked callback and borrowed world, cell, archive and buffers.
        unsafe {
            ((&raw const (*api).break_drops_archive).read())(
                world.raw(),
                &cell,
                stacks.as_ptr(),
                stacks.len(),
                &archive,
            )
        }
    }

    pub fn require_protection(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::BlockOutputV1Protected, protect))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::BLOCK_OUTPUT,
                version: 1,
            })
    }

    /// All custom blocks owned by this mod become journal-only cells.
    /// The callback must return false unless it durably replaced the cell.
    pub fn protect(self, reg: &mut Registry<'_>, callback: Break) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::BlockOutputV1Protected, protect))
            .ok_or(RegistrationError::InvalidDefinition)?;
        BREAK
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the full appended field and registration are valid.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).base.base.base.protect).read())(reg.reg, protected_break)
        })
    }
    /// Register journal-only protection with the optional breaker and drop policy.
    pub fn protect_with_context(
        self,
        reg: &mut Registry<'_>,
        callback: BreakWithContext,
    ) -> Result<(), RegistrationError> {
        if self.0.size < size_of::<abi::BlockOutputV1BreakContext>() {
            return Err(RegistrationError::InvalidDefinition);
        }
        BREAK_CONTEXT
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        let table = self.0.ptr.cast::<abi::BlockOutputV1BreakContext>();
        // SAFETY: checked table and live registration for this call.
        RegistrationError::from_code(unsafe {
            ((*table).protect_with_context)(reg.reg, protected_break_with_context)
        })
    }

    /// Move ownership to one persistent item entity at the cell. On success,
    /// publication may be deferred until the next tick or server recovery.
    /// Call outside native block mutation locks. The mod owns item accounting.
    pub fn item(
        self,
        world: World<'_>,
        cell: CellEdit<'_>,
        archive: Option<ArchiveEdit<'_>>,
        stack: &[u8],
    ) -> bool {
        if (cell.incarnation == 0) != cell.expected.is_none()
            || cell.expected.is_some_and(<[u8]>::is_empty)
            || cell.replacement.is_some_and(<[u8]>::is_empty)
            || stack.is_empty()
        {
            return false;
        }
        let cell = abi::OutputCellEdit {
            position: cell.position,
            state: cell.state,
            incarnation: cell.incarnation,
            expected: abi::Str::new(cell.expected.unwrap_or_default()),
            replacement_state: cell.replacement_state,
            replacement: abi::Str::new(cell.replacement.unwrap_or_default()),
        };
        let archive = archive.map(|edit| abi::OutputArchiveEdit {
            key: edit.key.0,
            expected_present: edit.expected.is_some(),
            expected: abi::Str::new(edit.expected.unwrap_or_default()),
            replacement: abi::Str::new(edit.replacement),
        });
        // SAFETY: world, descriptors and every borrowed byte live for the call.
        unsafe {
            ((&raw const (*self.0.ptr).base.base.base.base.item).read())(
                world.raw(),
                &cell,
                archive
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
                abi::Str::new(stack),
            )
        }
    }

    pub fn require_break_drops(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::BlockOutputV1BreakDrops,
                break_drops
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::BLOCK_OUTPUT,
                version: 1,
            })
    }

    pub fn require_multi_cell_break(self) -> Result<(), InterfaceUnavailable> {
        break_output().map(|_| ())
    }

    /// Atomically remove exact loaded custom cells to their native fluids and
    /// queue one saved stack batch at the center of the selected cell. An
    /// entity-less cell must have incarnation zero and no expected NBT. A
    /// zero-length drop list is valid; the optional archive is a checked CAS.
    /// Call outside native mutation locks and honor the caller's drop policy.
    pub fn break_cells(
        self,
        world: World<'_>,
        cells: &[CellEdit<'_>],
        drop_cell: usize,
        stacks: &[&[u8]],
        archive: Option<ArchiveEdit<'_>>,
    ) -> bool {
        let Ok(table) = break_output() else {
            return false;
        };
        if !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cells.len())
            || drop_cell >= cells.len()
            || stacks.len() > abi::MAX_BLOCK_BREAK_DROPS
            || stacks.iter().any(|stack| stack.is_empty())
            || cells.iter().any(|cell| {
                (cell.incarnation == 0) != cell.expected.is_none()
                    || cell.expected.is_some_and(<[u8]>::is_empty)
                    || cell.state == cell.replacement_state
                    || cell.replacement.is_some()
            })
        {
            return false;
        }
        let cells: Vec<_> = cells
            .iter()
            .map(|cell| abi::OutputCellEdit {
                position: cell.position,
                state: cell.state,
                incarnation: cell.incarnation,
                expected: abi::Str::new(cell.expected.unwrap_or_default()),
                replacement_state: cell.replacement_state,
                replacement: abi::Str::EMPTY,
            })
            .collect();
        let archive = archive.map(|edit| abi::OutputArchiveEdit {
            key: edit.key.0,
            expected_present: edit.expected.is_some(),
            expected: abi::Str::new(edit.expected.unwrap_or_default()),
            replacement: abi::Str::new(edit.replacement),
        });
        let stacks: Vec<_> = stacks.iter().map(|stack| abi::Str::new(stack)).collect();
        // SAFETY: descriptors and buffers remain borrowed for this call.
        unsafe {
            (table.break_cells)(
                world.raw(),
                cells.as_ptr(),
                cells.len(),
                drop_cell,
                stacks.as_ptr(),
                stacks.len(),
                archive
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }

    /// Durably remove the exact custom cell and queue every supplied saved
    /// stack at its position. The mod must account for all contents and block
    /// drops in the list; do not spawn or debit them separately.
    pub fn break_drops(self, world: World<'_>, cell: CellEdit<'_>, stacks: &[&[u8]]) -> bool {
        if cell.incarnation == 0
            || cell.expected.is_none_or(<[u8]>::is_empty)
            || cell.state == cell.replacement_state
            || cell.replacement.is_some()
            || stacks.len() > abi::MAX_BLOCK_BREAK_DROPS
            || stacks.iter().any(|stack| stack.is_empty())
        {
            return false;
        }
        let Some(table) = self.0.upto(std::mem::offset_of!(
            abi::BlockOutputV1BreakDrops,
            break_drops
        )) else {
            return false;
        };
        let cell = abi::OutputCellEdit {
            position: cell.position,
            state: cell.state,
            incarnation: cell.incarnation,
            expected: abi::Str::new(cell.expected.unwrap_or_default()),
            replacement_state: cell.replacement_state,
            replacement: abi::Str::EMPTY,
        };
        let stacks: Vec<_> = stacks.iter().map(|stack| abi::Str::new(stack)).collect();
        // SAFETY: the checked callback borrows the world, cell and stack slices.
        unsafe {
            ((&raw const (*table).base.base.break_drops).read())(
                world.raw(),
                &cell,
                stacks.as_ptr(),
                stacks.len(),
            )
        }
    }
}
