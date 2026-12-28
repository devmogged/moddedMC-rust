//! Create 6.0.10's AbstractChassisBlock and ChassisBlockEntity.

use std::{
    cmp::Reverse,
    collections::{BTreeMap, BinaryHeap, HashSet, VecDeque},
};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, BlockUpdate, Content, State, UNLOADED_STATE, World},
    interaction::{BlockUseResult, UseBlock},
    services::create_value_settings as settings,
};
use serde::Deserialize;

use crate::{
    AXES, CONTENT, STONE, StateIds, TAGS,
    contraption::{BlockMovement, BlockMovementChecks, PaletteEntry, StructureTransform},
    kinetics::{FACES, face_axis, offset, positive},
    processing_recipes::item_id,
};

const LINEAR: &str = "create:linear_chassis";
const SECONDARY: &str = "create:secondary_linear_chassis";
const RADIAL: &str = "create:radial_chassis";
const BLOCKS: [&str; 3] = [LINEAR, SECONDARY, RADIAL];

pub fn is_chassis(id: &str) -> bool {
    BLOCKS.contains(&id)
}

fn glueable_side(id: &str, axis: u8, face: u8) -> Option<&'static str> {
    if id != RADIAL {
        return (face_axis(face) == axis).then_some(if positive(face) {
            "sticky_top"
        } else {
            "sticky_bottom"
        });
    }
    match (axis, face) {
        (0, 1) | (1, 2) | (2, 1) => Some("sticky_north"),
        (0, 0) | (1, 3) | (2, 0) => Some("sticky_south"),
        (0, 2) | (1 | 2, 4) => Some("sticky_west"),
        (0, 3) | (1 | 2, 5) => Some("sticky_east"),
        _ => None,
    }
}

fn properties(id: &str, axis: u8, glue: u8) -> String {
    let mut properties = format!("axis={}", AXES[usize::from(axis)]);
    for (face, key) in
        (0..6u8).filter_map(|face| glueable_side(id, axis, face).map(|key| (face, key)))
    {
        properties.push_str(&format!(",{key}={}", glue & (1 << face) != 0));
    }
    properties
}

fn variants(id: &str) -> impl Iterator<Item = (u8, u8)> + '_ {
    [1, 0, 2].into_iter().flat_map(move |axis| {
        let permitted = (0..6u8)
            .filter(|&face| glueable_side(id, axis, face).is_some())
            .fold(0u8, |mask, face| mask | (1 << face));
        (0..64)
            .filter(move |mask| mask & !permitted == 0)
            .map(move |mask| (axis, mask))
    })
}

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for (id, name, item_model, block_model) in [
        (
            LINEAR,
            "Linear Chassis",
            "create:item/linear_chassis",
            "create:block/linear_chassis",
        ),
        (
            SECONDARY,
            "Secondary Linear Chassis",
            "create:item/secondary_linear_chassis",
            "create:block/secondary_linear_chassis",
        ),
        (
            RADIAL,
            "Radial Chassis",
            "create:item/radial_chassis",
            "create:block/radial_chassis/base",
        ),
    ] {
        let definitions: Vec<_> = variants(id)
            .map(|(axis, glue)| {
                let shaft = axis_faces(axis);
                let suffix = if id == RADIAL {
                    ""
                } else {
                    match (glue & (1 << shaft[0]) != 0, glue & (1 << shaft[1]) != 0) {
                        (true, true) => "_top_bottom",
                        (true, false) => "_top",
                        (false, true) => "_bottom",
                        (false, false) => "",
                    }
                };
                (
                    axis,
                    properties(id, axis, glue),
                    format!("{block_model}{suffix}"),
                )
            })
            .collect();
        let states: Vec<_> = definitions
            .iter()
            .map(|(axis, properties, model)| State {
                properties,
                physical: STONE,
                model,
                rotating_model: "",
                x: if *axis == 1 { 0 } else { 90 },
                y: if *axis == 2 && id == RADIAL {
                    0
                } else {
                    [90, 0, 180][usize::from(*axis)]
                },
                orientation: crate::relay_orientation(*axis),
                shape: &[],
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id,
                display_name: name,
                entity: "create:chassis",
                item_model,
                states: &states,
            },
            Some(crate::placed_state),
        )?;
        crate::value_settings::add_provider(
            id,
            "ScrollValue",
            "Range of Sticky Sides",
            true,
            settings::read_board::<RangeBoard>,
            settings::write_board::<RangeBoard>,
        )?;
    }
    Ok(())
}

