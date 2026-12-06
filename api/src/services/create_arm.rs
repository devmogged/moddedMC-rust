//! Add-on interaction points for Create's Mechanical Arm.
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

pub type TakeCallback = unsafe extern "C" fn(abi::WorldRef, Pos, u32, abi::Str, abi::Sink) -> bool;

#[repr(C)]
pub struct TransferTable {
    pub base: Table,
    pub declare_transfer: unsafe extern "C" fn(abi::Str, Callback, TakeCallback) -> bool,
}

pub struct Deposit {
    pub consumed: u32,
    pub replacement: Option<Vec<u8>>,
}

pub type Handler = fn(World<'_>, Pos, &[u8], bool) -> Option<Deposit>;
pub type TakeHandler = fn(World<'_>, Pos, u32, Option<&[u8]>) -> Option<Vec<u8>>;
static HANDLER: OnceLock<Handler> = OnceLock::new();
static TAKE: OnceLock<TakeHandler> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct ArmDeposits(&'static Table);

#[derive(Clone, Copy)]
pub struct ArmTransfers(&'static TransferTable);

pub fn require() -> Result<ArmDeposits, InterfaceUnavailable> {
    crate::content::require()?;
    // SAFETY: this is the immutable table published under NAME v1.
    unsafe { services::require(NAME, VERSION) }.map(ArmDeposits)
}

pub fn require_transfers() -> Result<ArmTransfers, InterfaceUnavailable> {
    crate::content::require()?;
    // SAFETY: require checks the complete table size before exposing the added field.
    unsafe { services::require(NAME, VERSION) }.map(ArmTransfers)
}

impl ArmTransfers {
    /// An empty expected stack requests simulation. A real take must check item
    /// and components against the nonempty expected stack before mutating the world.
    pub fn declare_state(self, selector: &str, insert: Handler, take_from: TakeHandler) -> bool {
        if !std::ptr::fn_addr_eq(*HANDLER.get_or_init(|| insert), insert)
            || !std::ptr::fn_addr_eq(*TAKE.get_or_init(|| take_from), take_from)
        {
            return false;
        }
        // SAFETY: the selector is borrowed briefly and both trampolines are static.
        unsafe { (self.0.declare_transfer)(abi::Str::from(selector), deposit, take) }
    }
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

/// # Safety
/// Callback must be a registered take handler and the world and sink must live
/// for the entire synchronous call.
pub unsafe fn invoke_take(
    callback: TakeCallback,
    world: World<'_>,
    pos: Pos,
    amount: u32,
    expected: &[u8],
    sink: abi::Sink,
) -> bool {
    // SAFETY: caller supplies the registered callback and live borrowed inputs.
    unsafe { callback(world.raw(), pos, amount, abi::Str::new(expected), sink) }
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

unsafe extern "C" fn take(
    raw_world: abi::WorldRef,
    pos: Pos,
    amount: u32,
    expected: abi::Str,
    sink: abi::Sink,
) -> bool {
    let Some(handler) = TAKE.get() else {
        return false;
    };
    if amount == 0 || expected.len > abi::MAX_STACK_BYTES {
        return false;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the caller lends the world and expected stack for this synchronous take.
        unsafe {
            services::with_borrowed_world(raw_world, |world| {
                handler(
                    world,
                    pos,
                    amount,
                    (expected.len != 0).then(|| expected.bytes()),
                )
            })
        }
        .flatten()
    }));
    let Ok(Some(bytes)) = result else {
        return false;
    };
    // SAFETY: the caller copies this saved stack synchronously into its sink.
    unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&bytes)) };
    true
}
