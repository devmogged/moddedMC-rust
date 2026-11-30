//! Declarative mounted FE storage using Create's contraption ownership.
use crate::{InterfaceUnavailable, abi, services};

pub const NAME: &str = "create:mounted_energy";
pub const VERSION: u32 = 1;

/// Upright square multiblock. Saved controllers use Size, Height,
/// EnergyCapacity and EnergyContent.energy; members use Controller (int[3]).
/// Block states have exact bottom/top boolean properties.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StorageSpec {
    pub capacity_per_block: i32,
    pub max_width: u8,
    pub max_height: u8,
}

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare_storage: unsafe extern "C" fn(abi::Str, StorageSpec) -> bool,
}

#[derive(Clone, Copy)]
pub struct MountedEnergy(&'static Table);

pub fn require() -> Result<MountedEnergy, InterfaceUnavailable> {
    // SAFETY: immutable service table for NAME v1.
    unsafe { services::require(NAME, VERSION) }.map(MountedEnergy)
}

impl MountedEnergy {
    /// Declare during registration. Create owns capture and restoration of
    /// complete groups, never a second independent copy of the energy.
    pub fn declare_storage(self, block: &str, spec: StorageSpec) -> bool {
        // SAFETY: the string is borrowed for this synchronous call.
        unsafe { (self.0.declare_storage)(abi::Str::from(block), spec) }
    }
}
