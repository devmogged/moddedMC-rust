//! Declarative single-tank endpoints in Create's fluid pipe network.
use crate::{InterfaceUnavailable, abi, services};

pub const NAME: &str = "create:fluid_tanks";
pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare_state: unsafe extern "C" fn(abi::Str, u32, u8, abi::Str) -> bool,
}

#[derive(Clone, Copy)]
pub struct Tanks(&'static Table);

pub fn require() -> Result<Tanks, InterfaceUnavailable> {
    // SAFETY: the name/version identify this process-lifetime C table.
    unsafe { services::require(NAME, VERSION) }.map(Tanks)
}

impl Tanks {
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
            (self.0.declare_state)(
                abi::Str::from(selector),
                capacity,
                faces,
                abi::Str::from(field),
            )
        }
    }
}
