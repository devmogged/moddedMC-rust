//! The Railways handcar uses Create's graph without station assembly or fuel.
use moddedmc_api::{
    RegistrationError,
    interaction::{ItemUse, ItemUseResult},
    services::create_tracks::{Gauge, PortableTrain, Tracks},
};

pub(super) const ID: &str = "railways:handcar";

pub(super) fn register(tracks: Tracks) -> Result<(), RegistrationError> {
    let train = PortableTrain {
        item: ID.into(),
        deck_model: "railways:moddedmc/parts/handcar/deck".into(),
        axle_model: "railways:moddedmc/parts/handcar/axle".into(),
        lever_model: "railways:moddedmc/parts/handcar/lever".into(),
        wheel_spacing: 2.0,
        wheel_radius: 13.0 / 16.0,
        speed_scale: 0.5,
        turn_scale: 0.75,
        hunger_multiplier: super::server_config::CONFIG
            .handcar_hunger_multiplier
            .clamp(0.0, 1.0),
        gauge: Gauge::Standard,
    };
    // SAFETY: all identifiers borrow static strings and Create copies the specification.
    let registered = unsafe { tracks.declare_portable_train(&train) };
    (registered
        && tracks.declare_portable_train_sound(ID, "railways:handcar_cogs")
        && tracks.declare_portable_pump(
            ID,
            [
                "railways:moddedmc/parts/handcar/first_person",
                "railways:moddedmc/parts/handcar/coupling",
                "railways:moddedmc/parts/handcar/large_cog",
                "railways:moddedmc/parts/handcar/small_cog",
            ],
        ))
    .then_some(())
    .ok_or(RegistrationError::InvalidDefinition)
}

pub(super) fn use_item(context: &mut ItemUse<'_>) -> ItemUseResult {
    super::TRACKS.get().map_or(ItemUseResult::Pass, |tracks| {
        tracks.use_portable_in_air(context)
    })
}
