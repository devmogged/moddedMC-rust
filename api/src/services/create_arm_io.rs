//! Bidirectional Mechanical Arm points with guarded machine proposals.
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};

use crate::{InterfaceUnavailable, abi, content::UNLOADED_STATE, services};

pub const NAME: &str = "create:arm_io";
pub const VERSION: u32 = 1;

/// Sink key 0 is replacement machine NBT; key 1 is optional returned stack.
/// Return the proposed destination state, or UNLOADED_STATE on rejection.
pub type InsertCallback = unsafe extern "C" fn(u32, abi::Str, abi::Str, abi::Sink) -> u32;
/// Sink key 0 is replacement machine NBT; key 1 is the extracted stack.
pub type ExtractCallback = unsafe extern "C" fn(u32, abi::Str, abi::Sink) -> bool;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare_state: unsafe extern "C" fn(abi::Str, InsertCallback, ExtractCallback) -> bool,
}

pub struct Insertion {
    pub state: u32,
    pub entity: Vec<u8>,
    pub returned: Option<Vec<u8>>,
}

pub type Inserter = fn(u32, &[u8], &[u8]) -> Option<Insertion>;
pub type Extractor = fn(u32, &[u8]) -> Option<(Vec<u8>, Vec<u8>)>;
static HANDLERS: OnceLock<(Inserter, Extractor)> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct ArmIo(&'static Table);

pub fn require() -> Result<ArmIo, InterfaceUnavailable> {
    // SAFETY: this is the immutable table published under NAME v1.
    unsafe { services::require(NAME, VERSION) }.map(ArmIo)
}

impl ArmIo {
    /// Declare every exact machine state during registration. One dispatcher
    /// pair per add-on. Both callbacks are pure proposals, including when
    /// actually committing: Create owns the guarded world update.
    ///
    /// Insertion consumes exactly one item; if returning a container, accept
    /// only a single-item offer. Destination must be a declared state of the
    /// same block. Extraction returns (one exact item, complete entity NBT).
    /// Keep the original entity id, coordinates and unrelated fields.
    pub fn declare_state(self, selector: &str, insert: Inserter, extract: Extractor) -> bool {
        let &(old_insert, old_extract) = HANDLERS.get_or_init(|| (insert, extract));
        if !std::ptr::fn_addr_eq(old_insert, insert) || !std::ptr::fn_addr_eq(old_extract, extract)
        {
            return false;
        }
        // SAFETY: borrowed selector and process-lifetime trampolines.
        unsafe { (self.0.declare_state)(abi::Str::from(selector), propose_insert, propose_extract) }
    }
}

unsafe extern "C" fn propose_insert(
    state: u32,
    entity: abi::Str,
    stack: abi::Str,
    sink: abi::Sink,
) -> u32 {
    let Some((insert, _)) = HANDLERS.get() else {
        return UNLOADED_STATE;
    };
    // SAFETY: the provider lends both NBT inputs for this callback only.
    let Ok(Some(next)) = catch_unwind(AssertUnwindSafe(|| {
        insert(state, unsafe { entity.bytes() }, unsafe { stack.bytes() })
    })) else {
        return UNLOADED_STATE;
    };
    // SAFETY: provider copies borrowed output bytes synchronously.
    unsafe {
        (sink.put)(sink.ctx, 0, abi::Str::new(&next.entity));
        if let Some(returned) = next.returned {
            (sink.put)(sink.ctx, 1, abi::Str::new(&returned));
        }
    }
    next.state
}

unsafe extern "C" fn propose_extract(state: u32, entity: abi::Str, sink: abi::Sink) -> bool {
    let Some((_, extract)) = HANDLERS.get() else {
        return false;
    };
    // SAFETY: provider lends saved NBT for this synchronous callback.
    let Ok(Some((item, next))) = catch_unwind(AssertUnwindSafe(|| {
        extract(state, unsafe { entity.bytes() })
    })) else {
        return false;
    };
    // SAFETY: provider copies borrowed output bytes synchronously.
    unsafe {
        (sink.put)(sink.ctx, 0, abi::Str::new(&next));
        (sink.put)(sink.ctx, 1, abi::Str::new(&item));
    }
    true
}
