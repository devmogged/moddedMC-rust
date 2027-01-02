//! Render-only state shared by the reviewed Alex's Mobs 1.22.9 rigs.
//! Existing lifecycle callbacks publish these transforms for AI and NoAI mobs.
use moddedmc_api::{
    client_presentation,
    content::World,
    entities::Entity,
    mobs::{self, MobPart},
};

fn gorilla_coat(name: &str, silverback: bool) -> &'static str {
    let name = name.to_lowercase();
    if name.contains("funky") && name.contains("kong") {
        "funky"
    } else if name == "dk" || (name.contains("donkey") && name.contains("kong")) {
        "dk"
    } else if silverback {
        "silverback"
    } else {
        ""
    }
}

pub(super) fn baby(mob: Entity<'_>) -> bool {
    mobs::require_lifecycle()
        .ok()
        .and_then(|lifecycle| lifecycle.age(mob))
        .is_some_and(|age| age < 0)
}

pub(super) fn root(world: World<'_>, mob: Entity<'_>, scale: f32, translation: [f32; 3]) {
    if let Ok(presentation) = mobs::require_presentation() {
        if scale == 1.0 && translation == [0.0; 3] {
            presentation.set_parts(world, mob, &[]);
        } else {
            let mut root = MobPart::new("root");
            root.scale = [scale; 3];
            root.translation = translation;
            presentation.set_parts(world, mob, &[root]);
        }
    }
}

pub(super) fn gorilla(
    world: World<'_>,
    mob: Entity<'_>,
    pose: &str,
    silverback: bool,
    young: bool,
) {
    let name = mobs::require_lifecycle()
        .ok()
        .and_then(|lifecycle| lifecycle.name(mob))
        .unwrap_or_default();
    let variant = gorilla_coat(&name, silverback);
    let pose = if young && mob.vehicle().is_some() {
        "ride"
    } else {
        pose
    };
    if let Ok(presentation) = mobs::require_presentation() {
        presentation.set(world, mob, pose, variant);
    }
    // The baby factor is local to the authored root. Silverback is adult-only.
    root(
        world,
        mob,
        if silverback && !young { 1.3 } else { 1.0 },
        [0.0; 3],
    );
}

pub(super) fn overlay(world: World<'_>, mob: Entity<'_>, key: &str) {
    if let Ok(client) = client_presentation::require() {
        client.set_mob_overlay(world, mob, key);
    }
}

pub(super) fn rhino(world: World<'_>, mob: Entity<'_>, potion: bool) {
    if let Ok(presentation) = mobs::require_presentation() {
        if baby(mob) {
            let mut horns = MobPart::new("horns");
            horns.visible = false;
            let mut root = MobPart::new("root");
            // 0.5 * (24 + 16 * 1.3) - 24, in model pixels.
            root.translation = [0.0, -1.6, 0.0];
            presentation.set_parts(world, mob, &[root, horns]);
        } else {
            presentation.set_parts(world, mob, &[]);
        }
    }
    // shortcut: the current pack overlay interface has no RGB multiplier.
    overlay(world, mob, if potion { "potion" } else { "" });
}

pub(super) fn dropbear(world: World<'_>, mob: Entity<'_>, pose: &str, inverted: bool) {
    if let Ok(presentation) = mobs::require_presentation() {
        presentation.set(world, mob, pose, "");
        if inverted {
            let mut body = MobPart::new("body");
            body.translation = [0.0, 1.0, 0.0];
            body.rotation = [0.0, 0.0, std::f32::consts::PI];
            presentation.set_parts(world, mob, &[body]);
        } else {
            presentation.set_parts(world, mob, &[]);
        }
    }
}

pub(super) fn farseer(
    world: World<'_>,
    mob: Entity<'_>,
    emerging: bool,
    beam: bool,
    hands: [u8; 4],
) {
    let Ok(presentation) = mobs::require_presentation() else {
        return;
    };
    let beam =
        beam && !emerging && !mobs::require_lifecycle().is_ok_and(|l| l.no_ai(mob) == Some(true));
    // shortcut: the host exposes living-attacker time but no full hurtTime sample.
    let scarred = mobs::require()
        .ok()
        .and_then(|m| m.last_hurt_by_mob(mob))
        .zip(world.game_time())
        .is_some_and(|((_, hit), now)| (0..10).contains(&now.saturating_sub(hit)));
    let variant = match (beam, scarred) {
        (false, false) => "normal",
        (true, false) => "angry",
        (false, true) => "scarred",
        (true, true) => "angry_scarred",
    };
    let pose = if emerging {
        "emerge"
    } else if beam {
        "angry"
    } else {
        ""
    };
    presentation.set(world, mob, pose, variant);
    overlay(world, mob, if emerging { "claws" } else { "" });
    let mut parts = Vec::new();
    if !emerging && !beam {
        for (i, progress) in hands.into_iter().enumerate() {
            if progress == 0 {
                continue;
            }
            let weight = f32::from(progress.min(5)) / 5.0;
            let (arm, elbow, hand, sign, x, y) = match i {
                0 => ("leftArm", "leftElbow", "leftHand", 1.0_f32, 4.0, -4.0),
                1 => ("rightArm", "rightElbow", "rightHand", -1.0, -4.0, -4.0),
                2 => ("leftArm2", "leftElbow2", "leftHand2", 1.0, 6.0, 4.0),
                _ => ("rightArm2", "rightElbow2", "rightHand2", -1.0, -6.0, 4.0),
            };
            let mut upper = MobPart::new(arm);
            upper.translation = [x * weight, y * weight, -9.0 * weight];
            upper.rotation[1] = 90.0_f32.to_radians() * sign * weight;
            parts.push(upper);
            for (name, degrees) in [(elbow, -70.0_f32), (hand, -10.0_f32)] {
                let mut part = MobPart::new(name);
                part.rotation[1] = degrees.to_radians() * sign * weight;
                parts.push(part);
            }
        }
    }
    presentation.set_parts(world, mob, &parts);
}

#[cfg(test)]
mod tests {
    use super::gorilla_coat;

    #[test]
    fn named_gorilla_coats_take_precedence_over_silverback() {
        assert_eq!(gorilla_coat("DK", true), "dk");
        assert_eq!(gorilla_coat("Donkey Kong", false), "dk");
        assert_eq!(gorilla_coat("Funky Kong", true), "funky");
        assert_eq!(gorilla_coat("Funky Donkey Kong", true), "funky");
        assert_eq!(gorilla_coat("Kong", true), "silverback");
        assert_eq!(gorilla_coat("Gorilla", false), "");
    }
}
