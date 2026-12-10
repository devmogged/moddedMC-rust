//! Journal an already admitted native double-height placement and its physical hand.
use crate::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi, block_output::ArchiveEdit,
    content::World, entities::Entity,
};
use std::{ptr, sync::OnceLock};

#[derive(Clone, Copy)]
pub struct NativePairPlacement(&'static abi::NativePairPlacementV1);

pub fn require() -> Result<NativePairPlacement, InterfaceUnavailable> {
    crate::content::require()?;
    crate::entities::require()?;
    // SAFETY: this is the complete published version-one interface.
    unsafe { crate::require_interface(abi::NATIVE_PAIR_PLACEMENT, 1) }.map(NativePairPlacement)
}

pub enum Decision {
    Pass,
    Planned,
    Denied,
}

pub struct Placement<'a> {
    pub world: World<'a>,
    pub player: Entity<'a>,
    pub cells: [abi::NativePairPlacementCell; 2],
    pub stack: &'a [u8],
    pub creative: bool,
    sink: abi::NativePairPlacementSink,
}

impl Placement<'_> {
    /// Submit once, then return Planned. Neither submission nor a Planned return
    /// guarantees a successful transaction. The host owns the exact hand debit.
    pub fn submit(&self, entities: [Option<&[u8]>; 2], archive: Option<ArchiveEdit<'_>>) -> bool {
        let archive = archive.map(|edit| abi::OutputArchiveEdit {
            key: edit.key.0,
            expected_present: edit.expected.is_some(),
            expected: abi::Str::new(edit.expected.unwrap_or_default()),
            replacement: abi::Str::new(edit.replacement),
        });
        let edit = abi::NativePairPlacementEdit {
            entities: entities.map(|bytes| abi::Str::new(bytes.unwrap_or_default())),
            archive: archive.as_ref().map_or(ptr::null(), ptr::from_ref),
        };
        // SAFETY: the sink and all borrowed edit images remain live for this call.
        unsafe { (self.sink.submit)(self.sink.ctx, &raw const edit) }
    }
}

type Planner = fn(Placement<'_>) -> Decision;
type Committed = fn(World<'_>, Entity<'_>, Pos, u32);
static PLANNER: OnceLock<Planner> = OnceLock::new();
static COMMITTED: OnceLock<Committed> = OnceLock::new();

impl NativePairPlacement {
    /// Register one planner for this mod's native pairs. Pass preserves ordinary
    /// placement. The optional committed notification runs only after settlement.
    pub fn register(
        self,
        registry: &mut Registry<'_>,
        planner: Planner,
        committed: Option<Committed>,
    ) -> Result<(), RegistrationError> {
        if !ptr::fn_addr_eq(*PLANNER.get_or_init(|| planner), planner) {
            return Err(RegistrationError::DuplicateId);
        }
        if let Some(callback) = committed
            && !ptr::fn_addr_eq(*COMMITTED.get_or_init(|| callback), callback)
        {
            return Err(RegistrationError::DuplicateId);
        }
        let notify = committed.map(|_| on_committed as abi::PlayerPlacedFn);
        // SAFETY: the registrar and SDK callback trampolines are valid for registration.
        RegistrationError::from_code(unsafe { (self.0.register)(registry.reg, plan, notify) })
    }
}

unsafe extern "C" fn plan(
    raw: *const abi::NativePairPlacementContext,
    sink: abi::NativePairPlacementSink,
) -> u8 {
    crate::guard("native pair placement", abi::PAIR_PLACEMENT_DENIED, || {
        // SAFETY: the host lends this initialized descriptor for the callback.
        let Some(context) = (unsafe { raw.as_ref() }) else {
            return abi::PAIR_PLACEMENT_DENIED;
        };
        let (Some(world), Some(player), Some(planner)) = (
            World::borrowed(context.world),
            Entity::borrowed(context.player),
            PLANNER.get(),
        ) else {
            return abi::PAIR_PLACEMENT_DENIED;
        };
        // SAFETY: the stack image is borrowed for this callback only.
        let stack = unsafe { context.stack.bytes() };
        match planner(Placement {
            world,
            player,
            cells: context.cells,
            stack,
            creative: context.creative,
            sink,
        }) {
            Decision::Pass => abi::PAIR_PLACEMENT_PASS,
            Decision::Planned => abi::PAIR_PLACEMENT_PLANNED,
            Decision::Denied => abi::PAIR_PLACEMENT_DENIED,
        }
    })
}

unsafe extern "C" fn on_committed(
    world: abi::WorldRef,
    player: abi::EntityRef,
    pos: Pos,
    state: u32,
) {
    crate::guard("native pair placed", (), || {
        if let (Some(world), Some(player), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(player),
            COMMITTED.get(),
        ) {
            callback(world, player, pos, state);
        }
    });
}
