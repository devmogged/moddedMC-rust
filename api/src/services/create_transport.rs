//! Versioned belt/depot processing for independent Create add-ons.
//! The processor proposes changes to the machine and the transported stack.
//! Create owns transport and checks the saved machine preimage before applying them.
use std::{panic::catch_unwind, sync::OnceLock};

use crate::{InterfaceUnavailable, Pos, abi, content::World, services};

pub const NAME: &str = "create:transport_processing";
pub const VERSION: u32 = 1;
pub const PASS: u32 = 0;
pub const HOLD: u32 = 1;
pub const REPLACE: u32 = 2;
pub const CONVERT: u32 = 3;
pub const CONVERT_LOCKED: u32 = 4;
pub const VERSION_V2: u32 = 2;
pub const MAX_OUTPUTS: usize = 16;

pub const BELT_PRESENTATION: &str = "create:belt_presentation";

/// Optional item orientation rules contributed by an installed add-on.
#[repr(C)]
pub struct BeltPresentationTable {
    pub size: usize,
    pub enable_upright_remainders: extern "C" fn(),
}

pub fn enable_upright_remainders() -> Result<(), InterfaceUnavailable> {
    // SAFETY: this is the published belt presentation version-one table.
    let table = unsafe { services::require::<BeltPresentationTable>(BELT_PRESENTATION, 1)? };
    (table.enable_upright_remainders)();
    Ok(())
}

#[repr(C)]
pub struct Input {
    pub world_id: usize,
    pub position: Pos,
    pub state: u32,
    pub incarnation: u64,
    pub rpm: f32,
    pub held: bool,
    pub entity: abi::Str,
    pub stack: abi::Str,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Outcome {
    pub action: u32,
    pub consumed: u32,
}

/// Sink key zero is the complete new machine NBT; keys 1.. are complete
/// output stacks. No duplicate or sparse keys. The provider validates them.
pub type Callback = unsafe extern "C" fn(*const Input, abi::Sink) -> Outcome;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare: unsafe extern "C" fn(abi::Str, Callback) -> bool,
}

/// Observe a successfully applied machine proposal. The transport will apply its validated
/// item changes in the same synchronous tick.
pub type CommitCallback = unsafe extern "C" fn(abi::WorldRef, Pos, u32, abi::Str, abi::Str);

#[repr(C)]
pub struct CommitTable {
    pub base: Table,
    pub on_commit: unsafe extern "C" fn(abi::Str, CommitCallback) -> bool,
}

pub trait ProcessingCommit {
    /// React to a successful machine preimage comparison. Callbacks must not reenter Create.
    fn committed(world: World<'_>, position: Pos, action: u32, before: &[u8], after: &[u8]);
}

#[derive(Clone, Copy)]
pub struct TransportCommit(&'static CommitTable);

pub fn require_commit() -> Result<TransportCommit, InterfaceUnavailable> {
    // SAFETY: the complete appended table is required.
    unsafe { services::require(NAME, VERSION) }.map(TransportCommit)
}

impl TransportCommit {
    pub fn on_commit<B: ProcessingCommit>(self, selector: &str) -> bool {
        unsafe extern "C" fn callback<B: ProcessingCommit>(
            world: abi::WorldRef,
            position: Pos,
            action: u32,
            before: abi::Str,
            after: abi::Str,
        ) {
            crate::guard("create transport commit", (), || {
                if let Some(world) = World::borrowed(world) {
                    // SAFETY: the owner lends both entity snapshots for this callback.
                    let (before, after) = unsafe { (before.bytes(), after.bytes()) };
                    B::committed(world, position, action, before, after);
                }
            });
        }
        // SAFETY: the selector is borrowed and the callback is static.
        unsafe { (self.0.on_commit)(selector.into(), callback::<B>) }
    }
}

/// V2 preserves the V1 layouts and supplies an isolated, synchronous recipe query.
pub type SmithingQuery =
    unsafe extern "C" fn(*mut std::ffi::c_void, abi::Str, abi::Str, abi::Str, abi::Sink) -> bool;

#[repr(C)]
pub struct InputV2 {
    pub base: Input,
    pub query_context: *mut std::ffi::c_void,
    pub smithing: SmithingQuery,
}

pub type CallbackV2 = unsafe extern "C" fn(*const InputV2, abi::Sink) -> Outcome;

#[repr(C)]
pub struct TableV2 {
    pub size: usize,
    pub declare: unsafe extern "C" fn(abi::Str, CallbackV2) -> bool,
}

pub struct OfferV2<'a> {
    pub base: Offer<'a>,
    query_context: *mut std::ffi::c_void,
    smithing: SmithingQuery,
}

impl OfferV2<'_> {
    /// Read-only vanilla smithing assembly. The context is valid only during
    /// this callback; no world or Create lock is exposed to the add-on.
    pub fn smithing_result(
        &self,
        template: &[u8],
        base: &[u8],
        addition: &[u8],
    ) -> Option<Vec<u8>> {
        let mut result = Vec::new();
        // SAFETY: the provider lends the context and function for this callback.
        unsafe {
            (self.smithing)(
                self.query_context,
                abi::Str::new(template),
                abi::Str::new(base),
                abi::Str::new(addition),
                crate::content::sink(&mut result),
            )
        }
        .then_some(result)
    }
}

pub enum ProposalV2 {
    Standard(Proposal),
    ConvertLocked {
        entity: Vec<u8>,
        consumed: u32,
        outputs: Vec<Vec<u8>>,
    },
}

