//! Native Pewen sapling growth and the release tree's trunk/penumbra topology.
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::{BlockUpdate, Content, UPDATE_ALL, World, WorldExtension},
    fluid_world, tags,
};

pub(crate) const SAPLING: &str = "alexscaves:pewen_sapling";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Log,
    Cap,
    Pines,
    Branch { rotation: usize, pines: bool },
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::RawBrightness)?;
    content.require_extension(WorldExtension::SkyLight)?;
    content.require_extension(WorldExtension::CompareState)?;
    fluid_world::require()?;
    Ok(())
}

fn stage(state: u32) -> Option<bool> {
    let id = crate::CONTENT.get()?.describe_state(state)?;
    match id.strip_prefix(SAPLING)? {
        "[stage=0]" => Some(false),
        "[stage=1]" => Some(true),
        _ => None,
    }
}

pub(crate) fn random_tick(world: World<'_>, pos: Pos, state: u32) -> bool {
    let Some(mature) = stage(state) else {
        return false;
    };
    if world
        .sky_darken()
        .and_then(|dark| world.raw_brightness(pos.offset(0, 1, 0), dark))
        .is_some_and(|light| light >= 9)
        && world.random_int(7) == Some(0)
    {
        advance(world, pos, state, mature);
    }
    true
}

pub(crate) fn bonemeal(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    let mature = stage(state)?;
    if world.random_float()? < 0.45 {
        advance(world, pos, state, mature);
    }
    Some(true)
}

fn advance(world: World<'_>, pos: Pos, state: u32, mature: bool) -> Option<()> {
    if !mature {
        let next = crate::CONTENT
            .get()?
            .state("alexscaves:pewen_sapling[stage=1]")?;
        world.compare_state(pos, state, next);
        return Some(());
    }
    grow(world, pos, state)
}

fn canopy_width(width: i32, diagonal: bool) -> i32 {
    if diagonal && width > 1 {
        width - 1
    } else {
        width
    }
}

fn shape(
    root: Pos,
    height: i32,
    levels: i32,
    mut roll: impl FnMut(i32) -> Option<i32>,
) -> Option<Vec<(Pos, Part)>> {
    let start = height - levels;
    let mut parts = Vec::new();
    // All trunks are written before lateral segments so each branch sees its live support.
    for y in 0..=height {
        parts.push((
            root.offset(0, y, 0),
            if y == height { Part::Cap } else { Part::Log },
        ));
    }
    parts.push((root.offset(0, height + 1, 0), Part::Pines));
    for y in 0..=height {
        if y >= start {
            let width = if y == start { 1 } else { height - y + 1 };
            for (rot, (dx, dz)) in crate::pewen_branch::OFFSETS.into_iter().enumerate() {
                let draw_width = width - roll(1)?;
                let target = canopy_width(draw_width, rot % 2 == 1);
                for distance in 1..=target {
                    parts.push((
                        root.offset(-dx * distance, y, -dz * distance),
                        Part::Branch {
                            rotation: rot,
                            pines: distance == target,
                        },
                    ));
                }
            }
        } else if roll(5)? == 0 {
            let rot = usize::try_from(roll(7)?).ok()?;
            let (dx, dz) = *crate::pewen_branch::OFFSETS.get(rot)?;
            parts.push((
                root.offset(-dx, y, -dz),
                Part::Branch {
                    rotation: rot,
                    pines: true,
                },
            ));
        }
    }
    Some(parts)
}

fn grow(world: World<'_>, root: Pos, expected_sapling: u32) -> Option<()> {
    let content = *crate::CONTENT.get()?;
    let fluid = fluid_world::require().ok()?;
    let tags = tags::require().ok()?;
    let state_at = |pos| fluid.inspect(world, pos);
    let identity = |state| {
        content
            .describe_state(state)
            .map(|s| s.split('[').next().unwrap_or(&s).to_owned())
    };
    let support = identity(state_at(root.offset(0, -1, 0))?.state)?;
    if !tags.contains("block", "minecraft:dirt", &support) {
        return None;
    }
    let height = 11 + world.random_int(10)?;
    let levels = 3 + world.random_int(2)?;
    let replaceable = |pos: Pos| {
        let cell = state_at(pos)?;
        let id = identity(cell.state)?;
        let sapling = pos == root && cell.state == expected_sapling;
        let eligible = cell.replaceable
            || sapling
            || matches!(
                id.as_str(),
                "minecraft:air"
                    | "minecraft:cave_air"
                    | "minecraft:void_air"
                    | "alexscaves:pewen_branch"
            );
        (eligible && cell.fluid.is_none() && !tags.contains("block", "alexscaves:unmovable", &id))
            .then_some(cell.state)
    };
    for y in 0..=(height + 1) {
        // The release trunk and highest tip may overwrite; refuse hard ceilings,
        // unloaded cells and fluids instead of claiming their replacement behavior.
        replaceable(root.offset(0, y, 0))?;
    }
    let start = height - levels;
    for dy in (start - 1)..height {
        for dx in -2..=2 {
            for dz in -2..=2 {
                replaceable(root.offset(dx, dy, dz))?;
            }
        }
    }
    let plan = shape(root, height, levels, |n| world.random_int(n))?;
    let mut edits = Vec::with_capacity(plan.len());
    for (pos, part) in plan {
        let Some(old) = replaceable(pos) else {
            if matches!(part, Part::Branch { .. }) && state_at(pos).is_some() {
                continue;
            }
            return None;
        };
        let next = match part {
            Part::Log => content.state("alexscaves:pewen_log[axis=y]")?,
            Part::Cap => content.state("alexscaves:pewen_wood[axis=y]")?,
            Part::Pines => content.state("alexscaves:pewen_pines")?,
            Part::Branch { rotation, pines } => content.state(&format!(
                "alexscaves:pewen_branch[pines={pines},rotation={rotation},waterlogged=false]"
            ))?,
        };
        edits.push((pos, old, next));
    }
    for (pos, old, next) in edits {
        if old != next
            && !world.compare_transition(
                BlockUpdate {
                    position: pos,
                    state: next,
                    flags: UPDATE_ALL,
                },
                old,
                None,
            )
        {
            return None;
        }
    }
    Some(())
}

#[cfg(test)]
#[test]
fn release_canopy_has_center_cap_and_shorter_diagonal_tip() {
    let root = Pos { x: 0, y: 0, z: 0 };
    let parts = shape(root, 11, 3, |bound| Some(if bound == 5 { 4 } else { 0 })).unwrap();
    assert!(parts.contains(&(root.offset(0, 11, 0), Part::Cap)));
    assert!(parts.contains(&(root.offset(0, 12, 0), Part::Pines)));
    assert!(parts.contains(&(
        root.offset(0, 9, -3),
        Part::Branch {
            rotation: 0,
            pines: true
        }
    )));
    assert!(parts.contains(&(
        root.offset(2, 9, -2),
        Part::Branch {
            rotation: 1,
            pines: true
        }
    )));
    assert!(!parts.iter().any(|(p, _)| *p == root.offset(3, 9, -3)));
}
