//! Create 6.0.10's mechanical belt: `BeltBlock` states, `BeltConnectorItem` and the belt's
//! chain fields. The chain logic itself lives in `kinetics` next to the propagator it feeds.

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, BlockUpdate, Content, ShapeBox, State, World},
    interaction::{UseOnBlock, UseResult},
};

use crate::{
    AXES, DIRECTIONS, SHAFT, StateIds,
    contraption::{PaletteEntry, StructureTransform},
    kinetics::{Belt, Kind, Part, Slope, face_axis, offset, positive},
    states, with_world,
};

pub const BELT: &str = "create:belt";
pub const BELT_CONNECTOR: &str = "create:belt_connector";
/// `CKinetics.maxBeltLength` default.
const MAX_BELT_LENGTH: i32 = 20;
/// `BeltConnectorItem` adds this cooldown after each click.
const CONNECTOR_COOLDOWN: u32 = 5;
/// `Iterate.horizontalDirections` order for registration: south, west, north, east.
const HORIZONTAL: [u8; 4] = [3, 4, 2, 5];

/// Every `HORIZONTAL_FACING`, `SLOPE`, `PART` and `WATERLOGGED` combination.
fn all_states() -> impl Iterator<Item = (Belt, bool)> {
    HORIZONTAL.into_iter().flat_map(|facing| {
        Slope::ALL.into_iter().flat_map(move |slope| {
            Part::ALL.into_iter().flat_map(move |part| {
                [false, true].map(move |wet| {
                    (
                        Belt {
                            facing,
                            slope,
                            part,
                        },
                        wet,
                    )
                })
            })
        })
    })
}

pub fn properties(belt: Belt, wet: bool) -> String {
    format!(
        "facing={},part={},slope={},waterlogged={wet}",
        DIRECTIONS[usize::from(belt.facing)],
        belt.part.name(),
        belt.slope.name()
    )
}

pub(crate) fn casing_properties(belt: Belt, wet: bool, cased: bool) -> String {
    let properties = properties(belt, wet);
    if cased {
        format!("casing=true,{properties}")
    } else {
        properties
    }
}

fn casing_states() -> impl Iterator<Item = (Belt, bool, bool)> {
    // Existing worlds use the original property keys for bare belts.
    all_states()
        .map(|(belt, wet)| (belt, wet, false))
        .chain(all_states().map(|(belt, wet)| (belt, wet, true)))
}

/// `BeltBlock.transform`. The endpoint swap belongs to yaw rotation only.
pub fn transform(
    mut entry: PaletteEntry,
    transform: StructureTransform,
    turns: i32,
) -> Option<PaletteEntry> {
    let direction = entry.properties.get("facing")?;
    let facing = HORIZONTAL
        .into_iter()
        .find(|&face| DIRECTIONS[usize::from(face)] == direction)?;
    let slope = entry.properties.get("slope")?;
    let slope = Slope::ALL.into_iter().find(|kind| kind.name() == slope)?;
    let part = entry.properties.get("part")?;
    let part = Part::ALL.into_iter().find(|kind| kind.name() == part)?;
    let mut belt = Belt {
        facing,
        slope,
        part,
    };
    if transform.axis == 1 {
        belt.facing = transform.rotate_face(facing);
        if slope == Slope::Vertical && positive(facing) != positive(belt.facing) {
            belt.part = match part {
                Part::Start => Part::End,
                Part::End => Part::Start,
                _ => part,
            };
        }
    } else {
        belt = transform_inner(belt, transform.axis, turns);
    }
    entry
        .properties
        .insert("facing".into(), DIRECTIONS[usize::from(belt.facing)].into());
    entry
        .properties
        .insert("slope".into(), belt.slope.name().into());
    entry
        .properties
        .insert("part".into(), belt.part.name().into());
    Some(entry)
}

