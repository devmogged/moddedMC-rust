//! Toxic Caves carried-item exposure and the Irradiated effect, from release 2.0.2.

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    carried_item_ticks::{self, CarriedItem, InventoryTick},
    content::{self, World, WorldExtension},
    effects::{self, EffectCategory, EffectInstance},
    entities::{self, EntitiesExtension, Entity},
    equipment,
    interaction::{self, InteractionExtension},
    mobs::{self, MobsExtension},
    tags,
};

const IRRADIATED: &str = "alexscaves:irradiated";
const RADIATION: &str = "alexscaves:radiation";
const HAZMAT: [&str; 4] = [
    "alexscaves:hazmat_mask",
    "alexscaves:hazmat_chestplate",
    "alexscaves:hazmat_leggings",
    "alexscaves:hazmat_boots",
];

// ACItemRegistry and ACBlockRegistry#getBlockSupplier: radioactive item rates.
const SOURCES: [(&str, f32); 8] = [
    ("alexscaves:uranium", 0.001),
    ("alexscaves:uranium_shard", 0.001),
    ("alexscaves:fissile_core", 0.001),
    ("alexscaves:charred_remnant", 0.0005),
    ("alexscaves:radrock_uranium_ore", 0.001),
    ("alexscaves:block_of_uranium", 0.001),
    ("alexscaves:unrefined_waste", 0.001),
    ("alexscaves:waste_drum", 0.01),
];

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    carried_item_ticks::require()?;
    content::require()?.require_extension(WorldExtension::Random)?;
    effects::require()?.require_custom_effects()?;
    effects::require()?.require_custom_effect_policy()?;
    tags::require()?;
    entities::require()?.require_extension(EntitiesExtension::Movement)?;
    entities::require()?.require_extension(EntitiesExtension::Damage)?;
    entities::require()?.require_extension(EntitiesExtension::Player)?;
    entities::require()?.require_registry_id()?;
    equipment::require()?.require_living_armor()?;
    mobs::require()?.require_extension(MobsExtension::Taming)?;
    interaction::require()?.require_extension(InteractionExtension::Exhaustion)
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let ticks = carried_item_ticks::require().map_err(missing)?;
    for (id, _) in SOURCES {
        ticks.register::<Radioactive>(registry, id)?;
    }
    let effects = effects::require().map_err(missing)?;
    effects.register_custom_effect(
        registry,
        IRRADIATED,
        EffectCategory::Harmful,
        0x77d60e,
        &[],
        irradiated_tick,
    )?;
    effects.custom_effect_policy(registry, IRRADIATED, allow_irradiated_heal, true)
}

fn allow_irradiated_heal(_world: World<'_>, entity: Entity<'_>, _amount: f32) -> bool {
    tags::require().is_ok_and(|tags| {
        tags.contains(
            "entity_type",
            "alexscaves:resists_radiation",
            logical_entity_id(entity),
        )
    })
}

fn logical_entity_id(entity: Entity<'_>) -> &'static str {
    mobs::require()
        .ok()
        .and_then(|mobs| mobs.kind(entity))
        .unwrap_or_else(|| entity.registry_id())
}

fn protection(entity: Entity<'_>) -> Option<f32> {
    let armor = equipment::require().ok()?.living_armor(entity)?;
    let worn = armor
        .iter()
        .zip(HAZMAT)
        .filter(|(actual, expected)| actual.as_str() == *expected)
        .count();
    Some(exposure_scale(worn))
}

fn exposure_scale(worn: usize) -> f32 {
    1.0 - worn as f32 * 0.25
}

struct Radioactive;

impl CarriedItem for Radioactive {
    fn inventory_tick(event: InventoryTick<'_>) {
        let (Ok(mobs), Ok(effects)) = (mobs::require(), effects::require()) else {
            return;
        };
        if mobs.game_mode(event.player) == Some(1)
            || effects.effect_instance(event.player, IRRADIATED).is_some()
        {
            return;
        }
        let Some(scale) = protection(event.player) else {
            return;
        };
        let Some((_, rate)) = SOURCES.iter().find(|(id, _)| *id == event.item) else {
            return;
        };
        if event
            .world
            .random_float()
            .is_some_and(|roll| roll < event.count as f32 * rate * scale)
        {
            event.player.add_effect(IRRADIATED, 1800, 0, false, true);
        }
    }
}

fn damage_tick(duration: i32, amplifier: u8) -> bool {
    if amplifier == 0 {
        return false;
    }
    let interval = 200 / i32::from(amplifier);
    interval <= 1 || duration % interval == interval / 2
}

fn irradiated_tick(world: World<'_>, entity: Entity<'_>, effect: EffectInstance) -> bool {
    if damage_tick(effect.duration, effect.amplifier) {
        let Some(scale) = protection(entity) else {
            return true;
        };
        if scale == 1.0
            && entity.as_player().is_some()
            && let Ok(interaction) = interaction::require()
        {
            interaction.add_player_exhaustion(entity, 0.4);
        }
        if logical_entity_id(entity) != "alexscaves:raycat"
            && world.random_float().is_some_and(|roll| roll < scale + 0.1)
        {
            entity.hurt(RADIATION, scale);
        }
    }
    true
}

/// The special radiation foods restore health without removing the effect.
pub(crate) fn finish_food(player: Entity<'_>, item: &str) {
    let nutrition: f32 = match item {
        "alexscaves:spelunkie" => 2.0,
        "alexscaves:slam" => 4.0,
        "alexscaves:green_soylent" => 3.0,
        _ => return,
    };
    if let (Ok(effects), Ok(mobs)) = (effects::require(), mobs::require())
        && effects.effect_instance(player, IRRADIATED).is_some()
    {
        if let Some((health, _)) = mobs.health(player) {
            effects.set_living_health(player, health + (nutrition * 1.5 + 1.0).ceil());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hazmat_reduces_exposure_per_piece() {
        assert_eq!(
            (0..=4).map(exposure_scale).collect::<Vec<_>>(),
            [1.0, 0.75, 0.5, 0.25, 0.0]
        );
    }

    #[test]
    fn irradiation_damage_uses_amplifier_and_remaining_duration() {
        assert!(!damage_tick(100, 0));
        assert!(damage_tick(100, 1));
        assert!(!damage_tick(99, 1));
        assert!(damage_tick(50, 2));
        assert!(!damage_tick(51, 2));
        assert!(damage_tick(7, 200));
    }
}
