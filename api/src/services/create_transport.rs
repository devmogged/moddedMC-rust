//! Versioned belt/depot processing for independent Create add-ons.
//! The processor proposes changes to the machine and the transported stack.
//! Create owns transport and checks the saved machine preimage before applying them.
use std::{panic::catch_unwind, sync::OnceLock};

use crate::{InterfaceUnavailable, Pos, abi, services};

pub const NAME: &str = "create:transport_processing";
pub const VERSION: u32 = 1;
pub const PASS: u32 = 0;
pub const HOLD: u32 = 1;
pub const REPLACE: u32 = 2;
pub const CONVERT: u32 = 3;
pub const MAX_OUTPUTS: usize = 16;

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
    let (action, consumed, entity, outputs) = match proposal {
        Proposal::Pass => return Outcome::default(),
        Proposal::Hold { entity } => (HOLD, 0, entity, Vec::new()),
        Proposal::Replace { entity, stack } => (REPLACE, 0, Some(entity), vec![stack]),
        Proposal::Convert {
            entity,
            consumed,
            outputs,
        } => (CONVERT, consumed, Some(entity), outputs),
    };
    if outputs.len() > MAX_OUTPUTS || (!input.held && action != HOLD) {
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
