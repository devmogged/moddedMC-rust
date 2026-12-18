use std::collections::{HashSet, VecDeque};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{Block, BlockMaterial, Content, EntitySnapshot, State, World},
};

use crate::{API, connectors, controller, double_chests::Container, links};

pub(crate) const IO: &str = "sophisticatedstorage:storage_io";
pub(crate) const INPUT: &str = "sophisticatedstorage:storage_input";
pub(crate) const OUTPUT: &str = "sophisticatedstorage:storage_output";
pub(crate) const INPUTS: [&str; 2] = [IO, INPUT];
pub(crate) const OUTPUTS: [&str; 2] = [IO, OUTPUT];

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for (id, display_name, model) in [
        (IO, "Storage I/O", "sophisticatedstorage:block/storage_io"),
        (
            INPUT,
            "Storage Input",
            "sophisticatedstorage:block/storage_input",
        ),
        (
            OUTPUT,
            "Storage Output",
            "sophisticatedstorage:block/storage_output",
        ),
    ] {
        content.add_block(
            registry,
            &Block {
                id,
                display_name,
                entity: id,
                item_model: model,
                states: &[State {
                    properties: "opaque=true",
                    physical: "minecraft:stone",
                    model,
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    shape: &[],
                }],
            },
            None,
        )?;
        content.set_block_material(
            registry,
            id,
            &BlockMaterial {
                template: "minecraft:stone",
                hardness: Some(3.0),
                map_color: None,
            },
        )?;
    }
    Ok(())
}

pub(crate) fn kind(state: u32) -> Option<&'static str> {
    let description = API.get()?.content.describe_state(state)?;
    let id = description.split_once('[')?.0;
    [IO, INPUT, OUTPUT].into_iter().find(|&port| port == id)
}

pub(crate) fn is_port(state: u32) -> bool {
    kind(state).is_some()
}

fn neighbors(pos: Pos) -> impl Iterator<Item = Pos> {
    (0..6).map(move |direction| controller::relative(pos, direction))
}

fn controller_at(world: World<'_>, pos: Pos) -> Option<(Pos, EntitySnapshot)> {
    let snapshot = world.entity_snapshot(pos)?;
    controller::is_controller(snapshot.state).then_some((pos, snapshot))
}

fn linked_controller(world: World<'_>, root: Pos, member: Pos) -> Option<(Pos, EntitySnapshot)> {
    let (pos, snapshot) = controller_at(world, root)?;
    let reciprocal = links::members(&snapshot.nbt).contains(&member);
    reciprocal.then_some((pos, snapshot))
}

pub(crate) fn root(world: World<'_>, pos: Pos, state: u32) -> Option<(Pos, EntitySnapshot)> {
    let snapshot = world.entity_snapshot(pos)?;
    if snapshot.state != state {
        return None;
    }
    if controller::is_controller(state) {
        return Some((pos, snapshot));
    }
    kind(state)?;
    if let Some(bound) = links::controller_of(&snapshot.nbt) {
        return controller::in_range(pos, bound)
            .then(|| linked_controller(world, bound, pos))
            .flatten();
    }

    // The release uses a persisted controller. Until adjacent ownership
    // is persisted here, an implicit port can only serve one discovered root.
    // An explicit link above is still authoritative.
    let mut found = None;
    let mut seen = HashSet::from([pos]);
    let mut search = VecDeque::new();
    enqueue_neighbors(pos, pos, &mut seen, &mut search);
    while let Some(candidate) = search.pop_front() {
        let Some(snapshot) = world.entity_snapshot(candidate) else {
            continue;
        };
        if controller::is_controller(snapshot.state) {
            record_root(&mut found, (candidate, snapshot))?;
            continue;
        }
        if connectors::is_connector(snapshot.state) {
            enqueue_neighbors(pos, candidate, &mut seen, &mut search);
            continue;
        }
        if crate::tanks::is_state(snapshot.state) {
            if !crate::packing::is_packed_bytes(&snapshot.nbt) {
                if let Some(bound) = links::controller_of(&snapshot.nbt) {
                    if controller::in_range(pos, bound)
                        && let Some(controller) = linked_controller(world, bound, candidate)
                    {
                        record_root(&mut found, controller)?;
                    }
                } else {
                    enqueue_neighbors(pos, candidate, &mut seen, &mut search);
                }
            }
            continue;
        }
        let Some(container) = Container::from_snapshot(world, candidate, snapshot) else {
            continue;
        };
        if let Some(bound) = links::controller_of(&container.snapshot.nbt) {
            if controller::in_range(pos, bound)
                && let Some(controller) = linked_controller(world, bound, container.position)
            {
                record_root(&mut found, controller)?;
            }
            continue;
        }
        enqueue_neighbors(pos, candidate, &mut seen, &mut search);
        if let Some((partner, _)) = container.other {
            enqueue_neighbors(pos, partner, &mut seen, &mut search);
        }
    }
    found
}

fn enqueue_neighbors(origin: Pos, center: Pos, seen: &mut HashSet<Pos>, queue: &mut VecDeque<Pos>) {
    queue
        .extend(neighbors(center).filter(|&candidate| {
            controller::in_range(origin, candidate) && seen.insert(candidate)
        }));
}

fn record_root(
    found: &mut Option<(Pos, EntitySnapshot)>,
    candidate: (Pos, EntitySnapshot),
) -> Option<()> {
    if let Some((known, previous)) = found.as_ref() {
        (*known == candidate.0 && previous.incarnation == candidate.1.incarnation).then_some(())
    } else {
        *found = Some(candidate);
        Some(())
    }
}
