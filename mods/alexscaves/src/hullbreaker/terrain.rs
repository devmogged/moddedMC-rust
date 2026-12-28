//! The released player-targeted bash edits only the loaded head sweep.

use moddedmc_api::{
    InterfaceUnavailable,
    abi::{self, BlockUpdate, EntityView, Pos},
    content::{self, Content, World, WorldExtension},
    entities::Entity,
    mobs, tags,
};

pub(super) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for extension in [
        WorldExtension::BlastResistance,
        WorldExtension::DescribeState,
        WorldExtension::CompareTransition,
        WorldExtension::EntityBlockBreak,
    ] {
        content.require_extension(extension)?;
    }
    content::require_selection_shape()?;
    Ok(())
}

// Java Math.round, including its ties toward positive infinity.
fn grid(value: f64) -> i32 {
    (value + 0.5).floor() as i32
}

pub(super) fn bash(world: World<'_>, mob: Entity<'_>, view: EntityView) -> bool {
    if mobs::require()
        .ok()
        .and_then(|mobs| mobs.boolean_gamerule(world, "minecraft:mob_griefing"))
        != Some(true)
    {
        return false;
    }
    let (Some(head), Ok(content), Ok(outline), Ok(tags)) = (
        super::body::head_region(world, mob),
        content::require(),
        content::require_selection_shape(),
        tags::require(),
    ) else {
        return false;
    };
    let (Some(air), Some(water)) = (
        content.state("minecraft:air"),
        content.state("minecraft:water[level=0]"),
    ) else {
        return false;
    };
    let look = super::body::rotate([0.0, 0.0, 1.0], view.pitch, view.yaw);
    let inflate = f64::from(1.2_f32);
    let low: [i32; 3] = std::array::from_fn(|axis| {
        grid(head.min[axis] + view.position[axis] + look[axis] - inflate)
    });
    let high: [i32; 3] = std::array::from_fn(|axis| {
        grid(head.max[axis] + view.position[axis] + look[axis] + inflate)
    });
    let mut count = 0;
    for x in low[0]..=high[0] {
        for y in low[1].saturating_sub(1)..=high[1].saturating_add(1).min(127) {
            for z in low[2]..=high[2] {
                let pos = Pos { x, y, z };
                let Some(state) = world.block_state(pos).filter(|&state| state != air) else {
                    continue;
                };
                if !world
                    .blast_resistance(pos)
                    .is_some_and(|value| value <= 15.0)
                    || !outline
                        .read(world, pos)
                        .is_some_and(|shape| !shape.is_empty())
                {
                    continue;
                }
                let Some(owner) = content.describe_state(state) else {
                    continue;
                };
                let block = owner.split('[').next().unwrap_or(&owner);
                if tags.contains("block", "alexscaves:unmovable", block)
                    || world.break_block_as_entity(mob, pos, state, true) != Some(true)
                {
                    continue;
                }
                count += 1;
                if tags.contains("block", "minecraft:ice", block) {
                    world.compare_transition(
                        BlockUpdate {
                            position: pos,
                            state: water,
                            flags: abi::UPDATE_ALL,
                        },
                        air,
                        None,
                    );
                }
            }
        }
    }
    if count > 0 {
        let [x, y, z] = mob.view().map_or(view.motion, |now| now.motion);
        let drag = f64::from(0.6_f32).powi(count);
        mob.change(&abi::EntityChange {
            mask: abi::SET_MOTION,
            motion: [x * drag, y, z * drag],
            ..Default::default()
        });
    }
    count > 0
}
