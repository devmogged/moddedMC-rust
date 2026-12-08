//! Expose the release's unbound auto-walk action to the companion.
use moddedmc_api::{InterfaceUnavailable, RegistrationError, Registry, player_actions};

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    player_actions::require().map(|_| ())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    player_actions::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add(
            registry,
            "quark:auto_walk",
            "quark.keybind.autorun",
            "key.keyboard.unknown",
            player_actions::ACTION_PRESSED,
            crate::back_key::ignore,
        )
}
