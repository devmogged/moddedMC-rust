//! Released Shocking effect: a harmful movement-speed modifier with no tick action.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    effects::{self, EffectCategory, EffectInstance, EffectModifier, EffectModifierOperation},
    entities::Entity,
};

pub(crate) const ID: &str = "createaddition:shocking";

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    effects::require()?.require_custom_effects()
}

fn tick(_: World<'_>, _: Entity<'_>, _: EffectInstance) -> bool {
    true
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    effects::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register_custom_effect(
            registry,
            ID,
            EffectCategory::Harmful,
            15453236,
            &[EffectModifier {
                attribute: "minecraft:movement_speed",
                id: ID,
                amount: -100.0,
                operation: EffectModifierOperation::AddMultipliedTotal,
            }],
            tick,
        )
}
