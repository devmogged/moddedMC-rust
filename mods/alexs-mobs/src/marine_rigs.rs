//! Transient visual selectors for the reviewed 1.22.9 marine rigs.
use moddedmc_api::{content::World, entities::Entity, mobs};

const ORCA_COAT: &str = "alexsmobs:orca_coat";

#[derive(serde::Serialize, serde::Deserialize)]
struct OrcaCoat {
    quadrant: u8,
}

fn quadrant(x: f64, z: f64) -> u8 {
    match (x < 0., z < 0.) {
        (false, true) => 0,
        (true, true) => 1,
        (false, false) => 2,
        (true, false) => 3,
    }
}

pub(super) fn orca(world: World<'_>, mob: Entity<'_>, limit: u16) {
    let Some(view) = mob.view() else {
        return;
    };
    let coat = mob
        .data(ORCA_COAT)
        .and_then(|raw| fastnbt::from_bytes::<OrcaCoat>(&raw).ok())
        .filter(|coat| coat.quadrant < 4)
        .unwrap_or_else(|| {
            let coat = OrcaCoat {
                quadrant: quadrant(view.position[0], view.position[2]),
            };
            if let Ok(raw) = fastnbt::to_bytes(&coat) {
                mob.set_data(ORCA_COAT, &raw);
            }
            coat
        });
    let disabled = mobs::require_lifecycle().is_ok_and(|life| life.no_ai(mob) == Some(true));
    let pose = match (disabled, limit) {
        (false, 8) => "bite",
        (false, 20) => "tailswing",
        _ => "",
    };
    let variant = ["ne", "nw", "se", "sw"][usize::from(coat.quadrant)];
    publish(world, mob, pose, variant);
}

pub(super) fn publish(world: World<'_>, mob: Entity<'_>, pose: &str, variant: &str) {
    if let Ok(presentation) = mobs::require_presentation() {
        presentation.set(world, mob, pose, variant);
    }
}

pub(super) fn overlay(world: World<'_>, mob: Entity<'_>, name: &str) {
    if let Ok(client) = moddedmc_api::client_presentation::require() {
        client.set_mob_overlay(world, mob, name);
    }
}

pub(super) fn named(mob: Entity<'_>, fragment: &str) -> bool {
    mobs::require_lifecycle()
        .ok()
        .and_then(|life| life.name(mob))
        .is_some_and(|name| name.to_ascii_lowercase().contains(fragment))
}

fn whale_coat(albino: bool, closed: bool) -> &'static str {
    match (albino, closed) {
        (false, false) => "",
        (false, true) => "sleeping",
        (true, false) => "albino",
        (true, true) => "albino_sleeping",
    }
}

pub(super) fn whale(
    world: World<'_>,
    mob: Entity<'_>,
    albino: bool,
    sleeping: bool,
    beached: bool,
    charging: bool,
) {
    let pose = if beached {
        "beached"
    } else if sleeping {
        "sleep"
    } else if charging {
        "charge"
    } else {
        ""
    };
    publish(world, mob, pose, whale_coat(albino, sleeping || beached));
}

pub(super) fn platypus(
    world: World<'_>,
    mob: Entity<'_>,
    fedora: bool,
    digging: bool,
    swimming: bool,
) {
    let pose = if digging {
        "dig"
    } else if swimming {
        "swim"
    } else {
        ""
    };
    publish(
        world,
        mob,
        pose,
        if named(mob, "perry") { "perry" } else { "" },
    );
    overlay(world, mob, if fedora { "fedora" } else { "" });
}

pub(super) fn mungus(world: World<'_>, mob: Entity<'_>, beam: bool) {
    publish(world, mob, "", "");
    // Only one conditional overlay can accompany the permanent sack material.
    let layer = if named(mob, "drip") {
        "shoes"
    } else if beam {
        "beam_overlay"
    } else {
        ""
    };
    overlay(world, mob, layer);
}

#[cfg(test)]
mod tests {
    use super::{quadrant, whale_coat};

    #[test]
    fn orca_spawn_quadrants_include_zero_in_south_and_east() {
        assert_eq!(quadrant(0., -0.1), 0);
        assert_eq!(quadrant(-0.1, -0.1), 1);
        assert_eq!(quadrant(0., 0.), 2);
        assert_eq!(quadrant(-0.1, 0.), 3);
    }

    #[test]
    fn whale_sleeping_and_albinism_are_independent() {
        assert_eq!(whale_coat(false, false), "");
        assert_eq!(whale_coat(false, true), "sleeping");
        assert_eq!(whale_coat(true, false), "albino");
        assert_eq!(whale_coat(true, true), "albino_sleeping");
    }
}
