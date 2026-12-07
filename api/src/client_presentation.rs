//! Companion-controlled camera, mob textures and audio leases.
use crate::{InterfacePrefix, InterfaceUnavailable, Player, abi, content::World, entities::Entity};

#[derive(Clone, Copy)]
pub struct Presentation(InterfacePrefix<abi::ClientPresentationV1>);

pub struct MountChoice<'a> {
    pub model: &'a str,
    pub count: u32,
    pub selected: bool,
}

pub fn require() -> Result<Presentation, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:client_presentation v1.
    unsafe {
        InterfacePrefix::require(
            abi::CLIENT_PRESENTATION,
            1,
            std::mem::offset_of!(abi::ClientPresentationV1, update_moving_audio)
                + size_of::<usize>(),
        )
    }
    .map(Presentation)
}

impl Presentation {
    /// Show up to eight item choices beside the crosshair while mounted.
    /// Zero ticks or an empty list clears the display.
    pub fn set_mount_choices(
        self,
        player: &Player<'_>,
        mount: i32,
        ticks: u16,
        choices: &[MountChoice<'_>],
    ) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::ClientPresentationV1,
            set_mount_choices
        )) else {
            return false;
        };
        if choices.len() > 8 {
            return false;
        }
        let choices: Vec<_> = choices
            .iter()
            .map(|choice| abi::MountChoice {
                model: choice.model.into(),
                count: choice.count,
                selected: choice.selected,
            })
            .collect();
        // SAFETY: the size-checked extension borrows all strings and the slice.
        unsafe {
            ((&raw const (*api).set_mount_choices).read())(
                player.raw,
                mount,
                ticks,
                choices.as_ptr(),
                choices.len(),
            )
        }
    }

    /// Show plain text while the player remains mounted. Zero ticks clears the hint.
    pub fn set_mount_hint(self, player: &Player<'_>, mount: i32, ticks: u16, text: &str) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::ClientPresentationV1,
            set_mount_hint
        )) else {
            return false;
        };
        // SAFETY: the size-checked extension borrows the handle and UTF-8 for this call.
        unsafe {
            ((&raw const (*api).set_mount_hint).read())(player.raw, mount, ticks, text.into())
        }
    }

    /// Scale the player's first-person world field of view for up to 1200 ticks.
    /// Scale must be finite and in 0.05..=4. A zero-duration lease clears it.
    pub fn set_fov(self, player: &Player<'_>, scale: f32, ticks: u16) -> bool {
        // SAFETY: the player handle is borrowed during the call.
        unsafe { ((&raw const (*self.0.ptr).set_fov).read())(player.raw, scale, ticks) }
    }

    /// Select a pack-defined texture overlay for a registered mob without
    /// restarting its pose. The empty string clears the overlay.
    pub fn set_mob_overlay(self, world: World<'_>, mob: Entity<'_>, overlay: &str) -> bool {
        // SAFETY: both handles and the name are borrowed during the call.
        unsafe {
            ((&raw const (*self.0.ptr).set_mob_overlay).read())(
                world.raw(),
                mob.raw(),
                abi::Str::new(overlay.as_bytes()),
            )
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
            ((&raw const (*self.0.ptr).update_moving_audio).read())(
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
