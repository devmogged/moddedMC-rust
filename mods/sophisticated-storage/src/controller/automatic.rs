//! Physical Controller ownership is distinct from an explicit Storage Tool link.
use fastnbt::{IntArray, Value};
use moddedmc_api::{
    Pos,
    content::{self, ContentEvent, EntitySnapshot, World},
};
use std::collections::{HashSet, VecDeque};

use super::{in_range, is_controller, neighbors, walk_network};
use crate::{connectors, inventory::Compound, links, storage, storage_io, tanks};

const OWNER: &str = "sophisticatedstorage:adjacent_controller";

fn stored_owner(data: &Compound) -> Option<Pos> {
    let Value::IntArray(raw) = data.get(OWNER)? else {
        return None;
    };
    let [x, y, z] = &raw[..] else {
        return None;
    };
    Some(Pos {
        x: *x,
        y: *y,
        z: *z,
    })
}

pub(crate) fn forget(data: &mut Compound) {
    data.remove(OWNER);
}

fn persisted(bytes: &[u8]) -> Option<Pos> {
    stored_owner(&fastnbt::from_bytes(bytes).ok()?)
}

pub(crate) fn owner(world: World<'_>, bytes: &[u8]) -> Option<Pos> {
    let data = fastnbt::from_bytes::<Compound>(bytes).ok()?;
    if links::controller_in(&data).is_some() {
        return None;
    }
    let root = stored_owner(&data)?;
    // An unloaded controller still owns its members. A loaded replacement
    // at that position no longer owns them.
    world
        .block_state(root)
        .is_none_or(is_controller)
        .then_some(root)
}

pub(super) fn admits(world: World<'_>, bytes: &[u8], origin: Pos) -> bool {
    owner(world, bytes).is_none_or(|root| root == origin)
}

fn bind(world: World<'_>, pos: Pos, cell: &EntitySnapshot, root: Option<Pos>) {
    let Ok(mut data) = fastnbt::from_bytes::<Compound>(&cell.nbt) else {
        return;
    };
    if stored_owner(&data) == root || (root.is_some() && links::controller_in(&data).is_some()) {
        return;
    }
    if let Some(root) = root {
        data.insert(
            OWNER.into(),
            Value::IntArray(IntArray::new(vec![root.x, root.y, root.z])),
        );
    } else {
        forget(&mut data);
    }
    if let Ok(next) = fastnbt::to_bytes(&data) {
        world.compare_entity(pos, cell, &next);
    }
}

fn connecting(state: u32) -> bool {
    connectors::is_connector(state) || storage(state).is_some() || tanks::is_state(state)
}

fn member(state: u32) -> bool {
    connecting(state) || storage_io::is_port(state)
}

fn nearby_owner(world: World<'_>, position: Pos) -> impl Iterator<Item = Pos> {
    neighbors(position).filter_map(move |(pos, _)| {
        let cell = world.entity_snapshot(pos)?;
        let root = if is_controller(cell.state) {
            pos
        } else {
            if !connecting(cell.state) {
                return None;
            }
            owner(world, &cell.nbt)?
        };
        in_range(root, position).then_some(root)
    })
}

fn expand(world: World<'_>, root: Pos) {
    let Some(cell) = world
        .entity_snapshot(root)
        .filter(|cell| is_controller(cell.state))
    else {
        return;
    };
    walk_network(world, root, &cell.nbt, |pos, observed| {
        bind(world, pos, observed, Some(root));
    });
}

fn attach(world: World<'_>, position: Pos, retain: bool) {
    let Some(cell) = world.entity_snapshot(position) else {
        return;
    };
    if is_controller(cell.state) {
        expand(world, position);
    } else if member(cell.state) && links::controller_of(&cell.nbt).is_none() {
        let previous = owner(world, &cell.nbt);
        if retain && previous.is_some() {
            return;
        }
        if let Some(root) = previous.or_else(|| nearby_owner(world, position).next()) {
            expand(world, root);
        }
    }
}

pub(crate) fn placed(world: World<'_>, position: Pos) {
    // Portable NBT is not membership in the new physical network.
    if let Some(cell) = world.entity_snapshot(position)
        && member(cell.state)
        && persisted(&cell.nbt).is_some()
    {
        bind(world, position, &cell, None);
    }
    attach(world, position, false);
}

// A cut separates only components touching the changed cell. Never inspect
// unowned networks or load chunks to release shares.
fn cut(world: World<'_>, position: Pos, root: Pos) {
    let mut retained = HashSet::new();
    if let Some(cell) = world
        .entity_snapshot(root)
        .filter(|cell| is_controller(cell.state))
    {
        walk_network(world, root, &cell.nbt, |pos, _| {
            retained.insert(pos);
        });
    } else if world.block_state(root).is_none() {
        return;
    }
    let mut seen = HashSet::from([position]);
    let mut queue: VecDeque<_> = neighbors(position).map(|(pos, _)| pos).collect();
    while let Some(pos) = queue.pop_front() {
        if !in_range(root, pos) || retained.contains(&pos) || !seen.insert(pos) {
            continue;
        }
        let Some(cell) = world
            .entity_snapshot(pos)
            .filter(|cell| member(cell.state) && persisted(&cell.nbt) == Some(root))
        else {
            continue;
        };
        bind(world, pos, &cell, None);
        if connecting(cell.state) {
            queue.extend(neighbors(pos).map(|(pos, _)| pos));
        }
    }
}

pub(crate) fn tick(world: World<'_>, events: &[ContentEvent]) {
    for event in events {
        match event.reason {
            content::STATE_CHANGED | content::MOVED_STATE_CHANGED => {
                let removed_controller =
                    is_controller(event.previous) && !is_controller(event.state);
                let removed_member = member(event.previous) && !member(event.state);
                if removed_controller || removed_member {
                    let mut roots = HashSet::new();
                    if removed_controller {
                        roots.insert(event.position);
                    }
                    for (neighbor, _) in neighbors(event.position) {
                        if let Some(root) = world
                            .entity_snapshot(neighbor)
                            .and_then(|cell| persisted(&cell.nbt))
                        {
                            roots.insert(root);
                        }
                    }
                    for root in roots {
                        cut(world, event.position, root);
                    }
                }
                if member(event.state) || is_controller(event.state) {
                    attach(world, event.position, member(event.previous));
                }
            }
            content::LOADED if member(event.state) || is_controller(event.state) => {
                attach(world, event.position, true);
            }
            _ => {}
        }
    }
}