/// `BeltBlock.transformInner` iterates the Java rotation's clockwise ordinal.
fn transform_inner(mut belt: Belt, rotation_axis: u8, turns: i32) -> Belt {
    let opposite_slope = |slope| {
        if slope == Slope::Upward {
            Slope::Downward
        } else {
            Slope::Upward
        }
    };
    if belt.slope.diagonal() && face_axis(belt.facing) == rotation_axis {
        if turns == 2 {
            belt.facing ^= 1;
            belt.slope = opposite_slope(belt.slope);
        }
        return belt;
    }

    for _ in 0..4 - turns {
        let face = belt.facing;
        let axis = face_axis(face);
        let parallel = axis == rotation_axis;
        let counter_clockwise = || match face {
            2 => 4,
            4 => 3,
            3 => 5,
            _ => 2,
        };
        (belt.facing, belt.slope) = match belt.slope {
            Slope::Vertical if parallel => (counter_clockwise(), Slope::Sideways),
            Slope::Vertical => (if axis == 2 { face ^ 1 } else { face }, Slope::Horizontal),
            Slope::Sideways if parallel => (face, Slope::Horizontal),
            Slope::Sideways => (counter_clockwise(), Slope::Vertical),
            Slope::Horizontal if parallel => (face, Slope::Sideways),
            Slope::Horizontal => (if axis == 2 { face } else { face ^ 1 }, Slope::Vertical),
            Slope::Upward | Slope::Downward => {
                if positive(face) ^ (belt.slope == Slope::Downward) ^ (axis == 2) {
                    (face, opposite_slope(belt.slope))
                } else {
                    (face ^ 1, belt.slope)
                }
            }
        };
    }
    belt
}

/// `AngleHelper.horizontalAngle`.
pub(crate) const fn horizontal_angle(facing: u8) -> i16 {
    match facing {
        2 => 180,
        4 => 270,
        5 => 90,
        _ => 0,
    }
}

/// The top partial `BeltRenderer` draws for this state, with the blockstate rotation that
/// matches its pose. Sideways belts also need a Z rotation that blockstates can't express.
fn model(belt: Belt) -> (&'static str, i16, i16) {
    let diagonal = belt.slope.diagonal();
    let (mut start, mut end) = (belt.part == Part::Start, belt.part == Part::End);
    let positive = matches!(belt.facing, 3 | 5);
    if belt.slope == Slope::Downward || belt.slope == Slope::Vertical && positive {
        std::mem::swap(&mut start, &mut end);
    }
    let model = match (diagonal, start, end) {
        (true, true, _) => "create:block/belt/diagonal_start",
        (true, _, true) => "create:block/belt/diagonal_end",
        (true, ..) => "create:block/belt/diagonal_middle",
        (false, true, _) => "create:block/belt/start",
        (false, _, true) => "create:block/belt/end",
        (false, ..) => "create:block/belt/middle",
    };
    let pose_y = horizontal_angle(belt.facing)
        + if belt.slope == Slope::Upward { 180 } else { 0 }
        + if belt.slope == Slope::Sideways {
            270
        } else {
            0
        };
    let pose_x = if !diagonal && belt.slope != Slope::Horizontal {
        90
    } else {
        0
    };
    // Blockstate rotations turn the other way round from PoseStack's.
    (model, (360 - pose_x) % 360, (720 - pose_y) % 360)
}

/// `BeltRenderer`'s pulley pose as a quaternion, before it spins on the belt's axis.
fn pulley_orientation(axis: u8) -> [f32; 4] {
    const H: f32 = std::f32::consts::FRAC_1_SQRT_2;
    match axis {
        0 => [0.5, 0.5, -0.5, 0.5],
        1 => [1.0, 0.0, 0.0, 0.0],
        _ => [H, 0.0, 0.0, H],
    }
}

/// The flat belt halves from `BeltShapes`, as one box per state.
fn shape(belt: Belt) -> ShapeBox {
    let along_x = face_axis(belt.facing) == 0;
    let (min, max) = match (belt.slope, along_x) {
        (Slope::Vertical, false) => ([1, 0, 3], [15, 16, 13]),
        (Slope::Vertical, true) => ([3, 0, 1], [13, 16, 15]),
        (Slope::Sideways, false) => ([3, 1, 0], [13, 15, 16]),
        (Slope::Sideways, true) => ([0, 1, 3], [16, 15, 13]),
        (_, false) => ([1, 3, 0], [15, 13, 16]),
        (_, true) => ([0, 3, 1], [16, 13, 15]),
    };
    ShapeBox { min, max }
}

