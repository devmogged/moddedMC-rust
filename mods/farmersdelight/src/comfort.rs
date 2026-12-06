use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    effects::{self, EffectCategory, EffectInstance, Effects},
    entities::Entity,
    mobs::{self, Mobs},
    stacks::{self, ItemInspection},
};

const COMFORT: &str = "farmersdelight:comfort";
const COMFORT_COLOR: u32 = 14545909;
const COMFORT_INTERVAL: i32 = 80;

struct Host {
    effects: Effects,
    mobs: Mobs,
    stacks: ItemInspection,
}

static HOST: OnceLock<Host> = OnceLock::new();

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    let effects = effects::require()?;
    effects.require_custom_effects()?;
    let _ = HOST.set(Host {
        effects,
        mobs: mobs::require()?,
        stacks: stacks::require_inspection()?,
    });
    Ok(())
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    HOST.get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .effects
        .register_custom_effect(
            registry,
            COMFORT,
            EffectCategory::Beneficial,
            COMFORT_COLOR,
            &[],
            comfort_tick,
        )
}

fn comfort_tick(_: World<'_>, entity: Entity<'_>, effect: EffectInstance) -> bool {
    let tick = if effect.duration == -1 {
        entity.age().unwrap_or(1)
    } else {
        effect.duration
    };
    if tick % COMFORT_INTERVAL != 0 {
        return true;
    }
    let Some(host) = HOST.get() else { return false };
    if host
        .effects
        .effect_instance(entity, "minecraft:regeneration")
        .is_none()
        && !host
            .stacks
            .hunger(entity)
            .is_some_and(|food| food.saturation > 0.0)
        && host
            .mobs
            .health(entity)
            .is_some_and(|(health, maximum)| health < maximum)
    {
        host.mobs.heal(entity, 1.0);
    }
    true
}
