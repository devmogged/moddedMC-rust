//! Optional visual-only pose and material selection for registered named nonliving actors.

use crate::{InterfaceUnavailable, abi, entities::Entity, require_interface};

#[derive(Clone, Copy)]
pub struct ActorPresentation(&'static abi::NamedActorPresentationV1);

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orientation {
    Motion = 0,
    WorldUpright = 1,
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
    Cutout = 0,
    Translucent = 1,
}

/// Complete transient visual profile. The caller owns its phase and saved state.
pub struct Visual<'a> {
    pub pose: &'a str,
    pub variant: &'a str,
    pub fallback: Option<i32>,
    pub orientation: Orientation,
    pub material: Material,
    /// Packed ARGB. Cutout requires alpha 255.
    pub argb: u32,
}

pub fn require() -> Result<ActorPresentation, InterfaceUnavailable> {
    // SAFETY: the complete table is published under its independent name and version.
    unsafe { require_interface(abi::NAMED_ACTOR_PRESENTATION, 1) }.map(ActorPresentation)
}

impl ActorPresentation {
    /// Publish a visual profile for this live registered named actor. Repeating the
    /// same profile does not restart its animation. Reapply the mod's saved phase
    /// after a reload; the age is a transient presentation clock, not saved state.
    pub fn set(self, actor: Entity<'_>, visual: &Visual<'_>) -> bool {
        if visual.fallback.is_some_and(|id| id < 0) {
            return false;
        }
        let raw = abi::NamedActorVisual {
            pose: visual.pose.into(),
            variant: visual.variant.into(),
            fallback: visual.fallback.unwrap_or(-1),
            orientation: visual.orientation as u8,
            material: visual.material as u8,
            argb: visual.argb,
        };
        // SAFETY: the actor and borrowed strings remain valid for the call.
        unsafe { (self.0.set)(actor.raw(), &raw const raw) }
    }
}
