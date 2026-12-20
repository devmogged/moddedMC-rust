//! Create's cross-mod kinetic network service. No Create or engine Rust types
//! cross this boundary.

use crate::{InterfaceUnavailable, Pos, abi, content::World, services};

pub const NAME: &str = "create:kinetics";
pub const VERSION: u32 = 1;
pub const STRESS_RULES: &str = "create:kinetic_stress_rules";

/// Independent, boot-time rule for inherited Create stress effects. This does not
/// change v1's raw demand, capacity, speed or shaft geometry.
#[repr(C)]
pub struct StressRules {
    pub size: usize,
    pub enabled: bool,
}

pub fn stress_enabled() -> Result<bool, InterfaceUnavailable> {
    // SAFETY: STRESS_RULES v1 is this exact immutable process-lifetime C table.
    unsafe { services::require::<StressRules>(STRESS_RULES, VERSION) }.map(|rules| rules.enabled)
}

/// Original HorizontalKineticBlock placement: only opposed shafts on one
/// horizontal axis may nominate a side. Catnip enumerates vanilla 2D data
/// values (south, west, north, east), retaining the last eligible direction.
/// A block at that neighbor must expose a shaft *toward* the new block.
pub fn preferred_horizontal_shaft(connects: impl FnMut(u8) -> bool) -> Option<u8> {
    preferred_shaft([3, 4, 2, 5], connects)
}

fn preferred_shaft(
    order: impl IntoIterator<Item = u8>,
    mut connects: impl FnMut(u8) -> bool,
) -> Option<u8> {
    let mut result: Option<u8> = None;
    for face in order {
        if !connects(face) {
            continue;
        }
        if result.is_some_and(|old| old / 2 != face / 2) {
            return None;
        }
        result = Some(face);
    }
    result
}

/// Apply the source registration's placement rule to incoming shaft faces.
/// Horizontal look is required for horizontal blocks; raw face values use the
/// native down/up/north/south/west/east encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FacingPlacement {
    /// Uses the preferred shaft (the forward-facing motor variants).
    Toward,
    /// Uses the opposite of the preferred shaft (ordinary directional base).
    Away,
    /// Uses only horizontal shafts, ignores sneak and faces away from its drive.
    HorizontalAway,
}

impl FacingPlacement {
    pub fn facing(self, look: u8, sneak: bool, connects: impl FnMut(u8) -> bool) -> u8 {
        match self {
            Self::HorizontalAway => preferred_horizontal_shaft(connects).unwrap_or(look) ^ 1,
            _ if sneak => look,
            Self::Toward => preferred_shaft(0..6, connects).unwrap_or(look ^ 1),
            Self::Away => preferred_shaft(0..6, connects).unwrap_or(look) ^ 1,
        }
    }
}

/// A shaft connection on a block. Axes are X=0, Y=1, Z=2; face bits are
/// down, up, north, south, west, east (bits 0 through 5).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drive {
    pub axis: u8,
    pub shaft_faces: u8,
    pub generator: bool,
    /// Already signed in Create's world-axis convention; not a scroll value.
    pub generated_rpm: f32,
    /// Stress capacity per absolute generated RPM.
    pub capacity: f32,
    /// Stress impact per absolute theoretical RPM.
    pub impact: f32,
}

impl Drive {
    pub const fn generator(axis: u8, shaft_faces: u8, rpm: f32, capacity: f32) -> Self {
        Self {
            axis,
            shaft_faces,
            generator: true,
            generated_rpm: rpm,
            capacity,
            impact: 0.0,
        }
    }

    pub const fn consumer(axis: u8, shaft_faces: u8, impact: f32) -> Self {
        Self {
            axis,
            shaft_faces,
            generator: false,
            generated_rpm: 0.0,
            capacity: 0.0,
            impact,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    /// Effective speed, zero when overstressed.
    pub rpm: f32,
    pub theoretical_rpm: f32,
    pub stress: f32,
    pub capacity: f32,
    pub overstressed: bool,
}

/// Version 1. Provider retains no world pointer beyond a call. All callbacks
/// must be made on the synchronous host world callback thread.
#[repr(C)]
pub struct Table {
    pub size: usize,
    pub register: unsafe extern "C" fn(abi::WorldRef, Pos, Drive, bool) -> bool,
    pub update: unsafe extern "C" fn(abi::WorldRef, Pos, Drive) -> bool,
    pub detach: unsafe extern "C" fn(abi::WorldRef, Pos, bool) -> bool,
    pub read: unsafe extern "C" fn(abi::WorldRef, Pos, *mut Reading) -> bool,
    pub shaft_faces: unsafe extern "C" fn(abi::WorldRef, Pos) -> u8,
}

#[derive(Clone, Copy)]
pub struct Kinetics(&'static Table);

/// Declare a package dependency on `create` so the provider registers first.
pub fn require() -> Result<Kinetics, InterfaceUnavailable> {
    // SAFETY: NAME and VERSION identify the complete immutable C table above.
    unsafe { services::require(NAME, VERSION) }.map(Kinetics)
}

impl Kinetics {
    /// Register an add-on custom block entity. Use restore=true only for
    /// LOADED, not a newly placed block. Re-register after each chunk load.
    pub fn register(self, world: World<'_>, pos: Pos, drive: Drive, restore: bool) -> bool {
        // SAFETY: the world is borrowed and valid during the call.
        unsafe { (self.0.register)(world.raw(), pos, drive, restore) }
    }

    /// Change speed or stress without replacing the node; geometry must match
    /// registration. Use detach+register for an axis/shaft topology change.
    pub fn update(self, world: World<'_>, pos: Pos, drive: Drive) -> bool {
        // SAFETY: the world is borrowed and valid during the call.
        unsafe { (self.0.update)(world.raw(), pos, drive) }
    }

    /// Remove a broken/replaced block from the network.
    pub fn remove(self, world: World<'_>, pos: Pos) -> bool {
        // SAFETY: the world is borrowed and valid during the call.
        unsafe { (self.0.detach)(world.raw(), pos, false) }
    }

    /// Drop the loaded node without simulating a physical break (UNLOADED).
    pub fn unload(self, world: World<'_>, pos: Pos) -> bool {
        // SAFETY: the world is borrowed and valid during the call.
        unsafe { (self.0.detach)(world.raw(), pos, true) }
    }

    /// Query either a native Create block or a registered add-on block.
    pub fn read(self, world: World<'_>, pos: Pos) -> Option<Reading> {
        let mut result = Reading::default();
        // SAFETY: the world and output slot are live for the call.
        unsafe { (self.0.read)(world.raw(), pos, &raw mut result) }.then_some(result)
    }

    /// Which faces expose shafts, including stopped and not-yet-ticked
    /// native Create blocks. Zero means no shaft connection.
    pub fn shaft_faces(self, world: World<'_>, pos: Pos) -> u8 {
        // SAFETY: the callback only reads the borrowed world.
        unsafe { (self.0.shaft_faces)(world.raw(), pos) }
    }
}
