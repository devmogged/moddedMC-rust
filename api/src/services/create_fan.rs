//! Add-on fan recipe lookup. Create owns all timers and item mutations.
use crate::{InterfaceUnavailable, abi, services};

pub const NAME: &str = "create:fan_processing";
pub const VERSION: u32 = 1;
/// An add-on whose Java mixin executes alongside the base fan processing
/// pass advances the timer twice per tick, with only the custom pass
/// producing results.
pub const DOUBLE_TICK: u32 = 1;
/// Re-evaluate transported items whose processing timer reached -1.
pub const RETRY_TRANSPORT: u32 = 2;

/// A block registry ID (without state properties) and its still-fluid ID
/// (empty for non-liquid blocks, including waterlogged blocks) are lent.
pub type Valid = unsafe extern "C" fn(abi::Str, abi::Str) -> bool;
/// Query the first matching recipe for the catalyst and saved input stack.
/// On success sink key 0 contains a JSON array of Create processing results
/// (id, count, chance). No world mutation or retained borrowed data.
pub type Recipe = unsafe extern "C" fn(abi::Str, abi::Str, abi::Str, abi::Sink) -> bool;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare: unsafe extern "C" fn(abi::Str, i32, u32, Valid, Recipe) -> bool,
}

pub fn require() -> Result<&'static Table, InterfaceUnavailable> {
    // SAFETY: this is the immutable published C table for NAME v1.
    unsafe { services::require(NAME, VERSION) }
}
