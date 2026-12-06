//! Companion-controlled camera, mob textures and audio leases.
use crate::{InterfaceUnavailable, Player, abi, content::World, entities::Entity};

#[derive(Clone, Copy)]
pub struct Presentation(&'static abi::ClientPresentationV1);

pub fn require() -> Result<Presentation, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:client_presentation v1.
    unsafe { crate::require_interface(abi::CLIENT_PRESENTATION, 1) }.map(Presentation)
}

impl Presentation {
    /// Scale the player's first-person world field of view for up to 1200 ticks.
    /// Scale must be finite and in 0.05..=4. A zero-duration lease clears it.
    pub fn set_fov(self, player: &Player<'_>, scale: f32, ticks: u16) -> bool {
        // SAFETY: the player handle is borrowed during the call.
        unsafe { (self.0.set_fov)(player.raw, scale, ticks) }
    }

    /// Select a pack-defined texture overlay for a registered mob without
    /// restarting its pose. The empty string clears the overlay.
    pub fn set_mob_overlay(self, world: World<'_>, mob: Entity<'_>, overlay: &str) -> bool {
        // SAFETY: both handles and the name are borrowed during the call.
        unsafe {
            (self.0.set_mob_overlay)(world.raw(), mob.raw(), abi::Str::new(overlay.as_bytes()))
        }
    }

    /// Replace the volume, pitch and remaining lifetime of a tracked loop or
    /// record, retaining its playback identity. Start and stop through Effects.
    pub fn update_moving_audio(
        self,
        world: World<'_>,
        entity: i32,
        sound: &str,
        volume: f32,
        pitch: f32,
        ticks: u32,
    ) -> bool {
        // SAFETY: the world handle and name are borrowed during the call.
        unsafe {
            (self.0.update_moving_audio)(
                world.raw(),
                entity,
                abi::Str::new(sound.as_bytes()),
                volume,
                pitch,
                ticks,
            )
        }
    }
}
