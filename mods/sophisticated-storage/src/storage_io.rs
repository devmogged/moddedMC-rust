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
            .then(|| controller_at(world, bound))
            .flatten();
    }

    if let Some(owner) = controller::automatic::owner(world, &snapshot.nbt) {
        return controller_at(world, owner);
    }

    // I/O blocks can discover a controller through storage but cannot bridge two networks.
    let mut seen = HashSet::from([pos]);
    let mut search = neighbors(pos).collect::<VecDeque<_>>();
    while let Some(candidate) = search.pop_front() {
        if !controller::in_range(pos, candidate) || !seen.insert(candidate) {
            continue;
        }
        if let Some(controller) = controller_at(world, candidate) {
            return Some(controller);
        }
        let Some(snapshot) = world.entity_snapshot(candidate) else {
            continue;
        };
        if let Some(owner) = controller::automatic::owner(world, &snapshot.nbt) {
            if controller::in_range(pos, owner)
                && let Some(controller) = controller_at(world, owner)
            {
                return Some(controller);
            }
            // A loaded member cannot bridge an unbound port into a competing network.
            continue;
        }
        if connectors::is_connector(snapshot.state) {
            search.extend(neighbors(candidate));
            continue;
        }
        if crate::tanks::is_state(snapshot.state) {
            if !crate::packing::is_packed_bytes(&snapshot.nbt) {
                if let Some(bound) = links::controller_of(&snapshot.nbt) {
                    if controller::in_range(pos, bound)
                        && let Some(controller) = controller_at(world, bound)
                    {
                        return Some(controller);
                    }
                } else {
                    search.extend(neighbors(candidate));
                }
            }
            continue;
        }
        let Some(container) = Container::from_snapshot(world, candidate, snapshot) else {
            continue;
        };
        if let Some(bound) = links::controller_of(&container.snapshot.nbt) {
            if controller::in_range(pos, bound)
                && let Some(controller) = controller_at(world, bound)
            {
                return Some(controller);
            }
            continue;
        }
        search.extend(neighbors(candidate));
        if let Some((partner, _)) = container.other {
            search.extend(neighbors(partner));
        }
    }
    None
}
