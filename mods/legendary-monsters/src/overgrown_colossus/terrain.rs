//! Conservative subset of the 2.2.4 destroy() call. The host enforces
//! entity-change and protected-block vetoes, not arbitrary Forge hooks.
use moddedmc_api::{
    Pos,
    content::{UNLOADED_STATE, World},
    entities::Entity,
};

use super::{Action, ID};
use crate::{CONTENT, MOBS, release_entities};

fn ordinary(selector: &str) -> bool {
    // Exact property-free vanilla states only. In particular do not infer
    // destructibility of custom blocks from carrier, hardness or material.
    matches!(
        selector,
        "minecraft:glass"
            | "minecraft:stone"
            | "minecraft:cobblestone"
            | "minecraft:mossy_cobblestone"
            | "minecraft:stone_bricks"
            | "minecraft:mossy_stone_bricks"
            | "minecraft:cracked_stone_bricks"
            | "minecraft:granite"
            | "minecraft:andesite"
            | "minecraft:diorite"
            | "minecraft:tuff"
            | "minecraft:dirt"
            | "minecraft:coarse_dirt"
            | "minecraft:gravel"
            | "minecraft:sand"
            | "minecraft:red_sand"
            | "minecraft:sandstone"
            | "minecraft:red_sandstone"
            | "minecraft:clay"
    )
}

fn cells([x, y, z]: [f64; 3]) -> Vec<Pos> {
    if [x, y, z]
        .iter()
        .any(|v| !v.is_finite() || v.abs() > 30_000_000.0)
    {
        return Vec::new();
    }
    let Some(row) = release_entities::SPECIES.iter().find(|s| s.mob.id == ID) else {
        return Vec::new();
    };
    let [width, height, _] = row.dimensions;
    // Only the reviewed, unscaled body. Never widen this scan implicitly.
    if width != 2.0 || height != 2.6 {
        return Vec::new();
    }
    let radius = f64::from(width) * 0.5 + 0.5;
    // BlockPos.betweenClosed advances X first. Despite the inflated AABB
    // the release starts at floor(getY()), not at floor(minY - 0.2).
    let mut cells = Vec::with_capacity(64);
    for z in (z - radius).floor() as i32..=(z + radius).floor() as i32 {
        for y in y.floor() as i32..=(y + f64::from(height) + 0.2).floor() as i32 {
            for x in (x - radius).floor() as i32..=(x + radius).floor() as i32 {
                cells.push(Pos { x, y, z });
            }
        }
    }
    cells
}

fn eligible(
    block_entity: Option<bool>,
    fluid: Option<&str>,
    draw: Option<i32>,
    hardness: Option<f32>,
) -> bool {
    // Upstream may destroy block entities. Never use that branch here:
    // no container or unreviewed storage should be touched by this path.
    block_entity == Some(false)
        && fluid == Some("minecraft:empty")
        && matches!(draw, Some(1..=5))
        && hardness.is_some_and(|n| n.is_finite() && n >= 0.0)
}

pub(super) fn clear_path(world: World<'_>, mob: Entity<'_>, at: [f64; 3], action: Action) {
    if !matches!(action, Action::Charge | Action::Lunge) {
        return;
    }
    let (Some(mobs), Some(content)) = (MOBS.get(), CONTENT.get()) else {
        return;
    };
    if mobs.boolean_gamerule(world, "minecraft:mob_griefing") != Some(true)
        || mob.attribute_value("minecraft:scale") != Some(1.0)
    {
        return;
    }
    let positions = cells(at);
    let mut states = [UNLOADED_STATE; 64];
    if positions.is_empty() || !world.read(&positions, &mut states[..positions.len()]) {
        return;
    }
    let air = content.state("minecraft:air");
    for (pos, state) in positions.into_iter().zip(states) {
        if state == UNLOADED_STATE
            || Some(state) == air
            || !content
                .describe_state(state)
                .as_deref()
                .is_some_and(ordinary)
        {
            continue;
        }
        if eligible(
            world
                .block_movement_properties(pos)
                .map(|p| p.has_block_entity),
            world.fluid_id(pos).as_deref(),
            mob.combat_random_int(6),
            world.destroy_speed(pos),
        ) {
            // Rechecks state and gamerule around the host veto event. Never
            // fall back to raw removal; 2.2.4 requests no normal drops.
            world.break_block_as_entity(mob, pos, state, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_starts_at_feet_and_follows_between_closed_order() {
        let body = cells([-0.5, 160.0, 0.5]);
        assert_eq!(body.len(), 48);
        assert_eq!(
            body[0],
            Pos {
                x: -2,
                y: 160,
                z: -1
            }
        );
        assert_eq!(
            body[3],
            Pos {
                x: 1,
                y: 160,
                z: -1
            }
        );
        assert_eq!(
            body[4],
            Pos {
                x: -2,
                y: 161,
                z: -1
            }
        );
        assert_eq!(body[47], Pos { x: 1, y: 162, z: 2 });
        assert_eq!(cells([0.0, -0.25, 0.0]).len(), 64);
        assert!(cells([f64::NAN, 0.0, 0.0]).is_empty());
        assert!(cells([1.0e25, 0.0, 0.0]).is_empty());
    }

    #[test]
    fn no_inferred_carriers_inventory_fluids_or_special_states() {
        assert!(ordinary("minecraft:glass"));
        assert!(ordinary("minecraft:stone"));
        for id in [
            "minecraft:air",
            "minecraft:water",
            "minecraft:bedrock",
            "minecraft:chest",
            "minecraft:stone[custom=true]",
            "other:glass",
            "minecraft:barrier",
            "minecraft:spawner",
        ] {
            assert!(!ordinary(id));
        }
    }

    #[test]
    fn one_in_six_skips_and_every_unavailable_input_vetoes() {
        let empty = Some("minecraft:empty");
        let no_entity = Some(false);
        for i in -1..=6 {
            assert_eq!(
                eligible(no_entity, empty, Some(i), Some(1.5)),
                (1..=5).contains(&i)
            );
        }
        for be in [None, Some(true)] {
            assert!(!eligible(be, empty, Some(1), Some(1.5)));
        }
        for fluid in [None, Some("minecraft:water")] {
            assert!(!eligible(no_entity, fluid, Some(1), Some(1.5)));
        }
        for speed in [None, Some(-1.0), Some(f32::NAN)] {
            assert!(!eligible(no_entity, empty, Some(1), speed));
        }
        assert!(!eligible(no_entity, empty, None, Some(1.5)));
    }
}
