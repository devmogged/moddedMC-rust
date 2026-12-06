//! Native terrain sampling and passive boat movement for custom hulls.

use crate::{InterfaceUnavailable, abi, content::World};

#[derive(Clone, Copy)]
pub struct BoatPhysics(&'static abi::BoatPhysicsV1);

pub fn require() -> Result<BoatPhysics, InterfaceUnavailable> {
    // SAFETY: this is the published boat_physics v1 table.
    unsafe { crate::require_interface(abi::BOAT_PHYSICS, 1) }.map(BoatPhysics)
}

impl BoatPhysics {
    /// Calculate one passive step for a world-space boat body and eye position.
    /// The caller applies propulsion and clips the resulting movement against its hull.
    /// Returns None for invalid input or unavailable terrain.
    pub fn step(
        self,
        world: World<'_>,
        body: abi::CollisionBox,
        velocity: [f64; 3],
        was_airborne: bool,
        eye: [f64; 3],
    ) -> Option<abi::BoatPhysicsStep> {
        let mut out = abi::BoatPhysicsStep::default();
        // SAFETY: world and output are borrowed for the duration of the call.
        unsafe {
            (self.0.step)(
                world.raw(),
                body,
                abi::Vec3(velocity),
                was_airborne,
                abi::Vec3(eye),
                &raw mut out,
            )
        }
        .then_some(out)
    }
}
