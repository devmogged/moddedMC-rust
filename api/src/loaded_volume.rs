//! Native collision shapes and water in loaded world-space volumes.

use crate::{InterfaceUnavailable, abi, content::World, require_interface};

#[derive(Clone, Copy)]
pub struct LoadedVolume(&'static abi::LoadedVolumeV1);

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
        Some(Inspection {
            blocked: result.blocked,
            water_volume: result.water_volume,
            water_surface: (result.water_volume > 0.0).then_some(result.water_surface),
        })
    }
}
