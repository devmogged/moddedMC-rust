//! Optional heat resolution for Farmer's Delight cookware.
use crate::{InterfaceUnavailable, services};

pub const NAME: &str = "farmersdelight:heat";
pub const VERSION: u32 = 1;

/// Return -1 for an unrecognized state, 0 for cold, or the positive cooking ticks per tick.
pub type Source = extern "C" fn(u32) -> i8;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub register_source: extern "C" fn(Source) -> bool,
}

#[derive(Clone, Copy)]
pub struct Heat(&'static Table);

pub fn require() -> Result<Heat, InterfaceUnavailable> {
    // SAFETY: NAME and VERSION identify the immutable C table above.
    unsafe { services::require(NAME, VERSION) }.map(Heat)
}

impl Heat {
    /// Register a read-only heat resolver for tagged heat sources.
    pub fn register_source(self, source: Source) -> bool {
        (self.0.register_source)(source)
    }
}
