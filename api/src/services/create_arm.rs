//! Deposit-only interaction points for Create's Mechanical Arm.
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};

use crate::{InterfaceUnavailable, Pos, abi, content::World, services};

pub const NAME: &str = "create:arm_deposit";
pub const VERSION: u32 = 1;

/// Return the number of input items consumed. Sink key zero is an optional
/// complete replacement stack for the claw when the entire input was consumed.
pub type Callback = unsafe extern "C" fn(abi::WorldRef, Pos, abi::Str, bool, abi::Sink) -> u32;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare_state: unsafe extern "C" fn(abi::Str, Callback) -> bool,
}

pub struct Deposit {
    pub consumed: u32,
    pub replacement: Option<Vec<u8>>,
}

pub type Handler = fn(World<'_>, Pos, &[u8], bool) -> Option<Deposit>;
static HANDLER: OnceLock<Handler> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct ArmDeposits(&'static Table);

pub fn require() -> Result<ArmDeposits, InterfaceUnavailable> {
    crate::content::require()?;
    // SAFETY: this is the immutable table published under NAME v1.
    unsafe { services::require(NAME, VERSION) }.map(ArmDeposits)
}

impl ArmDeposits {
    /// Declare each exact point state during registration. States of the same
    /// block share a saved point identity. One dispatcher per add-on.
    ///
    /// The handler owns its world transaction. Simulation must not mutate the
    /// world or input. Return None on rejection, including any failed commit.
    /// Preserve all stack components in replacements. If only part of the
    /// input is consumed, the handler must deliver any container remainder
    /// itself; Create retains the untouched residual input in the claw.
    /// Never call back into Create's locked world/kinetic state.
    pub fn declare_state(self, selector: &str, handler: Handler) -> bool {
        if !std::ptr::fn_addr_eq(*HANDLER.get_or_init(|| handler), handler) {
            return false;
        }
        // SAFETY: selector and callback are live for synchronous registration.
        unsafe { (self.0.declare_state)(abi::Str::from(selector), deposit) }
    }
}

/// # Safety
/// Callback must implement this service's v1 contract; world and sink must be
/// live for the entire synchronous call.
pub unsafe fn invoke(
    callback: Callback,
    world: World<'_>,
    pos: Pos,
    stack: &[u8],
    simulate: bool,
    sink: abi::Sink,
) -> u32 {
    // SAFETY: caller supplies the registered callback and live borrowed inputs.
    unsafe { callback(world.raw(), pos, abi::Str::new(stack), simulate, sink) }
}

unsafe extern "C" fn deposit(
    raw_world: abi::WorldRef,
    pos: Pos,
    stack: abi::Str,
    simulate: bool,
    sink: abi::Sink,
) -> u32 {
    let (Some(world), Some(handler)) = (World::borrowed(raw_world), HANDLER.get()) else {
        return 0;
    };
    if raw_world.is_null() {
        return 0;
    }
    // SAFETY: provider lends the stack for this synchronous call.
    let Ok(Some(result)) = catch_unwind(AssertUnwindSafe(|| {
        handler(world, pos, unsafe { stack.bytes() }, simulate)
    })) else {
        return 0;
    };
    if result.consumed == 0 {
        return 0;
    }
    if let Some(bytes) = result.replacement {
        // SAFETY: provider copies the borrowed bytes synchronously.
        unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&bytes)) };
    }
    result.consumed
}
