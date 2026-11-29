//! Synchronous Create polishing using the existing timed item-use ABI.
use crate::{InterfaceUnavailable, abi, services};

pub const NAME: &str = "create:polishing";
pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub item_use: abi::ItemUseFn,
}

pub fn require() -> Result<&'static Table, InterfaceUnavailable> {
    // SAFETY: this is the published immutable v1 service layout.
    unsafe { services::require(NAME, VERSION) }
}