pub fn add_states(content: Content, ids: &mut StateIds) {
    for id in BLOCKS {
        for (axis, glue) in variants(id) {
            ids.add(content, id, &properties(id, axis, glue), None);
        }
    }
}

fn axis_faces(axis: u8) -> [u8; 2] {
    let face = [5, 1, 3][usize::from(axis)];
    [face, face ^ 1]
}

fn read(world: World<'_>, pos: Pos) -> Option<PaletteEntry> {
    let mut state = [UNLOADED_STATE];
    world.read(&[pos], &mut state);
    Some(PaletteEntry::parse(
        &CONTENT.get()?.describe_state(state[0])?,
    ))
}

/// Only matching chassis are part of the bulk setting. A radial chassis
/// follows its axle, while both linear variants follow their own kind across
/// all six faces. The released collector stops scanning a cell at the first
/// unloaded neighbor, but keeps neighbors that were already queued.
fn chassis_neighbors(
    world: World<'_>,
    pos: Pos,
    entry: &PaletteEntry,
    seen: &HashSet<Pos>,
) -> Option<Vec<Pos>> {
    let axis = axis(entry)?;
    let linear = [0, 1, 2, 3, 4, 5];
    let mut axle = axis_faces(axis);
    axle.reverse();
    let faces: &[u8] = if entry.name == RADIAL { &axle } else { &linear };
    let mut neighbors = Vec::new();
    let content = *CONTENT.get()?;
    for &face in faces {
        let neighbor = offset(pos, FACES[usize::from(face)]);
        if entry.name != RADIAL && seen.contains(&neighbor) {
            continue;
        }
        let mut state = [UNLOADED_STATE];
        world.read(&[neighbor], &mut state);
        if state[0] == UNLOADED_STATE {
            break;
        }
        let Some(other) = content
            .describe_state(state[0])
            .map(|s| PaletteEntry::parse(&s))
        else {
            continue;
        };
        if other.name == entry.name && self::axis(&other) == Some(axis) && !seen.contains(&neighbor)
        {
            neighbors.push(neighbor);
        }
    }
    Some(neighbors)
}

fn chassis_group(world: World<'_>, pos: Pos) -> Vec<(Pos, content::EntitySnapshot, PaletteEntry)> {
    let mut group = Vec::new();
    let mut frontier = VecDeque::from([pos]);
    let mut seen = HashSet::new();
    while let Some(pos) = frontier.pop_front() {
        if !seen.insert(pos) {
            continue;
        }
        let Some(state) = world.entity_snapshot(pos) else {
            continue;
        };
        let Some(entry) = CONTENT
            .get()
            .and_then(|content| content.describe_state(state.state))
            .map(|selector| PaletteEntry::parse(&selector))
            .filter(|entry| is_chassis(&entry.name))
        else {
            continue;
        };
        if let Some(neighbors) = chassis_neighbors(world, pos, &entry, &seen) {
            frontier.extend(neighbors);
        }
        group.push((pos, state, entry));
    }
    group
}

fn axis(entry: &PaletteEntry) -> Option<u8> {
    AXES.iter()
        .position(|&axis| {
            entry
                .properties
                .get("axis")
                .is_some_and(|value| value == axis)
        })
        .map(|axis| axis as u8)
}

fn glueable_entry_face(entry: &PaletteEntry, face: u8) -> Option<bool> {
    if face >= 6 {
        return None;
    }
    if !is_chassis(&entry.name) {
        return Some(false);
    }
    Some(glueable_side(&entry.name, axis(entry)?, face).is_some())
}