pub fn register(content: &Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let rows: Vec<_> = casing_states()
        .map(|(belt, wet, cased)| {
            let (model, x, y) = model(belt);
            let rotating = if belt.has_pulley() {
                "create:block/belt_pulley"
            } else {
                ""
            };
            let mut outline = vec![shape(belt)];
            if cased && let Some(casing) = crate::belt_casing::shape(belt) {
                outline.push(casing);
            }
            (
                casing_properties(belt, wet, cased),
                model,
                x,
                y,
                rotating,
                belt,
                outline,
            )
        })
        .collect();
    let states: Vec<_> = rows
        .iter()
        .map(|(properties, model, x, y, rotating, belt, shape)| State {
            properties,
            physical: "minecraft:gray_wool",
            model,
            rotating_model: rotating,
            x: *x,
            y: *y,
            orientation: pulley_orientation(Kind::Belt(*belt).axis()),
            shape,
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: BELT,
            display_name: "Mechanical Belt",
            entity: "create:belt",
            item_model: "create:item/belt_connector",
            states: &states,
        },
        None,
    )
}

pub fn add_states(ids: &mut StateIds, content: Content) {
    for (belt, wet, cased) in casing_states() {
        ids.add(
            content,
            BELT,
            &casing_properties(belt, wet, cased),
            Some(Kind::Belt(belt)),
        );
    }
}

