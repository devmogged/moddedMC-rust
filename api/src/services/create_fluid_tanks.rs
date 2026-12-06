//! Declarative single-tank endpoints in Create's fluid pipe network.
use crate::{InterfacePrefix, InterfaceUnavailable, abi};

pub const NAME: &str = "create:fluid_tanks";
pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare_state: unsafe extern "C" fn(abi::Str, u32, u8, abi::Str) -> bool,
    pub declare_multiblock: unsafe extern "C" fn(abi::Str, FluidFilter) -> bool,
}

/// Tests whether a fluid ID may enter the tank. The ID is borrowed for the call.
pub type FluidFilter = unsafe extern "C" fn(abi::Str) -> bool;
const MULTIBLOCK: usize = std::mem::offset_of!(Table, declare_multiblock);

#[derive(Clone, Copy)]
pub struct Tanks(InterfacePrefix<Table>);

pub fn require() -> Result<Tanks, InterfaceUnavailable> {
    // SAFETY: the name/version identify this process-lifetime C table.
    unsafe { InterfacePrefix::require(NAME, VERSION, MULTIBLOCK) }.map(Tanks)
}

impl Tanks {
    pub fn require_multiblock(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(MULTIBLOCK)
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "create:fluid_tanks.declare_multiblock",
                version: VERSION,
            })
    }

    /// Declare a family with Create's tank state schema and dimensions.
    ///
    /// # Safety
    /// The callback must accept a borrowed UTF-8 fluid ID and remain callable
    /// for the life of the mod. It may inspect data and must never mutate the tank.
    pub unsafe fn declare_multiblock(self, id: &str, accepts: FluidFilter) -> bool {
        let Some(table) = self.0.upto(MULTIBLOCK) else {
            return false;
        };
        // SAFETY: the appended field is present and the caller owns the callback.
        unsafe { ((&raw const (*table).declare_multiblock).read())(id.into(), accepts) }
    }

    /// Declare an exact state during registration. `field` is an NBT path
    /// to the Create tank-content compound, using dot-separated compound keys
    /// and optional list indexes (for example, `Tanks[0].TankContent` for
    /// `SmartFluidTankBehaviour.single`). The target compound stores
    /// `{Fluid:{id:string,amount:int,components:compound?}}`; a missing path
    /// or empty compound represents an empty tank. The provider changes only
    /// its `Fluid` member, preserving sibling data such as the lerped `Level`
    /// field, and commits through a guarded entity transaction. Capacity is
    /// in mB; face bits are down/up/north/south/west/east. All declared faces
    /// allow both insertion and extraction.
    pub fn declare_state(self, selector: &str, capacity: u32, faces: u8, field: &str) -> bool {
        // SAFETY: the strings are borrowed for this synchronous call.
        unsafe {
            ((&raw const (*self.0.ptr).declare_state).read())(
                abi::Str::from(selector),
                capacity,
                faces,
                abi::Str::from(field),
            )
        }
    }
}
