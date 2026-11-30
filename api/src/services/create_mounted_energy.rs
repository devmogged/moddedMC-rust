//! Declarative mounted FE storage using Create's contraption ownership.
use crate::{InterfaceUnavailable, Pos, abi, content::World, services};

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
    pub declare_interface: unsafe extern "C" fn(abi::Str) -> bool,
    pub transfer: unsafe extern "C" fn(abi::WorldRef, Pos, i32, bool, bool, *mut i32) -> bool,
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

    /// Declare a six-facing portable interface. Both ends must be the same block.
    pub fn declare_interface(self, block: &str) -> bool {
        unsafe { (self.0.declare_interface)(abi::Str::from(block)) }
    }

    /// Transfer from or into the live contraption at a connected stationary interface.
    pub fn transfer(
        self,
        world: World<'_>,
        pos: Pos,
        amount: i32,
        receive: bool,
        simulate: bool,
    ) -> i32 {
        let mut moved = 0;
        if amount > 0
            && unsafe {
                (self.0.transfer)(world.raw(), pos, amount, receive, simulate, &raw mut moved)
            }
        {
            moved
        } else {
            0
        }
    }
}
