//! Native collision shapes and water in loaded world-space volumes.

use crate::{InterfaceUnavailable, abi, content::World, require_interface};

#[derive(Clone, Copy)]
pub struct LoadedVolume(&'static abi::LoadedVolumeV1);

#[derive(Clone, Copy)]
pub struct RotatedVolume(&'static abi::LoadedVolumeV2);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Inspection {
    pub blocked: bool,
    pub water_volume: f64,
    pub water_surface: Option<f64>,
}

pub fn require() -> Result<LoadedVolume, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:loaded_volume v1.
    unsafe { require_interface(abi::LOADED_VOLUME, 1) }.map(LoadedVolume)
}

pub fn require_rotated() -> Result<RotatedVolume, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:loaded_volume v2.
    unsafe { require_interface(abi::LOADED_VOLUME, 2) }.map(RotatedVolume)
}

impl RotatedVolume {
    /// Inspect a cuboid rotated by yaw in degrees about its vertical center.
    /// Water volume is measured inside the rotated shape, not its envelope.
    pub fn inspect(
        self,
        world: World<'_>,
        min: [f64; 3],
        max: [f64; 3],
        yaw_degrees: f64,
        ignored_blocks: &[&str],
    ) -> Option<Inspection> {
        let ignored: Vec<_> = ignored_blocks
            .iter()
            .map(|&id| abi::Str::from(id))
            .collect();
        let mut result = abi::LoadedVolumeResult::default();
        // SAFETY: all arguments are borrowed only for the call.
        if !unsafe {
            (self.0.inspect_rotated)(
                world.raw(),
                abi::CollisionBox { min, max },
                yaw_degrees,
                ignored.as_ptr(),
                ignored.len(),
                &raw mut result,
            )
        } {
            return None;
        }
        Some(result.into())
    }
}

impl From<abi::LoadedVolumeResult> for Inspection {
    fn from(result: abi::LoadedVolumeResult) -> Self {
        Self {
            blocked: result.blocked,
            water_volume: result.water_volume,
            water_surface: (result.water_volume > 0.0).then_some(result.water_surface),
        }
    }
}

impl LoadedVolume {
    /// Inspect a world-space box. Excluded block IDs affect collision only.
    /// None means the complete terrain query could not be performed.
    pub fn inspect(
        self,
        world: World<'_>,
        min: [f64; 3],
        max: [f64; 3],
        ignored_blocks: &[&str],
    ) -> Option<Inspection> {
        let ignored: Vec<_> = ignored_blocks
            .iter()
            .map(|&id| abi::Str::from(id))
            .collect();
        let mut result = abi::LoadedVolumeResult::default();
        // SAFETY: the world, IDs and output are borrowed for the call.
        if !unsafe {
            (self.0.inspect)(
                world.raw(),
                abi::CollisionBox { min, max },
                ignored.as_ptr(),
                ignored.len(),
                &raw mut result,
            )
        } {
            return None;
        }
        Some(result.into())
    }
}
