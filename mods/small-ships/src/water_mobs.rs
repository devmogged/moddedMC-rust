use crate::{Interfaces, config};
use moddedmc_api::{content::World, entities::Entity};

// Ship.java:2302-2320. Entity tags let drop-in mods register other aquatic
// mobs for the same boarding exclusion and flee behavior.
pub(crate) fn water_animal(kind: &str) -> bool {
    // The host's carrier type name may be bare; registered mod IDs are qualified.
    matches!(
        kind.strip_prefix("minecraft:").unwrap_or(kind),
        "cod"
            | "salmon"
            | "tropical_fish"
            | "pufferfish"
            | "tadpole"
            | "squid"
            | "glow_squid"
            | "dolphin"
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
        moddedmc_api::entities::ENTITY_HANGING
            | moddedmc_api::entities::ENTITY_PUSH_IGNORED
            | moddedmc_api::abi::ENTITY_NON_LIVING
            | moddedmc_api::abi::ENTITY_IS_PLAYER,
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
    use super::water_animal;
    use crate::{admit_mob, config::Config};

    #[test]
    fn water_animals_accept_bare_and_qualified_minecraft_ids() {
        for kind in [
            "cod",
            "salmon",
            "tropical_fish",
            "pufferfish",
            "tadpole",
            "squid",
            "glow_squid",
            "dolphin",
        ] {
            assert!(water_animal(kind), "bare host ID {kind}");
            assert!(water_animal(&format!("minecraft:{kind}")));
        }
    }

    #[test]
    fn the_boarding_filter_rejects_bare_vanilla_water_animals() {
        let config = Config::default();
        assert!(
            config.may_board("cod"),
            "the mount blacklist is not the witness"
        );
        assert!(!admit_mob("cod", 0.5, 2., &config));
        assert!(!admit_mob("minecraft:cod", 0.5, 2., &config));
    }

    #[test]
    fn ordinary_and_same_named_foreign_mobs_are_not_builtin_water_animals() {
        let config = Config::default();
        for kind in [
            "chicken",
            "minecraft:chicken",
            "example:cod",
            "example:squid",
        ] {
            assert!(!water_animal(kind));
            assert!(admit_mob(kind, 0.5, 2., &config));
        }
    }
}