/// A known loaded chassis face where Super Glue must retain block interaction.
pub(crate) fn glueable_face(world: World<'_>, pos: Pos, face: u8) -> Option<bool> {
    glueable_entry_face(&read(world, pos)?, face)
}

fn sticky(entry: &PaletteEntry, axis: u8, face: u8) -> bool {
    glueable_side(&entry.name, axis, face)
        .and_then(|key| entry.properties.get(key))
        .is_some_and(|value| value == "true")
}

pub fn placed_state(
    world: World<'_>,
    id: &str,
    pos: Pos,
    face: u8,
    look_axis: u8,
    sneak: bool,
) -> Option<u32> {
    let selected = if sneak {
        face_axis(face)
    } else if id != RADIAL {
        read(world, offset(pos, FACES[usize::from(face)]))
            .filter(|entry| matches!(entry.name.as_str(), LINEAR | SECONDARY))
            .and_then(|entry| axis(&entry))
            .unwrap_or(look_axis)
    } else {
        face_axis(face)
    };
    CONTENT
        .get()?
        .state(&format!("{id}[{}]", properties(id, selected, 0)))
}

fn allowed(world: World<'_>, entry: &PaletteEntry, axis_value: u8, pos: Pos, face: u8) -> bool {
    entry.name == RADIAL
        || read(world, offset(pos, FACES[usize::from(face)]))
            .is_some_and(|other| other.name != entry.name || axis(&other) != Some(axis_value))
}

pub fn use_item_on(context: &UseBlock<'_>) -> BlockUseResult {
    let Some(mut entry) = CONTENT
        .get()
        .and_then(|content| content.describe_state(context.state))
        .map(|selector| PaletteEntry::parse(&selector))
    else {
        return BlockUseResult::Pass;
    };
    let Some(axis) = axis(&entry) else {
        return BlockUseResult::Pass;
    };
    let Some(key) = glueable_side(&entry.name, axis, context.face) else {
        return BlockUseResult::TryEmptyHand;
    };
    let stack = context
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes(&bytes).ok());
    let slime = stack.as_ref().and_then(item_id).is_some_and(|id| {
        matches!(id, "minecraft:slime_ball" | "create:super_glue")
            || TAGS
                .get()
                .is_some_and(|tags| tags.contains("item", "c:slime_balls", id))
    });
    let glued = sticky(&entry, axis, context.face);
    if slime && glued {
        for face in 0..6 {
            if let Some(key) = glueable_side(&entry.name, axis, face)
                && allowed(context.world, &entry, axis, context.position, face)
            {
                entry.properties.insert(key.into(), "true".into());
            }
        }
    } else {
        if !slime && (stack.is_some() || !context.sneaking) {
            return BlockUseResult::TryEmptyHand;
        }
        if glued == slime || !allowed(context.world, &entry, axis, context.position, context.face) {
            return BlockUseResult::Pass;
        }
        entry.properties.insert(key.into(), slime.to_string());
    }
    if let Some(state) = entry.state()
        && context.world.write(&[BlockUpdate {
            position: context.position,
            state,
            flags: content::UPDATE_ALL,
        }]) == 1
    {
        return BlockUseResult::Success;
    }
    BlockUseResult::Pass
}

pub fn event(world: World<'_>, states: &StateIds, event: &content::ContentEvent) {
    if !states
        .by_id
        .get(&event.state)
        .is_some_and(|state| matches!(state.block, LINEAR | SECONDARY))
    {
        return;
    }
    let Some(mut entry) = read(world, event.position)
        .filter(|entry| matches!(entry.name.as_str(), LINEAR | SECONDARY))
    else {
        return;
    };
    let Some(axis) = axis(&entry) else { return };
    let mut changed = false;
    for face in axis_faces(axis) {
        let neighbor = offset(event.position, FACES[usize::from(face)]);
        if sticky(&entry, axis, face)
            && read(world, neighbor)
                .is_some_and(|other| other.name == entry.name && self::axis(&other) == Some(axis))
            && let Some(key) = glueable_side(&entry.name, axis, face)
        {
            entry.properties.insert(key.into(), "false".into());
            changed = true;
        }
    }
    if changed && let Some(state) = entry.state() {
        world.write(&[BlockUpdate {
            position: event.position,
            state,
            flags: content::UPDATE_CLIENTS,
        }]);
    }
}

