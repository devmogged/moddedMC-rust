//! Viewer-local placement ghost animation and directional HUD cue.

use crate::{InterfaceUnavailable, abi, content::World, require_interface};

#[derive(Clone, Copy)]
pub struct PlacementPresentation(&'static abi::PlacementPresentationV1);

pub fn require() -> Result<PlacementPresentation, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:placement_presentation v1.
    unsafe { require_interface(abi::PLACEMENT_PRESENTATION, 1) }.map(PlacementPresentation)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Cue {
    Disabled = 0,
    Triangle = 1,
    Texture = 2,
}

#[derive(Clone, Copy, Debug)]
pub struct Update<'a> {
    pub target: [f64; 3],
    pub ttl: u8,
    pub valid: bool,
    pub cue: Cue,
    pub texture: &'a str,
    pub opacity: f32,
    pub pulse: bool,
}

impl PlacementPresentation {
    /// Refresh a target for one viewer. TTL is 1–40 client ticks; zero clears the named lease.
    /// `valid` advances the client fade in, while false fades it out. Texture cues require a
    /// namespaced `textures/...png` atlas with sixteen vertically stacked 16×16 frames. `pulse`
    /// enables the 2500 ms breathing opacity wave; when false, opacity remains constant after fade.
    pub fn show(self, world: World<'_>, player: i32, key: &str, update: Update<'_>) -> bool {
        // SAFETY: all buffers are borrowed for this synchronous host call.
        unsafe {
            (self.0.show)(
                world.raw(),
                player,
                key.into(),
                abi::Vec3(update.target),
                update.ttl,
                update.valid,
                update.cue as u8,
                update.texture.into(),
                update.opacity,
                update.pulse,
            )
        }
    }

    pub fn clear(self, world: World<'_>, player: i32, key: &str) -> bool {
        self.show(
            world,
            player,
            key,
            Update {
                target: [0.0; 3],
                ttl: 0,
                valid: false,
                cue: Cue::Disabled,
                texture: "",
                opacity: 0.0,
                pulse: false,
            },
        )
    }
}
