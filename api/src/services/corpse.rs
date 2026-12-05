//! Optional corpse provider for non-player deaths.
use crate::{
    InterfaceUnavailable, RegistrationError, Registry, abi, content::World, entities::Entity,
    services,
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};

pub const NAME: &str = "corpse:mob_death";
pub const VERSION: u32 = 1;

/// Slots 0..35 are inventory, 36..39 armor, 40 offhand.
/// Negative slots are additional inventory. All stacks are complete saved NBT.
#[repr(C)]
pub struct DropStack {
    pub slot: i32,
    pub stack: abi::Str,
}

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub capture:
        unsafe extern "C" fn(abi::WorldRef, abi::EntityRef, *const DropStack, usize) -> bool,
}

type Capture = fn(World<'_>, Entity<'_>, &[(i32, &[u8])]) -> bool;
static CAPTURE: OnceLock<Capture> = OnceLock::new();
static TABLE: Table = Table {
    size: std::mem::size_of::<Table>(),
    capture,
};

/// Publish a provider. Return true only once all offered items are durably
/// owned by the provider; false leaves responsibility with the caller.
pub fn publish(reg: &mut Registry<'_>, handler: Capture) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    if !std::ptr::fn_addr_eq(*CAPTURE.get_or_init(|| handler), handler) {
        return Err(RegistrationError::InvalidDefinition);
    }
    // SAFETY: immutable process-lifetime table with the documented v1 layout.
    unsafe { host.publish(reg, NAME, VERSION, (&raw const TABLE).cast()) }
}

pub fn require() -> Result<&'static Table, InterfaceUnavailable> {
    // SAFETY: exact immutable table published under NAME v1.
    unsafe { services::require(NAME, VERSION) }
}

impl Table {
    pub fn offer(&self, world: World<'_>, entity: Entity<'_>, items: &[(i32, Vec<u8>)]) -> bool {
        let drops: Vec<_> = items
            .iter()
            .map(|(slot, bytes)| DropStack {
                slot: *slot,
                stack: abi::Str::new(bytes),
            })
            .collect();
        // SAFETY: all handles and the stack descriptors are borrowed for this synchronous call.
        unsafe { (self.capture)(world.raw(), entity.raw(), drops.as_ptr(), drops.len()) }
    }
}

unsafe extern "C" fn capture(
    world: abi::WorldRef,
    entity: abi::EntityRef,
    drops: *const DropStack,
    len: usize,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        let (Some(world), Some(entity), Some(handler)) = (
            World::borrowed(world),
            Entity::borrowed(entity),
            CAPTURE.get(),
        ) else {
            return false;
        };
        if len > 1024 || (len != 0 && drops.is_null()) {
            return false;
        }
        // SAFETY: the caller lends len descriptors and their stack bytes for this call.
        let drops = if len == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(drops, len) }
        };
        let items: Vec<_> = drops
            .iter()
            .map(|drop| (drop.slot, unsafe { drop.stack.bytes() }))
            .collect();
        handler(world, entity, &items)
    }))
    .unwrap_or(false)
}