#[derive(Deserialize)]
struct ChassisData {
    #[serde(rename = "ScrollValue")]
    range: i32,
}

fn default_range() -> i32 {
    (crate::server_settings::contraption_limits().chassis_range / 2).max(1)
}

struct RangeBoard;

fn board_snapshot(
    world: World<'_>,
    context: &settings::Context,
) -> Option<(
    content::EntitySnapshot,
    crate::filtering::Compound,
    settings::Reading,
)> {
    let snapshot = world.entity_snapshot(context.position)?;
    if snapshot.state != context.state || snapshot.incarnation != context.incarnation {
        return None;
    }
    let selector = CONTENT.get()?.describe_state(snapshot.state)?;
    if !is_chassis(selector.split('[').next()?) {
        return None;
    }
    match context.purpose {
        settings::COPY => {}
        settings::EDIT => {
            // CenteredSideValueBoxTransform's released 8,8,15.5 voxel
            // location rotates to every side of the Chassis.
            let normal = FACES.get(usize::from(context.face))?;
            let squared = context
                .hit
                .iter()
                .zip(normal)
                .map(|(&hit, &n)| (hit - (0.5 + n as f32 * 7.5 / 16.0)).powi(2))
                .sum::<f32>();
            if !squared.is_finite() || squared >= 0.25_f32.powi(2) {
                return None;
            }
        }
        _ => return None,
    }
    let tag: crate::filtering::Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let configured = crate::server_settings::contraption_limits().chassis_range;
    let saved = match tag.get("ScrollValue") {
        Some(fastnbt::Value::Int(value)) => *value,
        None => default_range(),
        _ => return None,
    };
    let max = if context.purpose == settings::COPY {
        configured.max(saved)
    } else {
        configured
    };
    Some((
        snapshot,
        tag,
        settings::Reading {
            value: saved.clamp(1, max),
            min: 1,
            max,
            rows: 1,
            step: 1,
            row: 0,
        },
    ))
}

impl settings::BoardOwner for RangeBoard {
    fn read(world: World<'_>, context: &settings::Context) -> Option<settings::Reading> {
        board_snapshot(world, context).map(|(_, _, reading)| reading)
    }

    fn write(
        world: World<'_>,
        context: &settings::Context,
        expected: settings::Reading,
        row: i32,
        value: i32,
    ) -> Option<bool> {
        let (snapshot, mut tag, reading) = board_snapshot(world, context)?;
        if row != 0 || expected != reading {
            return Some(false);
        }
        let value = clamped_range(value);
        tag.insert("ScrollValue".into(), fastnbt::Value::Int(value));
        let bytes = fastnbt::to_bytes(&tag).ok()?;
        Some(world.compare_entity(context.position, &snapshot, &bytes))
    }
}

fn clamped_range(value: i32) -> i32 {
    value.clamp(
        1,
        crate::server_settings::contraption_limits().chassis_range,
    )
}

