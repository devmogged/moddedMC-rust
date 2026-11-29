//! External controllers for Create's rotating contraptions.
//! The provider owns the moved blocks, collision and persistence; the caller
//! owns its electrical or other control logic. All calls borrow a live world.
use crate::{InterfaceUnavailable, Pos, abi, content::World, services};

pub const NAME: &str = "create:bearings";
pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub assemble: unsafe extern "C" fn(abi::WorldRef, Pos, u8) -> bool,
    pub rotate: unsafe extern "C" fn(abi::WorldRef, Pos, f32, *mut f32) -> bool,
    pub disassemble: unsafe extern "C" fn(abi::WorldRef, Pos, f32) -> bool,
    pub read: unsafe extern "C" fn(abi::WorldRef, Pos, *mut f32) -> bool,
    pub detach: unsafe extern "C" fn(abi::WorldRef, Pos, u64, bool) -> bool,
}

#[derive(Clone, Copy)]
pub struct Bearings(&'static Table);

pub fn require() -> Result<Bearings, InterfaceUnavailable> {
    // SAFETY: the service name and version identify this C layout.
    unsafe { services::require(NAME, VERSION) }.map(Bearings)
}

impl Bearings {
    /// Release only the specified controller incarnation on unload or removal.
    pub fn detach(self, world: World<'_>, pos: Pos, incarnation: u64, unload: bool) -> bool {
        // SAFETY: the world is borrowed for this synchronous call.
        unsafe { (self.0.detach)(world.raw(), pos, incarnation, unload) }
    }
    /// Assemble from the face adjacent to the controller.
    pub fn assemble(self, world: World<'_>, pos: Pos, facing: u8) -> bool {
        facing < 6 && unsafe { (self.0.assemble)(world.raw(), pos, facing) }
    }

    /// Request an absolute angle; return the actual angle after collision checks.
    pub fn rotate(self, world: World<'_>, pos: Pos, angle: f32) -> Option<f32> {
        let mut actual = 0.0;
        (angle.is_finite() && unsafe { (self.0.rotate)(world.raw(), pos, angle, &raw mut actual) })
            .then_some(actual)
    }

    /// Place the structure at the requested angle. Failure retains ownership.
    pub fn disassemble(self, world: World<'_>, pos: Pos, angle: f32) -> bool {
        angle.is_finite() && unsafe { (self.0.disassemble)(world.raw(), pos, angle) }
    }

    /// Read the current angle of an assembled, live controller.
    pub fn read(self, world: World<'_>, pos: Pos) -> Option<f32> {
        let mut actual = 0.0;
        unsafe { (self.0.read)(world.raw(), pos, &raw mut actual) }.then_some(actual)
    }
}
