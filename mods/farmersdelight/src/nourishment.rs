use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::EffectInstance,
    content::World,
    effects::{self, EffectCategory, Effects},
    entities::Entity,
    mobs::{self, Mobs},
    stacks::{self, ItemInspection},
};

const NOURISHMENT: &str = "farmersdelight:nourishment";
const NOURISHMENT_COLOR: u32 = 0xf3b300;

struct Host {
    effects: Effects,
    mobs: Mobs,
    stacks: ItemInspection,
}

static HOST: OnceLock<Host> = OnceLock::new();

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    let effects = effects::require()?;
    effects.require_custom_effects()?;
    effects.require_food_effects()?;
    let _ = HOST.set(Host {
        effects,
        mobs: mobs::require()?,
        stacks: stacks::require_inspection()?,
    });
    Ok(())
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let effects = HOST
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .effects;
    effects.register_custom_effect(
        registry,
        NOURISHMENT,
        EffectCategory::Beneficial,
        NOURISHMENT_COLOR,
        &[],
        nourishment_tick,
    )?;
    effects.enable_full_hunger_food_use(registry, NOURISHMENT)
}

pub(super) fn active(entity: Entity<'_>) -> bool {
    HOST.get()
        .is_some_and(|host| host.effects.effect_instance(entity, NOURISHMENT).is_some())
}

fn nourishment_tick(_: World<'_>, entity: Entity<'_>, _: EffectInstance) -> bool {
    let Some(host) = HOST.get() else {
        return false;
    };
    let Some(food) = host.stacks.hunger(entity) else {
        return true;
    };
    let healing_with_saturation = food.saturation > 0.0
        && host.effects.natural_regeneration(entity) == Some(true)
        && host
            .mobs
            .health(entity)
            .is_some_and(|(health, maximum)| health > 0.0 && health < maximum);
    if !healing_with_saturation {
        host.effects.set_food_exhaustion(entity, 0.0);
    }
    true
}