pub(crate) fn write_group(
    world: World<'_>,
    context: &settings::Context,
    expected: settings::Reading,
    row: i32,
    value: i32,
) -> bool {
    let Some((anchor, _, original)) = board_snapshot(world, context) else {
        return false;
    };
    if row != 0 || original != expected {
        return false;
    }
    let value = clamped_range(value);
    let group = chassis_group(world, context.position);
    if !group.first().is_some_and(|(_, captured, _)| {
        captured.state == anchor.state
            && captured.incarnation == anchor.incarnation
            && captured.nbt == anchor.nbt
    }) {
        return false;
    }
    // The released action sets each existing behavior. A member replaced
    // during the click must not inherit the old cell's setting.
    let mut written = false;
    for (pos, snapshot, _) in group {
        let Ok(mut tag) = fastnbt::from_bytes::<crate::filtering::Compound>(&snapshot.nbt) else {
            continue;
        };
        if tag.get("ScrollValue") == Some(&fastnbt::Value::Int(value)) {
            written = true;
            continue;
        }
        tag.insert("ScrollValue".into(), fastnbt::Value::Int(value));
        if let Ok(bytes) = fastnbt::to_bytes(&tag) {
            written |= world.compare_entity(pos, &snapshot, &bytes);
        }
    }
    written
}

pub fn attachments(
    world: World<'_>,
    checks: &BlockMovementChecks,
    pos: Pos,
    entry: &PaletteEntry,
    forced: Option<u8>,
) -> Option<Vec<Pos>> {
    if !is_chassis(&entry.name) {
        return Some(Vec::new());
    }
    let rotation_axis = axis(entry)?;
    let radial = entry.name == RADIAL;
    let range = world
        .entity(pos)
        .and_then(|bytes| fastnbt::from_bytes::<ChassisData>(&bytes).ok())
        .map_or_else(default_range, |data| data.range.max(0));
    let mut included = Vec::new();
    for face in 0..6 {
        if radial && face_axis(face) != rotation_axis {
            continue;
        }
        let side = offset(pos, FACES[usize::from(face)]);
        if read(world, side)
            .is_some_and(|other| other.name == entry.name && axis(&other) == Some(rotation_axis))
        {
            included.push(side);
        }
    }
    walk_terrain(world, checks, pos, entry, range, forced, |cell, _| {
        included.push(cell);
        true
    })?;
    Some(included)
}

enum Terrain {
    Gap,
    Continue(PaletteEntry),
}

fn terrain(world: World<'_>, checks: &BlockMovementChecks, cell: Pos) -> Option<Terrain> {
    Some(match checks.classify(world, cell)? {
        BlockMovement::Air => Terrain::Gap,
        BlockMovement::Immovable => Terrain::Continue(read(world, cell)?),
        BlockMovement::Movable(entry) | BlockMovement::Unsupported(entry) => {
            if entry.brittle_attachment_face().is_some() {
                Terrain::Gap
            } else {
                Terrain::Continue(entry)
            }
        }
    })
}

/// Report the smallest Chassis range that reaches a cell. For a radial
/// plate this is the cheapest path's furthest point, not the distance to
/// the destination (a real route can bend around an air gap).
fn walk_terrain(
    world: World<'_>,
    checks: &BlockMovementChecks,
    pos: Pos,
    entry: &PaletteEntry,
    limit: i32,
    forced: Option<u8>,
    mut visit: impl FnMut(Pos, i32) -> bool,
) -> Option<()> {
    let axis = axis(entry)?;
    if entry.name != RADIAL {
        for face in axis_faces(axis) {
            if forced != Some(face) && !sticky(entry, axis, face) {
                continue;
            }
            for range in 1..=limit {
                let cell = offset(pos, FACES[usize::from(face)].map(|n| n * range));
                let material = terrain(world, checks, cell)?;
                if matches!(material, Terrain::Gap) {
                    break;
                }
                if !visit(cell, range) {
                    return Some(());
                }
                if !matches!(material, Terrain::Continue(block) if !block.is_not_supportive(face)) {
                    break;
                }
            }
        }
        return Some(());
    }
    let mut visited = HashSet::from([pos]);
    let mut frontier = BinaryHeap::new();
    for face in (0..6).filter(|&face| sticky(entry, axis, face)) {
        let cell = offset(pos, FACES[usize::from(face)]);
        frontier.push(Reverse((1, [cell.x, cell.y, cell.z])));
    }
    while let Some(Reverse((range, [x, y, z]))) = frontier.pop() {
        if range > limit {
            break;
        }
        let cell = Pos { x, y, z };
        if !visited.insert(cell) {
            continue;
        }
        let material = terrain(world, checks, cell)?;
        if matches!(material, Terrain::Gap) {
            continue;
        }
        if !visit(cell, range) {
            return Some(());
        }
        let Terrain::Continue(block) = material else {
            continue;
        };
        for face in (0..6).filter(|&face| face_axis(face) != axis && !block.is_not_supportive(face))
        {
            let next = offset(cell, FACES[usize::from(face)]);
            if !visited.contains(&next) {
                let squared = f64::from(next.x.abs_diff(pos.x)).powi(2)
                    + f64::from(next.y.abs_diff(pos.y)).powi(2)
                    + f64::from(next.z.abs_diff(pos.z)).powi(2);
                let minimum = (squared.sqrt() - 0.5).ceil() as i32;
                frontier.push(Reverse((range.max(minimum), [next.x, next.y, next.z])));
            }
        }
    }
    Some(())
}

