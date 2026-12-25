//! Points of interest in loaded terrain and active beacon beams.

use std::ffi::c_void;

use crate::{InterfaceUnavailable, Pos, abi, content::World, require_interface};

pub use abi::{BeaconBeamSection, LoadedBlockMatch};

#[derive(Clone, Copy)]
pub struct WorldPoints(
    &'static abi::WorldPointsV1,
    Option<&'static abi::WorldPointsV1LoadedBlocks>,
);

pub fn require() -> Result<WorldPoints, InterfaceUnavailable> {
    // SAFETY: this extension starts with the published world_points v1 table.
    if let Ok(table) =
        unsafe { require_interface::<abi::WorldPointsV1LoadedBlocks>(abi::WORLD_POINTS, 1) }
    {
        return Ok(WorldPoints(&table.base, Some(table)));
    }
    // SAFETY: this is the legacy published world_points v1 base table.
    unsafe { require_interface(abi::WORLD_POINTS, 1) }.map(|table| WorldPoints(table, None))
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

    pub fn require_loaded_block_matching(self) -> Result<(), InterfaceUnavailable> {
        self.1.map(|_| ()).ok_or(InterfaceUnavailable {
            name: "moddedmc:world_points.match_loaded_blocks",
            version: 1,
        })
    }

    /// Returns actual matching logical cells in loaded terrain, never a saved
    /// POI claim or a chunk ticket. Ordering is unspecified; callers can rank
    /// by distance. None also denotes a refused/overflowing request.
    pub fn match_loaded_blocks(
        self,
        world: World<'_>,
        center: Pos,
        radius: u32,
        states: &[u32],
        limit: usize,
    ) -> Option<Vec<LoadedBlockMatch>> {
        let table = self.1?;
        let mut matches = Vec::new();
        // SAFETY: the world, input ids, and output vector live through this synchronous call.
        unsafe {
            (table.match_loaded_blocks)(
                world.raw(),
                center,
                radius,
                states.as_ptr(),
                states.len(),
                limit,
                (&raw mut matches).cast(),
                collect::<LoadedBlockMatch>,
            )
        }
        .then_some(matches)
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
