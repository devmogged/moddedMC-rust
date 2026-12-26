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

type ChassisMember = (Pos, content::EntitySnapshot, PaletteEntry);

fn chassis_group(world: World<'_>, pos: Pos) -> Vec<ChassisMember> {
    chassis_group_bounded(world, pos, usize::MAX).unwrap_or_default()
}

fn chassis_group_bounded(
    world: World<'_>,
    pos: Pos,
    limit: usize,
) -> Option<Vec<ChassisMember>> {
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
        if group.len() == limit {
            return None;
        }
        if let Some(neighbors) = chassis_neighbors(world, pos, &entry, &seen) {
            frontier.extend(neighbors);
        }
        group.push((pos, state, entry));
    }
    Some(group)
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

// The ordinary Wrench display uses the same terrain walker as the range
// board, but each member contributes its own current saved range. The
// companion chooses the single/group image from its actual local Ctrl key.
const HOVER_GROUP_LIMIT: usize = 128;
const HOVER_CELL_LIMIT: usize = 256;
const HOVER_VISIT_LIMIT: usize = 2_048;
const HOVER_SPAN: i32 = 128;
const HOVER_PACKET_LIMIT: usize = 4_096;

fn hover_relative(origin: Pos, cell: Pos) -> Option<[i32; 3]> {
    let relative = [
        cell.x.checked_sub(origin.x)?,
        cell.y.checked_sub(origin.y)?,
        cell.z.checked_sub(origin.z)?,
    ];
    relative
        .iter()
        .all(|offset| offset.unsigned_abs() <= HOVER_SPAN.unsigned_abs())
        .then_some(relative)
}

fn hover_range(snapshot: &content::EntitySnapshot) -> Option<i32> {
    let tag: crate::filtering::Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let range = match tag.get("ScrollValue") {
        Some(fastnbt::Value::Int(value)) => *value,
        None => default_range(),
        _ => return None,
    };
    (0..=HOVER_SPAN).contains(&range).then_some(range)
}

fn hover_image(
    world: World<'_>,
    pos: Pos,
    mut group: Vec<ChassisMember>,
    grouped: bool,
) -> Option<String> {
    let states = crate::states()?;
    if group.first().is_none_or(|(member, _, _)| *member != pos) {
        return None;
    }
    group.sort_unstable_by_key(|(member, _, _)| [member.x, member.y, member.z]);
    let mut members = Vec::with_capacity(group.len());
    // The actual member index preserves each independent saved range. The
    // client can switch from an admitted group to any member even when frozen.
    let mut visible = BTreeMap::<[i32; 3], Vec<u8>>::new();
    let mut visits = 0;
    for (index, (member, snapshot, entry)) in group.into_iter().enumerate() {
        let index = u8::try_from(index).ok()?;
        members.push((
            hover_relative(pos, member)?,
            snapshot.incarnation.to_string(),
            snapshot.state,
        ));
        let mut complete = true;
        walk_terrain(
            world,
            &states.contraption_blocks,
            member,
            &entry,
            hover_range(&snapshot)?,
            None,
            |cell, _| {
                let Some(relative) = hover_relative(pos, cell) else {
                    complete = false;
                    return false;
                };
                visits += 1;
                let included = visible.entry(relative).or_default();
                if included.last() != Some(&index) {
                    included.push(index);
                }
                complete = visits <= HOVER_VISIT_LIMIT && visible.len() <= HOVER_CELL_LIMIT;
                complete
            },
        )?;
        if !complete {
            return None;
        }
    }
    let cells = visible.into_iter().collect::<Vec<_>>();
    let packet = serde_json::json!({
        "chassis_hover": {
            "version": 1,
            "available": true,
            "group_available": grouped,
            "members": members,
            "cells": cells,
        }
    })
    .to_string();
    (packet.len() <= HOVER_PACKET_LIMIT).then_some(packet)
}

fn hover_snapshot(world: World<'_>, pos: Pos) -> Option<String> {
    if let Some(packet) = chassis_group_bounded(world, pos, HOVER_GROUP_LIMIT)
        .and_then(|group| hover_image(world, pos, group, true))
    {
        return Some(packet);
    }
    // A large/unavailable connected group must never suppress a valid
    // ordinary selection or be advertised as a smaller complete Ctrl group.
    let snapshot = world.entity_snapshot(pos)?;
    let entry = PaletteEntry::parse(&CONTENT.get()?.describe_state(snapshot.state)?);
    if !is_chassis(&entry.name) {
        return None;
    }
    hover_image(world, pos, vec![(pos, snapshot, entry)], false)
}

fn hovered_chassis(world: World<'_>, player: moddedmc_api::entities::Entity<'_>) -> Option<Pos> {
    let slot = player.player_selected_slot()?;
    if slot >= 9 || player.player_inventory_item(slot).as_deref() != Some("create:wrench") {
        return None;
    }
    let view = player.view()?;
    let mut eye = view.position;
    eye[1] += player.eye_height()?;
    let yaw = f64::from(view.yaw).to_radians();
    let pitch = f64::from(view.pitch).to_radians();
    let direction = [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ];
    // Presentation only. The receiver also requires its actual block hit;
    // this bounded ray cannot extend a player's interaction or load a chunk.
    let end = std::array::from_fn(|axis| eye[axis] + direction[axis] * 16.0);
    let hit = world.outline(eye, end)?;
    if !hit.hit || !read(world, hit.block).is_some_and(|entry| is_chassis(&entry.name)) {
        return None;
    }
    Some(hit.block)
}

pub(crate) fn tick_hover(world: World<'_>, time: u64) {
    if !time.is_multiple_of(5) {
        return;
    }
    let (Some(entities), Ok(presentation)) = (
        crate::ENTITIES.get(),
        moddedmc_api::block_entity_presentation::require_variants(),
    ) else {
        return;
    };
    for id in entities.players(world) {
        let _ = entities.with_entity(world, id, |player| {
            let Some(pos) = hovered_chassis(world, player) else {
                return;
            };
            let packet = hover_snapshot(world, pos).unwrap_or_else(|| {
                r#"{"chassis_hover":{"version":1,"available":false}}"#.to_owned()
            });
            let _ = presentation.send(world, pos, player, &packet);
        });
    }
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
