//! The release's `minecraft:impossible` advancements, which 0.9.88 awards from code.

use moddedmc_api::{content::World, entities::Entity};

use crate::{ENTITIES, MOBS};

/// The released brewed_potion criteria use the corresponding custom potion holder.
/// Our recipes represent those two holders as standalone content items.
pub fn brewed_potion(_world: World<'_>, player: Entity<'_>, item: &str, _stack: &[u8]) {
    match item {
        "saintsdragons:potion_of_tideguard" => award(player, "brew_tideguard", "brew_tideguard"),
        "saintsdragons:potion_of_searing" => award(player, "brew_searing", "brew_searing"),
        _ => {}
    }
}

/// FabricServerEvents awards on a direct attack attempt, before damage.
pub fn attack_baby(_world: World<'_>, player: Entity<'_>, target: Entity<'_>) {
    if MOBS
        .get()
        .and_then(|mobs| mobs.kind(target))
        .is_some_and(crate::combat::is_dragon)
        && crate::eggs::is_juvenile(target)
    {
        award(player, "why", "hit_baby");
    }
}

/// Grant `criterion` of `saintsdragons:<advancement>` to `player`.
pub fn award(player: Entity<'_>, advancement: &str, criterion: &str) {
    if let Some(mobs) = MOBS.get() {
        mobs.award_advancement(player, &format!("saintsdragons:{advancement}"), criterion);
    }
}

/// Award the player with `uuid` when they are in `world`. False when they aren't.
pub fn award_uuid(world: World<'_>, uuid: [u8; 16], advancement: &str, criterion: &str) -> bool {
    let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
        return false;
    };
    mobs.by_uuid(world, &uuid)
        .and_then(|id| {
            entities.with_entity(world, id, |player| award(player, advancement, criterion))
        })
        .is_some()
}

// The egg hatch fallback iterates level.players() even if a nearby player is
// dead. Keep the separate legacy boxed eligibility rule unchanged.
fn nearby_award_eligible(
    position: Option<[f64; 3]>,
    at: [f64; 3],
    radius: f64,
    boxed: bool,
    alive: impl FnOnce() -> bool,
) -> bool {
    let near = position.is_some_and(|position| {
        let offset = [0, 1, 2].map(|i| position[i] - at[i]);
        if boxed {
            offset.iter().all(|d| d.abs() <= radius)
        } else {
            offset.iter().map(|d| d * d).sum::<f64>() <= radius * radius
        }
    });
    let eligible = !boxed || alive();
    near && eligible
}

/// Award every player within the spherical `radius` of `at`; the legacy
/// `boxed` mode retains its living-player rule.
pub fn award_near(
    world: World<'_>,
    at: [f64; 3],
    radius: f64,
    boxed: bool,
    advancement: &str,
    criterion: &str,
) {
    let Some(entities) = ENTITIES.get() else {
        return;
    };
    for id in entities.players(world) {
        entities.with_entity(world, id, |player| {
            if nearby_award_eligible(
                player.view().map(|view| view.position),
                at,
                radius,
                boxed,
                || {
                    MOBS.get()
                        .and_then(|mobs| mobs.health(player))
                        .is_some_and(|(health, _)| health > 0.0)
                },
            ) {
                award(player, advancement, criterion);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::nearby_award_eligible;
    use std::cell::Cell;

    #[test]
    fn hatch_fallback_uses_distance_without_a_living_gate() {
        let checks = Cell::new(0);
        let dead_or_unavailable = || {
            checks.set(checks.get() + 1);
            false
        };
        let eligible =
            |position| nearby_award_eligible(position, [0.0; 3], 32.0, false, dead_or_unavailable);
        assert!(eligible(Some([32.0, 0.0, 0.0])));
        assert!(eligible(Some([0.0, 0.0, 0.0])));
        assert!(!eligible(Some([32.01, 0.0, 0.0])));
        assert!(!eligible(Some([32.0, 32.0, 0.0])));
        assert!(!eligible(Some([f64::NAN, 0.0, 0.0])));
        assert!(!eligible(None));
        assert_eq!(checks.get(), 0);
    }

    #[test]
    fn legacy_boxed_award_still_requires_living_evidence() {
        let corner = Some([32.0; 3]);
        assert!(nearby_award_eligible(corner, [0.0; 3], 32.0, true, || true));
        assert!(!nearby_award_eligible(corner, [0.0; 3], 32.0, true, || {
            false
        }));
        assert!(!nearby_award_eligible(
            corner,
            [0.0; 3],
            32.0,
            false,
            || true
        ));
    }
}