pub type ProcessorV2 = fn(OfferV2<'_>) -> ProposalV2;
static PROCESSOR_V2: OnceLock<ProcessorV2> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct TransportV2(&'static TableV2);

pub fn require_v2() -> Result<TransportV2, InterfaceUnavailable> {
    // SAFETY: this is the immutable V2 service table.
    unsafe { services::require(NAME, VERSION_V2) }.map(TransportV2)
}

impl TransportV2 {
    pub fn declare_state(self, selector: &str, processor: ProcessorV2) -> bool {
        let previous = PROCESSOR_V2.get_or_init(|| processor);
        if !std::ptr::fn_addr_eq(*previous, processor) {
            return false;
        }
        // SAFETY: synchronous declaration of a process-lifetime function.
        unsafe { (self.0.declare)(abi::Str::from(selector), process_v2) }
    }
}

pub struct Offer<'a> {
    pub world_id: usize,
    pub position: Pos,
    pub state: u32,
    pub incarnation: u64,
    /// Signed speed after overload handling; zero for a nonkinetic processor.
    pub rpm: f32,
    /// False on arrival, true during subsequent processing of the held stack.
    pub held: bool,
    pub entity: &'a [u8],
    pub stack: &'a [u8],
}

pub enum Proposal {
    Pass,
    Hold {
        entity: Option<Vec<u8>>,
    },
    /// Replace the entire held stack in place (same item ID and count).
    Replace {
        entity: Vec<u8>,
        stack: Vec<u8>,
    },
    /// Consume exactly this many items and release outputs. Any remainder
    /// stays held for the next cycle.
    Convert {
        entity: Vec<u8>,
        consumed: u32,
        outputs: Vec<Vec<u8>>,
    },
}

pub type Processor = fn(Offer<'_>) -> Proposal;
static PROCESSOR: OnceLock<Processor> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct Transport(&'static Table);

pub fn require() -> Result<Transport, InterfaceUnavailable> {
    // SAFETY: this is the published immutable C table for NAME v1.
    unsafe { services::require(NAME, VERSION) }.map(Transport)
}

impl Transport {
    /// Declare each exact processor state before world load. One dispatcher
    /// per add-on; dispatch on Offer::state. The callback is a pure proposal:
    /// do not mutate the world, call back into Create's world/kinetic state,
    /// or retain borrowed data. The isolated sequenced assembly recipe query
    /// is explicitly safe here.
    pub fn declare_state(self, selector: &str, processor: Processor) -> bool {
        let previous = PROCESSOR.get_or_init(|| processor);
        if !std::ptr::fn_addr_eq(*previous, processor) {
            return false;
        }
        // SAFETY: selector and callback are valid for this synchronous registration.
        unsafe { (self.0.declare)(abi::Str::from(selector), process) }
    }
}

unsafe extern "C" fn process(input: *const Input, sink: abi::Sink) -> Outcome {
    let (Some(input), Some(processor)) = (unsafe { input.as_ref() }, PROCESSOR.get()) else {
        return Outcome::default();
    };
    // SAFETY: the provider lends both saved compounds for this callback only.
    let proposal = catch_unwind(|| {
        processor(Offer {
            world_id: input.world_id,
            position: input.position,
            state: input.state,
            incarnation: input.incarnation,
            rpm: input.rpm,
            held: input.held,
            entity: unsafe { input.entity.bytes() },
            stack: unsafe { input.stack.bytes() },
        })
    });
    let Ok(proposal) = proposal else {
        return Outcome::default();
    };
    emit(proposal, input.held, sink, false)
}

unsafe extern "C" fn process_v2(input: *const InputV2, sink: abi::Sink) -> Outcome {
    let (Some(input), Some(processor)) = (unsafe { input.as_ref() }, PROCESSOR_V2.get()) else {
        return Outcome::default();
    };
    let base = &input.base;
    let proposal = catch_unwind(|| {
        processor(OfferV2 {
            base: Offer {
                world_id: base.world_id,
                position: base.position,
                state: base.state,
                incarnation: base.incarnation,
                rpm: base.rpm,
                held: base.held,
                entity: unsafe { base.entity.bytes() },
                stack: unsafe { base.stack.bytes() },
            },
            query_context: input.query_context,
            smithing: input.smithing,
        })
    });
    match proposal {
        Ok(ProposalV2::Standard(p)) => emit(p, base.held, sink, false),
        Ok(ProposalV2::ConvertLocked {
            entity,
            consumed,
            outputs,
        }) => emit(
            Proposal::Convert {
                entity,
                consumed,
                outputs,
            },
            base.held,
            sink,
            true,
        ),
        Err(_) => Outcome::default(),
    }
}

fn emit(proposal: Proposal, held: bool, sink: abi::Sink, lock: bool) -> Outcome {
    let (action, consumed, entity, outputs) = match proposal {
        Proposal::Pass => return Outcome::default(),
        Proposal::Hold { entity } => (HOLD, 0, entity, Vec::new()),
        Proposal::Replace { entity, stack } => (REPLACE, 0, Some(entity), vec![stack]),
        Proposal::Convert {
            entity,
            consumed,
            outputs,
        } => (
            if lock { CONVERT_LOCKED } else { CONVERT },
            consumed,
            Some(entity),
            outputs,
        ),
    };
    if outputs.len() > MAX_OUTPUTS || (!held && action != HOLD) {
        return Outcome::default();
    }
    if let Some(entity) = entity {
        // SAFETY: provider copies each buffer before returning.
        unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&entity)) };
    }
    for (index, output) in outputs.iter().enumerate() {
        unsafe { (sink.put)(sink.ctx, index as u64 + 1, abi::Str::new(output)) };
    }
    Outcome { action, consumed }
}
