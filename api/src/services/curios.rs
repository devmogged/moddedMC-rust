//! Worn accessory slots published by the Curios port.
use std::{
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};

use crate::{RegistrationError, Registry, abi, content::World, services};

pub const NAME: &str = "curios:accessories";
pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Table {
    pub size: usize,
    /// Emit each occupied slot of the slot type (for example `back`) worn by
    /// the player, keyed by slot index, as named-root saved stack NBT.
    pub equipped: unsafe extern "C" fn(abi::WorldRef, *const [u8; 16], abi::Str, abi::Sink) -> bool,
}

/// Occupied slots of one slot type, by index. None when the player has no such slot.
pub type Equipped = fn(World<'_>, &[u8; 16], &str) -> Option<Vec<(u32, Vec<u8>)>>;
static EQUIPPED: OnceLock<Equipped> = OnceLock::new();
static TABLE: Table = Table {
    size: size_of::<Table>(),
    equipped,
};

pub fn publish(reg: &mut Registry<'_>, handler: Equipped) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    if !std::ptr::fn_addr_eq(*EQUIPPED.get_or_init(|| handler), handler) {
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
        let (Some(world), Some(handler)) = (World::borrowed(world), EQUIPPED.get()) else {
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
