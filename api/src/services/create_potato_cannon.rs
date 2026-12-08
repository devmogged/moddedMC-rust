//! Data-driven Potato Cannon block impact actions supplied by add-ons.

use std::ffi::c_void;

use crate::{InterfacePrefix, Pos, abi, content::World};

pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Table {
    pub size: usize,
    /// Emit the replacement inventory stack at key zero and one projectile stack at key one.
    /// Both stacks use canonical stack NBT. An empty replacement consumes the original stack.
    pub prepare: unsafe extern "C" fn(abi::Str, abi::Sink) -> bool,
    /// Return true when the action handles the impact and suppresses recovery.
    pub hit: unsafe extern "C" fn(abi::WorldRef, Pos, u8, abi::Str) -> bool,
}

#[derive(Clone, Copy)]
pub struct BlockAction(&'static Table);

pub fn for_action(id: &str) -> Option<BlockAction> {
    let (owner, action) = id.split_once(':')?;
    let name = format!("{owner}:potato_cannon_action/{action}");
    // SAFETY: this service namespace and version publish an immutable Table.
    let table = unsafe { InterfacePrefix::<Table>::lookup(&name, VERSION, size_of::<Table>())? };
    // SAFETY: lookup checked the complete table size and registration owns its lifetime.
    Some(BlockAction(unsafe { &*table.ptr }))
}

impl BlockAction {
    pub fn prepare(self, original: &[u8]) -> Option<[Vec<u8>; 2]> {
        unsafe extern "C" fn collect(ctx: *mut c_void, key: u64, stack: abi::Str) {
            if key > 1 || stack.len > abi::MAX_STACK_BYTES || (stack.len > 0 && stack.ptr.is_null())
            {
                return;
            }
            // SAFETY: the two output slots belong to the synchronous caller.
            let output = unsafe { &mut *ctx.cast::<[Option<Vec<u8>>; 2]>() };
            // SAFETY: the provider lends this byte range during the sink call.
            output[key as usize] = Some(unsafe { stack.bytes() }.to_vec());
        }

        let mut output: [Option<Vec<u8>>; 2] = [None, None];
        let sink = abi::Sink {
            ctx: (&raw mut output).cast(),
            put: collect,
        };
        // SAFETY: the registered callback borrows the original bytes and sink for this call.
        if !unsafe { (self.0.prepare)(abi::Str::new(original), sink) } {
            return None;
        }
        let [replacement, projectile] = output;
        Some([replacement?, projectile?])
    }

    pub fn hit(self, world: World<'_>, position: Pos, face: u8, projectile: &[u8]) -> bool {
        // SAFETY: the registered callback borrows the world and projectile for this call.
        unsafe { (self.0.hit)(world.raw(), position, face, abi::Str::new(projectile)) }
    }
}
