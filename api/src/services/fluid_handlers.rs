//! Shared sided fluid handlers. Amounts are in millibuckets.
use crate::{Pos, abi};

/// Each sink call describes one tank, including empty tanks.
pub type TankVisit = unsafe extern "C" fn(*mut std::ffi::c_void, abi::Str, u32, u32);
pub type Query = unsafe extern "C" fn(abi::WorldRef, Pos, u8, *mut std::ffi::c_void, TankVisit) -> bool;
pub type Transfer = unsafe extern "C" fn(abi::WorldRef, Pos, u8, abi::Str, u32, bool, bool) -> u32;

pub const NAME: &str = "moddedmc:fluid_handlers";
pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare: unsafe extern "C" fn(abi::Reg, abi::Str, Query, Transfer) -> bool,
    pub query: Query,
    pub transfer: Transfer,
}
