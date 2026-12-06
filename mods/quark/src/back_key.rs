use moddedmc_api::{RegistrationError, Registry, player_actions};

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    player_actions::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add(
            registry,
            "quark:back",
            "quark.keybind.back",
            "key.mouse.5",
            player_actions::ACTION_PRESSED,
            |_, _, _, _| {},
        )
}
