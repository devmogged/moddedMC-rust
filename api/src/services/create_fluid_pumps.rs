//! Cross-DLL pressure sources for non-kinetic Create-compatible pumps.
//!
//! The provider owns actual pipe topology, pressure and transport. An add-on
//! owns its power source, stored energy and block states. No Rust references
//! or allocator-owned objects cross the C ABI.

use crate::{InterfaceUnavailable, Pos, abi, content::World, services};

pub const NAME: &str = "create:fluid_pumps";
pub const VERSION: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Placement {
    pub facing: u8,
    pub waterlogged: bool,
}

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare_state: unsafe extern "C" fn(abi::Str, u8, bool) -> bool,
    pub placement: unsafe extern "C" fn(abi::WorldRef, Pos, u8, bool, *mut Placement) -> bool,
    pub set_speed: unsafe extern "C" fn(abi::WorldRef, Pos, f32) -> bool,
    pub remove: unsafe extern "C" fn(abi::WorldRef, Pos) -> bool,
}

#[derive(Clone, Copy)]
pub struct Pumps(&'static Table);

pub fn require() -> Result<Pumps, InterfaceUnavailable> {
    // SAFETY: the name/version identify this immutable C table.
    unsafe { services::require(NAME, VERSION) }.map(Pumps)
}

impl Pumps {
    /// Declare every exact pump state during mod registration, before the
    /// first world starts. Faces use down/up/north/south/west/east (0..=5).
    pub fn declare_state(self, selector: &str, facing: u8, waterlogged: bool) -> bool {
        // SAFETY: the selector is borrowed only for this synchronous call.
        unsafe { (self.0.declare_state)(abi::Str::from(selector), facing, waterlogged) }
    }

    /// Apply Create's actual pump placement rule against loaded pipe geometry.
    pub fn placement(self, world: World<'_>, pos: Pos, look: u8, sneak: bool) -> Option<Placement> {
        let mut result = Placement::default();
        // SAFETY: world and output are valid for this synchronous callback.
        unsafe { (self.0.placement)(world.raw(), pos, look, sneak, &raw mut result) }
            .then_some(result)
    }

    /// Set absolute pump RPM for a live declared block entity. Zero stops
    /// pressure but preserves the pump's topology. Re-publish after load or
    /// state/energy changes. No shaft, stress or generated rotation is added.
    pub fn set_speed(self, world: World<'_>, pos: Pos, rpm: f32) -> bool {
        // SAFETY: the world is borrowed for the call.
        unsafe { (self.0.set_speed)(world.raw(), pos, rpm) }
    }

    /// Forget a source on physical removal or chunk unload.
    pub fn remove(self, world: World<'_>, pos: Pos) -> bool {
        // SAFETY: the world is borrowed for the call.
        unsafe { (self.0.remove)(world.raw(), pos) }
    }
}