/// `BeltConnectorItem.useOn`.
pub fn use_on_block(context: &mut UseOnBlock<'_>) -> UseResult {
    if context.item != BELT_CONNECTOR {
        return UseResult::Pass;
    }
    if context.player.is_some() && context.sneaking {
        return if context.stack.set_data(&[]) {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    }
    let Some(states) = states() else {
        return UseResult::Pass;
    };
    let world = context.world;
    let Some(dimension) = world.dimension_id() else {
        return UseResult::Fail;
    };
    let pos = context.position;
    let valid_axis = shaft_axis(world, states, pos).is_some();
    let selection = context.stack.data().unwrap_or_default();
    let mut first = decode_pos(&selection, dimension);
    if first.is_none() && !selection.is_empty() {
        // A selection without a matching dimension cannot identify the original shaft.
        return if context.stack.set_data(&[]) {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    }
    if let Some(first_pulley) = first
        && (shaft_axis(world, states, first_pulley).is_none()
            || !closer_than(first_pulley, pos, MAX_BELT_LENGTH * 2))
    {
        context.stack.set_data(&[]);
        first = None;
    }
    if !valid_axis || context.player.is_none() {
        return UseResult::Fail;
    }
    if let Some(first) = first {
        if !can_connect(world, states, first, pos) {
            return UseResult::Fail;
        }
        if first != pos {
            if !create_belts(world, states, first, pos) {
                return UseResult::Fail;
            }
            if !context.creative {
                context.stack.shrink(1);
            }
        }
        if context.stack.count() > 0 {
            context.stack.set_data(&[]);
            context.cooldown(CONNECTOR_COOLDOWN);
        }
        return UseResult::Success;
    }
    if !context.stack.set_data(&encode_pos(pos, dimension)) {
        return UseResult::Fail;
    }
    context.cooldown(CONNECTOR_COOLDOWN);
    UseResult::Success
}

fn encode_pos(pos: Pos, dimension: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(12 + dimension.len());
    for value in [pos.x, pos.y, pos.z] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(dimension.as_bytes());
    bytes
}

fn decode_pos(bytes: &[u8], dimension: &str) -> Option<Pos> {
    let (position, saved_dimension) = bytes.split_at_checked(12)?;
    if saved_dimension != dimension.as_bytes() {
        return None;
    }
    let ([x, y, z], []) = position.as_chunks::<4>() else {
        return None;
    };
    Some(Pos {
        x: i32::from_le_bytes(*x),
        y: i32::from_le_bytes(*y),
        z: i32::from_le_bytes(*z),
    })
}

/// `Vec3i.closerThan`.
fn closer_than(a: Pos, b: Pos, distance: i32) -> bool {
    let d = [a.x - b.x, a.y - b.y, a.z - b.z].map(i64::from);
    d.iter().map(|d| d * d).sum::<i64>() < i64::from(distance) * i64::from(distance)
}

fn state_at(world: World<'_>, pos: Pos) -> Option<u32> {
    let mut state = [content::UNLOADED_STATE];
    (world.read(&[pos], &mut state) && state[0] != content::UNLOADED_STATE).then_some(state[0])
}

/// `BeltConnectorItem.validateAxis`: a loaded shaft, returning its axis.
fn shaft_axis(world: World<'_>, states: &StateIds, pos: Pos) -> Option<u8> {
    match states.kind(state_at(world, pos)?) {
        Some(Kind::Shaft(axis)) => Some(axis),
        _ => None,
    }
}

/// `BlockState.canBeReplaced` for the blocks a belt can run through.
fn replaceable(states: &StateIds, state: u32) -> bool {
    states.replaceable.contains(&state)
}

/// `BeltConnectorItem.canConnect`.
fn can_connect(world: World<'_>, states: &StateIds, first: Pos, second: Pos) -> bool {
    let (Some(shaft_axis), Some(second_axis)) = (
        shaft_axis(world, states, first),
        shaft_axis(world, states, second),
    ) else {
        return false;
    };
    if !closer_than(second, first, MAX_BELT_LENGTH) {
        return false;
    }
    let diff = [second.x - first.x, second.y - first.y, second.z - first.z];
    let [x, y, z] = diff.map(i32::abs);
    let sames = i32::from(x == y) + i32::from(y == z) + i32::from(z == x);
    if diff[usize::from(shaft_axis)] != 0 || sames != 1 || shaft_axis != second_axis {
        return false;
    }
    if shaft_axis == 1 && x != 0 && z != 0 {
        return false;
    }
    let speeds = with_world(world, |kinetics| {
        Some((kinetics.get(first)?.speed, kinetics.get(second)?.speed))
    });
    let Some((speed1, speed2)) = speeds else {
        return false;
    };
    if speed1.signum() != speed2.signum() && speed1 != 0.0 && speed2 != 0.0 {
        return false;
    }
    let step = diff.map(i32::signum);
    let mut current = offset(first, step);
    for _ in 0..1000 {
        if current == second {
            break;
        }
        let Some(state) = state_at(world, current) else {
            return false;
        };
        if states.kind(state) != Some(Kind::Shaft(shaft_axis)) && !replaceable(states, state) {
            return false;
        }
        current = offset(current, step);
    }
    true
}

/// `BeltConnectorItem.getFacingFromTo`.
fn facing_from_to(start: Pos, end: Pos) -> u8 {
    let along_z = start.x == end.x;
    let diff = [end.x - start.x, end.y - start.y, end.z - start.z];
    let positive = if diff[0] == 0 && diff[2] == 0 {
        diff[1] > 0
    } else if along_z {
        diff[2] > 0
    } else {
        diff[0] > 0
    };
    match (along_z, positive) {
        (true, true) => 3,
        (true, false) => 2,
        (false, true) => 5,
        (false, false) => 4,
    }
}

/// `BeltConnectorItem.getSlopeBetween`.
const fn slope_between(start: Pos, end: Pos) -> Slope {
    let dy = end.y - start.y;
    if dy == 0 {
        Slope::Horizontal
    } else if end.x != start.x || end.z != start.z {
        if dy > 0 {
            Slope::Upward
        } else {
            Slope::Downward
        }
    } else {
        Slope::Vertical
    }
}

/// `BeltConnectorItem.getBeltChainBetween`.
fn chain_between(start: Pos, end: Pos, slope: Slope, facing: u8) -> Vec<Pos> {
    let probe = Belt {
        facing,
        slope,
        part: Part::Middle,
    };
    let mut positions = vec![start];
    let mut current = start;
    for _ in 0..1000 {
        let Some(next) = probe.next_segment(current, true) else {
            break;
        };
        if next == end {
            break;
        }
        positions.push(next);
        current = next;
    }
    positions.push(end);
    positions
}

/// `BeltConnectorItem.createBelts`. Each segment replaces what was there; the kinetic block
/// entities follow from the state changes on the next tick.
fn create_belts(world: World<'_>, states: &StateIds, start: Pos, end: Pos) -> bool {
    let Some(updates) = plan_belts(states, start, end, |pos| state_at(world, pos)) else {
        return false;
    };
    // The host validates every position and state before writing the batch. Replacing
    // shafts directly also avoids destroying any blocks before that validation.
    world.write(&updates) == updates.len()
}

fn plan_belts(
    states: &StateIds,
    start: Pos,
    end: Pos,
    mut read: impl FnMut(Pos) -> Option<u32>,
) -> Option<Vec<BlockUpdate>> {
    let Kind::Shaft(axis) = states.kind(read(start)?)? else {
        return None;
    };
    let mut slope = slope_between(start, end);
    let mut facing = facing_from_to(start, end);
    if end.x - start.x == end.z - start.z {
        // Diagonal ties between X and Z: use the axis across the start shaft.
        let across_x = axis != 0;
        let positive = matches!(facing, 3 | 5);
        facing = match (across_x, positive) {
            (true, true) => 5,
            (true, false) => 4,
            (false, true) => 3,
            (false, false) => 2,
        };
    }
    let positions = chain_between(start, end, slope, facing);
    let mut updates = Vec::with_capacity(positions.len());
    for &pos in &positions {
        let existing = read(pos)?;
        let pulley = states.kind(existing) == Some(Kind::Shaft(axis));
        if states.unbreakable.contains(&existing)
            || (!pulley && (pos == start || pos == end || !replaceable(states, existing)))
        {
            return None;
        }
        let mut part = if pos == start {
            Part::Start
        } else if pos == end {
            Part::End
        } else {
            Part::Middle
        };
        if part == Part::Middle && pulley {
            part = Part::Pulley;
        }
        if pulley && axis == 1 {
            slope = Slope::Sideways;
        }
        let wet = states.wet(existing);
        let belt = Belt {
            facing,
            slope,
            part,
        };
        let state = states.lookup(&format!("{BELT}[{}]", properties(belt, wet)))?;
        updates.push(BlockUpdate {
            position: pos,
            state,
            flags: content::UPDATE_ALL,
        });
    }
    Some(updates)
}

/// The shaft (or air) a removed belt segment leaves behind, keeping its water.
pub fn leftover(states: &StateIds, kind: Option<Kind>, wet: bool) -> Option<u32> {
    match kind {
        Some(Kind::Shaft(axis)) => states.lookup(&format!(
            "{SHAFT}[axis={},waterlogged={wet}]",
            AXES[usize::from(axis)]
        )),
        _ => states.lookup(if wet {
            "minecraft:water"
        } else {
            "minecraft:air"
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn belt_plan_requires_every_segment_and_state() {
        let start = Pos { x: 0, y: 0, z: 0 };
        let middle = Pos { x: 1, ..start };
        let end = Pos { x: 2, ..start };
        let mut states = StateIds::default();
        states.by_id.insert(
            1,
            crate::KnownState {
                selector: SHAFT.into(),
                block: SHAFT,
                kind: Some(Kind::Shaft(2)),
            },
        );
        states.replaceable.insert(0);
        for (id, part) in [(2, Part::Start), (3, Part::Middle), (4, Part::End)] {
            let belt = Belt {
                facing: 5,
                slope: Slope::Horizontal,
                part,
            };
            states
                .by_selector
                .insert(format!("{BELT}[{}]", properties(belt, false)), id);
        }
        let read = |pos| Some(if pos == middle { 0 } else { 1 });
        let updates = plan_belts(&states, start, end, read).unwrap();
        assert_eq!(
            updates
                .iter()
                .map(|update| update.state)
                .collect::<Vec<_>>(),
            [2, 3, 4]
        );
        assert!(
            plan_belts(&states, start, end, |pos| {
                if pos == end { None } else { read(pos) }
            })
            .is_none()
        );
        assert!(
            plan_belts(&states, start, end, |pos| {
                if pos == middle { Some(99) } else { read(pos) }
            })
            .is_none()
        );
        states.by_selector.retain(|_, id| *id != 4);
        assert!(plan_belts(&states, start, end, read).is_none());
    }
}
