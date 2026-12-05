//! Points of interest in loaded terrain and active beacon beams.

use std::ffi::c_void;

use crate::{InterfaceUnavailable, Pos, abi, content::World, require_interface};

pub use abi::BeaconBeamSection;

#[derive(Clone, Copy)]
pub struct WorldPoints(&'static abi::WorldPointsV1);

pub fn require() -> Result<WorldPoints, InterfaceUnavailable> {
    // SAFETY: this is the published world_points v1 table.
    unsafe { require_interface(abi::WORLD_POINTS, 1) }.map(WorldPoints)
}

unsafe extern "C" fn collect<T>(ctx: *mut c_void, entry: T) {
    // SAFETY: the synchronous callback borrows the vector of matching type.
    unsafe { &mut *ctx.cast::<Vec<T>>() }.push(entry);
}

impl WorldPoints {
    /// Points of this type within a spherical radius of at most 128 blocks.
    /// Results include all occupancies and only loaded terrain.
    pub fn points(
        self,
        world: World<'_>,
        kind: &str,
        center: Pos,
        radius: u32,
    ) -> Option<Vec<Pos>> {
        let mut points = Vec::new();
        // SAFETY: the world, identifier and sink are borrowed for this call.
        unsafe {
            (self.0.points)(
                world.raw(),
                kind.into(),
                center,
                radius,
                (&raw mut points).cast(),
                collect::<Pos>,
            )
        }
        .then_some(points)
    }

    /// The beam from bottom to top. An inactive or obstructed beacon has no sections.
    /// None means the cell is unavailable or does not contain a beacon.
    pub fn beacon_beam(self, world: World<'_>, pos: Pos) -> Option<Vec<BeaconBeamSection>> {
        let mut sections = Vec::new();
        // SAFETY: the world and sink are borrowed for this synchronous call.
        unsafe {
            (self.0.beacon_beam)(
                world.raw(),
                pos,
                (&raw mut sections).cast(),
                collect::<BeaconBeamSection>,
            )
        }
        .then_some(sections)
    }
}
