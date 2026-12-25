//! Steam 'n' Rails checks simulation at the station controller, independent of train visibility.
use crate::release_factories::LOADED;
use moddedmc_api::{RegistrationError, abi, services::create_schedule_conditions as conditions};

pub(super) fn register() -> Result<(), RegistrationError> {
    let service =
        conditions::require_station().map_err(|_| RegistrationError::InvalidDefinition)?;
    if !service.register(
        LOADED.0,
        LOADED.1,
        "minecraft:filled_map",
        "",
        validate,
        evaluate,
    ) {
        return Err(RegistrationError::InvalidDefinition);
    }
    if !service.enable_instruction("railways:redstone_link")
        || !service.enable_instruction("railways:waypoint_destination")
    {
        return Err(RegistrationError::InvalidDefinition);
    }
    Ok(())
}

unsafe extern "C" fn validate(settings: abi::Str) -> bool {
    settings.len == 0
}

unsafe extern "C" fn evaluate(context: *const conditions::Context, sink: abi::Sink) -> u8 {
    // SAFETY: Create lends a size-prefixed context and a synchronous status sink.
    if unsafe { conditions::station_ticking(context) } == Some(true) {
        return conditions::READY;
    }
    // SAFETY: the provider copies the static status during this call.
    unsafe { (sink.put)(sink.ctx, 1, "Waiting for chunk load".into()) };
    conditions::WAITING
}
