//! Released Shocking effect: a harmful movement-speed modifier with no tick action.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    effects::{self, EffectInstance},
    entities::Entity,
};

pub(crate) const ID: &str = crate::release_effect_definitions::SHOCKING_ID;

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    effects::require()?.require_custom_effects()
}

fn tick(_: World<'_>, _: Entity<'_>, _: EffectInstance) -> bool {
    true
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let effects = effects::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    crate::release_effect_definitions::register_shocking(effects, registry, tick)
}
