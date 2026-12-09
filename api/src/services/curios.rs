//! Worn accessory slots published by the Curios port.
use std::{
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};

use crate::{RegistrationError, Registry, abi, content::World, services};

pub const NAME: &str = "curios:accessories";
pub const VERSION: u32 = 1;

/// Fields after `equipped` were appended within v1; check `size` before calling them.
#[repr(C)]
pub struct Table {
    pub size: usize,
    /// Emit each occupied slot of the slot type (for example `back`) worn by
    /// the player, keyed by slot index, as named-root saved stack NBT.
    pub equipped: unsafe extern "C" fn(abi::WorldRef, *const [u8; 16], abi::Str, abi::Sink) -> bool,
    /// Replace the stack at one slot index only if it still equals `expected`, and persist it.
    /// An empty replacement empties the slot.
    pub replace: unsafe extern "C" fn(
        abi::WorldRef,
        *const [u8; 16],
        abi::Str,
        u32,
        abi::Str,
        abi::Str,
    ) -> bool,
}

/// Occupied slots of one slot type, by index. None when the player has no such slot.
pub type Equipped = fn(World<'_>, &[u8; 16], &str) -> Option<Vec<(u32, Vec<u8>)>>;
/// Compare-and-swap one worn stack: player, slot type, index, expected and replacement bytes.
pub type Replace = fn(World<'_>, &[u8; 16], &str, u32, &[u8], &[u8]) -> bool;
static HANDLERS: OnceLock<(Equipped, Replace)> = OnceLock::new();
static TABLE: Table = Table {
    size: size_of::<Table>(),
    equipped,
    replace,
};

pub fn publish(
    reg: &mut Registry<'_>,
    equipped: Equipped,
    replace: Replace,
) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    let (e, r) = *HANDLERS.get_or_init(|| (equipped, replace));
    if !std::ptr::fn_addr_eq(e, equipped) || !std::ptr::fn_addr_eq(r, replace) {
        return Err(RegistrationError::InvalidDefinition);
    }
    // SAFETY: immutable process-lifetime table with the documented v1 layout.
    unsafe { host.publish(reg, NAME, VERSION, (&raw const TABLE).cast()) }
}

/// The provider, when Curios is installed. Safe to call after startup from any callback.
pub fn lookup() -> Option<&'static Table> {
    // SAFETY: exact immutable table published under NAME v1.
    unsafe { services::require(NAME, VERSION) }.ok()
}

impl Table {
    pub fn equipped(&self, world: World<'_>, player: &[u8; 16], slot: &str) -> Vec<(u32, Vec<u8>)> {
        let mut out: Vec<(u32, Vec<u8>)> = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut out).cast(),
            put: collect,
        };
        // SAFETY: the world, UUID, slot name and sink are borrowed for this synchronous call.
        if unsafe { (self.equipped)(world.raw(), player, abi::Str::new(slot.as_bytes()), sink) } {
            out
        } else {
            Vec::new()
        }
    }

    /// False when the stack changed since `expected` was read, or the provider predates `replace`.
    pub fn replace(
        &self,
        world: World<'_>,
        player: &[u8; 16],
        slot: &str,
        index: u32,
        expected: &[u8],
        replacement: &[u8],
    ) -> bool {
        if self.size < std::mem::offset_of!(Table, replace) + size_of::<usize>() {
            return false;
        }
        // SAFETY: every argument is borrowed for this synchronous call.
        unsafe {
            (self.replace)(
                world.raw(),
                player,
                abi::Str::new(slot.as_bytes()),
                index,
                abi::Str::new(expected),
                abi::Str::new(replacement),
            )
        }
    }
}

unsafe extern "C" fn collect(ctx: *mut c_void, key: u64, value: abi::Str) {
    // SAFETY: ctx is the Vec lent by `Table::equipped` and value is borrowed for this call.
    let out = unsafe { &mut *ctx.cast::<Vec<(u32, Vec<u8>)>>() };
    if let Ok(index) = u32::try_from(key) {
        // SAFETY: the provider keeps the stack bytes alive for this call.
        out.push((index, unsafe { value.bytes() }.to_vec()));
    }
}

unsafe extern "C" fn equipped(
    world: abi::WorldRef,
    player: *const [u8; 16],
    slot: abi::Str,
    sink: abi::Sink,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        let (Some(world), Some((handler, _))) = (World::borrowed(world), HANDLERS.get()) else {
            return false;
        };
        // SAFETY: the caller lends the UUID and slot name for this call.
        let (Some(player), slot) = (unsafe { player.as_ref() }, unsafe { slot.str() }) else {
            return false;
        };
        let Some(stacks) = handler(world, player, slot) else {
            return false;
        };
        for (index, stack) in stacks {
            // SAFETY: the sink is live for this call and the stack bytes outlive the put.
            unsafe { (sink.put)(sink.ctx, u64::from(index), abi::Str::new(&stack)) };
        }
        true
    }))
    .unwrap_or(false)
}

unsafe extern "C" fn replace(
    world: abi::WorldRef,
    player: *const [u8; 16],
    slot: abi::Str,
    index: u32,
    expected: abi::Str,
    replacement: abi::Str,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        let (Some(world), Some((_, handler))) = (World::borrowed(world), HANDLERS.get()) else {
            return false;
        };
        // SAFETY: the caller lends the UUID for this call.
        let Some(player) = (unsafe { player.as_ref() }) else {
            return false;
        };
        // SAFETY: the caller lends the slot name and both stacks for this call.
        let (slot, expected, replacement) =
            unsafe { (slot.str(), expected.bytes(), replacement.bytes()) };
        handler(world, player, slot, index, expected, replacement)
    }))
    .unwrap_or(false)
}
