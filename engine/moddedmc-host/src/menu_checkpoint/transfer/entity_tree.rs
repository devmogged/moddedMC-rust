use std::path::Path;

use pumpkin_core::{
    server::Server,
    world::{EntityTreeArrival, EntityTreeSlot},
};
use pumpkin_nbt::compound::NbtCompound;
use uuid::Uuid;

use super::{
    Edit, ReplayError, Storage, Target, Transfer,
    block::{ContentEntitySettlement, wait, with_fenced_content, world_for},
    entity::{decode, encode},
};
use crate::{
    menu_checkpoint::dimension_key,
    saved_data::{self, TransferOutcome},
};

pub struct TreeRecovery<'a> {
    pub server: &'a Server,
    pub root: &'a Path,
}

fn tree_target(target: &Target) -> Result<(&str, Uuid), ReplayError> {
    let Target::EntityTree { dimension, id } = target else {
        return Err(ReplayError::Unavailable);
    };
    Ok((dimension, *id))
}

fn record(
    image: Option<&[u8]>,
    dimension: &str,
    id: Uuid,
) -> Result<Option<NbtCompound>, ReplayError> {
    image
        .map(|bytes| {
            let (actual, record) = decode(id, bytes).ok_or(ReplayError::Stale)?;
            (actual == dimension)
                .then_some(record)
                .ok_or(ReplayError::Stale)
        })
        .transpose()
}

fn image(
    record: Option<&NbtCompound>,
    dimension: &str,
    id: Uuid,
) -> Result<Option<Vec<u8>>, ReplayError> {
    record
        .map(|record| encode(dimension, id, record).ok_or(ReplayError::Stale))
        .transpose()
}

impl Storage for TreeRecovery<'_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        let (dimension, id) = tree_target(target)?;
        let world = world_for(self.server, self.root, dimension)?;
        image(
            wait(self.server, world.dormant_entity_record(id))
                .map_err(|_| ReplayError::Unavailable)?
                .as_ref(),
            dimension,
            id,
        )
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        let (dimension, id) = tree_target(&edit.target)?;
        let world = world_for(self.server, self.root, dimension)?;
        let before = record(edit.before.as_deref(), dimension, id)?;
        let after = record(edit.after.as_deref(), dimension, id)?;
        wait(
            self.server,
            world.replace_dormant_entity_tree(id, before.as_ref(), after.as_ref()),
        )
        .map_err(|_| ReplayError::Unavailable)
    }
}

struct LiveTrees<'a, 'w, 'g, 'c, 's> {
    server: &'a Server,
    sources: &'a [EntityTreeSlot<'w, 'g>],
    arrivals: &'a [EntityTreeArrival<'w, 'g>],
    from: &'a str,
    to: &'a str,
    other: &'c mut (dyn Storage + 's),
}

impl LiveTrees<'_, '_, '_, '_, '_> {
    fn slot(&self, dimension: &str, id: Uuid) -> Result<&EntityTreeSlot<'_, '_>, ReplayError> {
        if dimension == self.from {
            self.sources.iter().find(|source| source.id == id)
        } else if dimension == self.to {
            self.arrivals
                .iter()
                .map(|arrival| &arrival.destination)
                .find(|destination| destination.id == id)
        } else {
            None
        }
        .ok_or(ReplayError::Unavailable)
    }
}

impl Storage for LiveTrees<'_, '_, '_, '_, '_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        if !matches!(target, Target::EntityTree { .. }) {
            return self.other.read(target);
        }
        let (dimension, id) = tree_target(target)?;
        image(
            self.slot(dimension, id)?
                .read()
                .map_err(|_| ReplayError::Unavailable)?
                .as_ref(),
            dimension,
            id,
        )
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        if !matches!(edit.target, Target::EntityTree { .. }) {
            return self.other.apply(edit);
        }
        let (dimension, id) = tree_target(&edit.target)?;
        let before = record(edit.before.as_deref(), dimension, id)?;
        let after = record(edit.after.as_deref(), dimension, id)?;
        wait(
            self.server,
            self.slot(dimension, id)?
                .replace(before.as_ref(), after.as_ref()),
        )
        .map_err(|_| ReplayError::Unavailable)
    }
}

pub fn settle(arrival: &EntityTreeArrival<'_, '_>, cell: Option<&ContentEntitySettlement>) -> bool {
    let mut transfer = Transfer {
        id: Uuid::new_v4(),
        edits: Vec::new(),
    };
    settle_with(std::slice::from_ref(arrival), cell, &mut transfer).is_some()
}

/// Extend and commit a caller's journal decision with every fenced entity arrival.
pub fn settle_with(
    arrivals: &[EntityTreeArrival<'_, '_>],
    cell: Option<&ContentEntitySettlement>,
    transfer: &mut Transfer,
) -> Option<()> {
    let first = arrivals.first()?;
    let root = &first.source.world.level.level_folder.root_folder;
    let server = first.source.world.server.upgrade()?;
    let from = dimension_key(first.source.world)?;
    let to = dimension_key(first.destination.world)?;
    if root != &first.destination.world.level.level_folder.root_folder || from == to {
        return None;
    }
    let mut sources = Vec::with_capacity(arrivals.len());
    for arrival in arrivals {
        let id = arrival.source.id;
        if id != arrival.destination.id
            || !std::ptr::eq(arrival.source.world, first.source.world)
            || !std::ptr::eq(arrival.destination.world, first.destination.world)
            || arrival.destination.pos != first.destination.pos
        {
            return None;
        }
        let source = wait(&server, arrival.source.persisted_source()).ok()?;
        let before = source.read().ok()??;
        transfer.edits.extend([
            Edit {
                target: Target::EntityTree {
                    dimension: from.clone(),
                    id,
                },
                before: Some(encode(&from, id, &before)?),
                after: None,
            },
            Edit {
                target: Target::EntityTree {
                    dimension: to.clone(),
                    id,
                },
                before: None,
                after: Some(encode(&to, id, &arrival.after)?),
            },
        ]);
        sources.push(source);
    }
    wait(
        &server,
        first
            .destination
            .world
            .flush_entity_checkpoint(first.destination.gate, first.destination.pos),
    )
    .ok()?;
    let path = root.join("moddedmc").join("saved_data.nbt");
    let commit = |transfer: &Transfer, other: &mut dyn Storage| {
        let mut storage = LiveTrees {
            server: &server,
            sources: &sources,
            arrivals,
            from: &from,
            to: &to,
            other,
        };
        match saved_data::commit_transfer(&path, transfer, &mut storage) {
            TransferOutcome::Applied => true,
            TransferOutcome::Rejected(_) => false,
            TransferOutcome::CommittedPending(error) => {
                tracing::error!(?error, "moddedmc: committed entity arrival requires replay");
                std::process::abort();
            }
        }
    };
    let committed = if let Some(cell) = cell {
        with_fenced_content(
            first.source.world,
            first.source.gate,
            &[],
            std::slice::from_ref(cell),
            |_, _, _, _, edits, storage| {
                transfer.edits.extend(edits);
                commit(transfer, storage)
            },
        )
    } else {
        commit(
            transfer,
            &mut super::player::PlayerStorage(&server.player_data_storage),
        )
    };
    committed.then_some(())
}
