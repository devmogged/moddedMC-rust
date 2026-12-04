//! Native add-on block transformations and post-placement notifications.
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};

use crate::{InterfaceUnavailable, Pos, abi, content::World, services};

pub const NAME: &str = "create:contraption_hooks";
pub const VERSION: u32 = 1;
pub const REJECTED: u32 = u32::MAX;

#[repr(C)]
pub struct Input {
    pub state: u32,
    pub destination: Pos,
    /// X=0, Y=1, Z=2; right-handed quarter turns in 0..=3.
    pub axis: u8,
    pub turns: u8,
    pub nbt: abi::Str,
}

/// Return the replacement state and emit exactly one complete NBT compound at key zero.
pub type TransformCallback = unsafe extern "C" fn(*const Input, abi::Sink) -> u32;
/// All positions belong to the successfully placed body, excluding its controller.
pub type SettledCallback = unsafe extern "C" fn(abi::WorldRef, Pos, *const Pos, usize);

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare: unsafe extern "C" fn(abi::Str, TransformCallback, SettledCallback) -> bool,
}

pub struct Offer<'a> {
    pub state: u32,
    pub destination: Pos,
    pub axis: u8,
    pub turns: u8,
    pub nbt: &'a [u8],
}

pub struct Replacement {
    pub state: u32,
    pub nbt: Vec<u8>,
}

pub type Transform = fn(Offer<'_>) -> Option<Replacement>;
pub type Settled = fn(World<'_>, Pos, &[Pos]);
static CALLBACKS: OnceLock<(Transform, Settled)> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct Hooks(&'static Table);

pub fn require() -> Result<Hooks, InterfaceUnavailable> {
    // SAFETY: immutable process-lifetime v1 service table.
    unsafe { services::require(NAME, VERSION) }.map(Hooks)
}

impl Hooks {
    /// Declare a native block-entity ID before worlds load. One dispatcher pair
    /// per add-on. Transform is pure; settled may inspect/update the add-on's
    /// own world data but must not reenter Create. Never retain borrowed data.
    pub fn declare(self, block: &str, transform: Transform, settled: Settled) -> bool {
        let &(old_transform, old_settled) = CALLBACKS.get_or_init(|| (transform, settled));
        if !std::ptr::fn_addr_eq(old_transform, transform)
            || !std::ptr::fn_addr_eq(old_settled, settled)
        {
            return false;
        }
        // SAFETY: the block ID is lent synchronously; trampolines are permanent.
        unsafe { (self.0.declare)(abi::Str::from(block), propose, notify) }
    }
}

unsafe extern "C" fn propose(input: *const Input, sink: abi::Sink) -> u32 {
    // SAFETY: the provider lends the input and its bytes during the call.
    let (Some(input), Some(&(transform, _))) = (unsafe { input.as_ref() }, CALLBACKS.get()) else {
        return REJECTED;
    };
    let result = catch_unwind(|| {
        transform(Offer {
            state: input.state,
            destination: input.destination,
            axis: input.axis,
            turns: input.turns,
            // SAFETY: the provider lends this compound until the callback returns.
            nbt: unsafe { input.nbt.bytes() },
        })
    });
    let Ok(Some(replacement)) = result else {
        return REJECTED;
    };
    // SAFETY: the provider copies the output synchronously.
    unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&replacement.nbt)) };
    replacement.state
}

unsafe extern "C" fn notify(raw: abi::WorldRef, pos: Pos, positions: *const Pos, len: usize) {
    let Some(&(_, settled)) = CALLBACKS.get() else {
        return;
    };
    if positions.is_null() || len == 0 {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the provider lends a nonempty positions array and live world for this call.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                settled(world, pos, std::slice::from_raw_parts(positions, len));
            })
        };
    }));
}
