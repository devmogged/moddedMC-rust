//! Transient presentation for the reviewed land mammal models.
use moddedmc_api::{content::World, entities::Entity, mobs};

fn visual_pose(pose: &str, no_ai: bool, odd: bool, sided: bool) -> &str {
    match pose {
        "" if no_ai => "idle",
        "sleeping" if sided && odd => "sleeping_odd",
        "sitting" if sided && odd => "sitting_odd",
        _ => pose,
    }
}

pub(super) fn publish(
    presentation: mobs::MobPresentation,
    world: World<'_>,
    mob: Entity<'_>,
    pose: &str,
    variant: &str,
    sided: bool,
) {
    // NoAI still needs a presentation lease after spawning or reloading.
    // Preserve a real saved pose, including a sleeping or sitting animal.
    let no_ai = pose.is_empty()
        && mobs::require_lifecycle()
            .ok()
            .and_then(|lifecycle| lifecycle.no_ai(mob))
            == Some(true);
    let selected = visual_pose(pose, no_ai, mob.id() % 2 != 0, sided);
    presentation.set(world, mob, selected, variant);
}

pub(super) fn elephant_parts(
    presentation: mobs::MobPresentation,
    world: World<'_>,
    mob: Entity<'_>,
    baby: bool,
    tusked: bool,
) {
    let mut root = mobs::MobPart::new("root");
    if tusked {
        root.scale = [1.1; 3];
    }
    if baby {
        // ModelElephant changes the head pivot from -2 to -10 for calves.
        // Compensate the authored .35 * (24 + 2.8 * 16) root translation.
        root.translation[1] = 0.08;
        let mut head = mobs::MobPart::new("head");
        head.translation[1] = -8.;
        presentation.set_parts(world, mob, &[root, head]);
    } else if tusked {
        presentation.set_parts(world, mob, &[root]);
    } else {
        presentation.set_parts(world, mob, &[]);
    }
}

#[cfg(test)]
mod tests {
    use super::visual_pose;

    #[test]
    fn frozen_mammals_keep_named_states_and_identity_specific_sides() {
        assert_eq!(visual_pose("", true, false, false), "idle");
        assert_eq!(visual_pose("", false, true, false), "");
        assert_eq!(visual_pose("sleeping", true, true, true), "sleeping_odd");
        assert_eq!(visual_pose("sitting", false, true, true), "sitting_odd");
        assert_eq!(visual_pose("sitting", true, true, false), "sitting");
        assert_eq!(visual_pose("attack_left", true, true, true), "attack_left");
    }
}
