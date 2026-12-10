use crate::{Interfaces, config};
use moddedmc_api::{content::World, entities::Entity};

// Ship.java:2302-2320. Entity tags let drop-in mods register other aquatic
// mobs for the same boarding exclusion and flee behavior.
pub(crate) fn water_animal(kind: &str) -> bool {
    matches!(
        kind,
        "minecraft:cod"
            | "minecraft:salmon"
            | "minecraft:tropical_fish"
            | "minecraft:pufferfish"
            | "minecraft:tadpole"
            | "minecraft:squid"
            | "minecraft:glow_squid"
            | "minecraft:dolphin"
    ) || crate::API.get().is_some_and(|api| {
        api.tags
            .contains("entity_type", "smallships:water_animals", kind)
    })
}

fn flee_target(ship: [f64; 3], mob: [f64; 3], distance: f64) -> [f64; 3] {
    let delta: [f64; 3] = std::array::from_fn(|i| mob[i] - ship[i]);
    let length = delta.iter().map(|d| d * d).sum::<f64>().sqrt();
    if length < 1e-4 {
        return mob;
    }
    std::array::from_fn(|i| mob[i] + delta[i] / length * distance)
}

pub(crate) fn tick(api: &Interfaces, world: World<'_>, ship: Entity<'_>) {
    // Spread the once-per-second queries across world ticks using the entity ID.
    if !world
        .game_time()
        .is_some_and(|time| time.rem_euclid(20) == i64::from(ship.id().rem_euclid(20)))
    {
        return;
    }
    let cfg = config::get();
    if cfg.water_animal_flee_radius == 0. || cfg.water_animal_flee_speed == 0. {
        return;
    }
    let Some(view) = ship.view() else {
        return;
    };
    let center = view.position;
    let radius = cfg.water_animal_flee_radius;
    for id in api.entities.entities_matching(
        world,
        center.map(|v| v - radius),
        center.map(|v| v + radius),
        ship.id(),
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    ) {
        let _ = api.entities.with_entity(world, id, |mob| {
            if water_animal(api.mobs.kind(mob).unwrap_or(mob.type_id()))
                && let Some(view) = mob.view()
            {
                api.mob_ai.walk_to(
                    mob,
                    flee_target(center, view.position, cfg.water_animal_flee_distance),
                    cfg.water_animal_flee_speed,
                );
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aquatic_animals_flee_along_the_three_dimensional_ship_offset() {
        let cfg = config::Config::default();
        assert!(water_animal("minecraft:dolphin"));
        assert!(water_animal("minecraft:tadpole"));
        assert!(water_animal("minecraft:glow_squid"));
        assert!(!water_animal("minecraft:drowned"));
        assert!(!water_animal("minecraft:axolotl"));
        let target = flee_target([1., 2., 3.], [4., 6., 3.], cfg.water_animal_flee_distance);
        for (actual, expected) in target.into_iter().zip([10., 14., 3.]) {
            assert!((actual - expected).abs() < 1e-9);
        }
        let target = flee_target([1., 2., 3.], [1., 2., 3.], cfg.water_animal_flee_distance);
        for (actual, expected) in target.into_iter().zip([1., 2., 3.]) {
            assert!((actual - expected).abs() < 1e-9);
        }
        assert!((cfg.water_animal_flee_radius - 15.).abs() < 1e-9);
        assert!((cfg.water_animal_flee_speed - 1.5).abs() < 1e-9);
    }
}