// A compact board view contains only cells the actual attached terrain walk
// could reach. The client selects which minimum-range cohort to draw without
// sending packets or changing a block as the mouse moves along the slider.
pub(crate) fn range_preview(world: World<'_>, pos: Pos, limit: i32) -> Vec<[i32; 5]> {
    const MAX_VISIBLE_CELLS: usize = 4096;
    let Some(states) = crate::states() else {
        return Vec::new();
    };
    let mut visible = BTreeMap::<[i32; 3], [i32; 2]>::new();
    for (member, _, entry) in chassis_group(world, pos) {
        let _ = walk_terrain(
            world,
            &states.contraption_blocks,
            member,
            &entry,
            limit,
            None,
            |cell, range| {
                let relative = [cell.x - pos.x, cell.y - pos.y, cell.z - pos.z];
                let [single, bulk] = visible.entry(relative).or_default();
                if member == pos {
                    *single = range;
                }
                *bulk = if *bulk == 0 {
                    range
                } else {
                    (*bulk).min(range)
                };
                visible.len() < MAX_VISIBLE_CELLS
            },
        );
        // Do not advertise a partial selection as if it were exact for
        // unusually large custom settings beyond the board's payload budget.
        if visible.len() >= MAX_VISIBLE_CELLS {
            return Vec::new();
        }
    }
    visible
        .into_iter()
        .map(|([x, y, z], [single, bulk])| [x, y, z, single, bulk])
        .collect()
}

pub fn apply_rotation(entry: &PaletteEntry, transform: StructureTransform) -> Option<PaletteEntry> {
    let current_axis = axis(entry)?;
    let new_axis = face_axis(transform.rotate_face(axis_faces(current_axis)[0]));
    let glue = (0..6)
        .filter(|&face| sticky(entry, current_axis, face))
        .fold(0u8, |mask, face| mask | (1 << transform.rotate_face(face)));
    Some(PaletteEntry::parse(&format!(
        "{}[{}]",
        entry.name,
        properties(&entry.name, new_axis, glue)
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glue_click_preserves_only_known_glueable_chassis_faces() {
        let linear = PaletteEntry::parse(
            "create:linear_chassis[axis=z,sticky_top=false,sticky_bottom=false]",
        );
        assert_eq!(glueable_entry_face(&linear, 3), Some(true));
        assert_eq!(glueable_entry_face(&linear, 2), Some(true));
        assert_eq!(glueable_entry_face(&linear, 1), Some(false));
        let radial = PaletteEntry::parse("create:radial_chassis[axis=y]");
        assert_eq!(glueable_entry_face(&radial, 2), Some(true));
        assert_eq!(glueable_entry_face(&radial, 1), Some(false));
        let barrel = PaletteEntry::parse("minecraft:barrel[facing=up,open=false]");
        assert_eq!(glueable_entry_face(&barrel, 1), Some(false));
        assert_eq!(glueable_entry_face(&barrel, 6), None);
        assert_eq!(
            glueable_entry_face(&PaletteEntry::parse("create:linear_chassis"), 3),
            None
        );
    }
}
