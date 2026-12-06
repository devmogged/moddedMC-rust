//! Add-on plans for delivering a complete Create package into a custom machine.
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};

use crate::{InterfaceUnavailable, Pos, abi, content::World, services};

pub const NAME: &str = "create:package_unpack";
pub const VERSION: u32 = 1;

/// The callback reads the target snapshot and package payload and returns complete replacement
/// block-entity NBT at sink key zero. The payload contains ordered saved item stacks and an
/// optional crafting pattern. Only Create commits the source and destination together.
pub type Plan = unsafe extern "C" fn(abi::WorldRef, Pos, abi::Str, abi::Str, abi::Sink) -> bool;
/// Refresh the target's views after the package debit and target credit have committed.
pub type Applied = unsafe extern "C" fn(abi::WorldRef, Pos);

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare: unsafe extern "C" fn(abi::Str, Plan, Applied) -> bool,
}

pub type Planner = fn(World<'_>, Pos, &[u8], &[u8]) -> Option<Vec<u8>>;
pub type Observer = fn(World<'_>, Pos);
static HANDLERS: OnceLock<(Planner, Observer)> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct Unpackers(&'static Table);

pub fn require() -> Result<Unpackers, InterfaceUnavailable> {
    // SAFETY: the service publishes this immutable C table for the lifetime of the process.
    unsafe { services::require(NAME, VERSION) }.map(Unpackers)
}

impl Unpackers {
    /// Register a pure package planner and a post-commit observer for a custom block.
    pub fn declare(self, block: &str, plan: Planner, applied: Observer) -> bool {
        let &(old_plan, old_applied) = HANDLERS.get_or_init(|| (plan, applied));
        if !std::ptr::fn_addr_eq(old_plan, plan) || !std::ptr::fn_addr_eq(old_applied, applied) {
            return false;
        }
        // SAFETY: Create borrows the block name during registration and both trampolines are static.
        unsafe { (self.0.declare)(abi::Str::from(block), propose, observe) }
    }
}

/// # Safety
/// The caller supplies a live world, registered callback and synchronous sink.
pub unsafe fn plan(
    callback: Plan,
    world: World<'_>,
    pos: Pos,
    previous: &[u8],
    payload: &[u8],
    sink: abi::Sink,
) -> bool {
    // SAFETY: the caller guarantees the live borrows and uses the registered callback.
    unsafe {
        callback(
            world.raw(),
            pos,
            abi::Str::new(previous),
            abi::Str::new(payload),
            sink,
        )
    }
}

/// # Safety
/// The callback and world must remain valid through this call.
pub unsafe fn applied(callback: Applied, world: World<'_>, pos: Pos) {
    // SAFETY: the registered observer receives a live world for this call.
    unsafe { callback(world.raw(), pos) };
}

unsafe extern "C" fn propose(
    raw: abi::WorldRef,
    pos: Pos,
    previous: abi::Str,
    payload: abi::Str,
    sink: abi::Sink,
) -> bool {
    let Some((plan, _)) = HANDLERS.get() else {
        return false;
    };
    if !(1..=abi::MAX_BLOCK_ENTITY_BYTES).contains(&previous.len)
        || !(1..=abi::MAX_BLOCK_ENTITY_BYTES).contains(&payload.len)
    {
        return false;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Create borrows the world and the two NBT inputs for this callback.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                plan(world, pos, previous.bytes(), payload.bytes())
            })
        }
        .flatten()
    }));
    let Ok(Some(nbt)) = result else {
        return false;
    };
    if !(1..=abi::MAX_BLOCK_ENTITY_BYTES).contains(&nbt.len()) {
        return false;
    }
    // SAFETY: Create copies the replacement bytes before returning.
    unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&nbt)) };
    true
}

unsafe extern "C" fn observe(raw: abi::WorldRef, pos: Pos) {
    if let Some((_, applied)) = HANDLERS.get() {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: Create lends a live world until this post-commit notification returns.
            unsafe { services::with_borrowed_world(raw, |world| applied(world, pos)) };
        }));
    }
}
