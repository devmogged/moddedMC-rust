//! Explicit archive/cell owners for crash-durable managed menu replacements.
use std::path::Path;

use crate::{
    block_output::{archive_edit, optional_entity},
    content,
    menu_checkpoint::{
        self,
        transfer::{Edit, ReplayError, Storage, Target, Transfer, block::LiveCellStorage},
    },
    saved_data::{self, TransferOutcome},
};
use moddedmc_api::abi;
use pumpkin_core::world::{BlockCellChange, BlockCellSnapshot, World};
use pumpkin_data::BlockStateId;
use uuid::Uuid;

struct NoExternal;

impl Storage for NoExternal {
    fn read(&mut self, _: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        Err(ReplayError::Unavailable)
    }

    fn apply(&mut self, _: &Edit) -> Result<(), ReplayError> {
        Err(ReplayError::Unavailable)
    }
}

/// Shared commit path for both native and wide projections. The exact durable
/// backing images, not the transient projected menu slots, are the participants.
pub(crate) fn commit_images(
    path: &Path,
    id: Uuid,
    archive: Option<Edit>,
    cell: Option<Edit>,
    storage: &mut impl Storage,
) -> TransferOutcome {
    saved_data::commit_transfer(
        path,
        &Transfer {
            id,
            edits: archive.into_iter().chain(cell).collect(),
        },
        storage,
    )
}

fn complete(outcome: TransferOutcome) -> Option<()> {
    match outcome {
        TransferOutcome::Applied => Some(()),
        TransferOutcome::Rejected(_) => None,
        TransferOutcome::CommittedPending(_) => {
            saved_data::fail_stop("managed menu replacement requires recovery")
        }
    }
}

#[expect(
    clippy::option_option,
    reason = "distinguishes rejection from a commit without cell publication"
)]
pub(super) fn commit(
    world: &World,
    owner: &str,
    archive: Option<&abi::OutputArchiveEdit>,
    cell: Option<&abi::OutputCellEdit>,
) -> Option<Option<BlockCellChange>> {
    let archive = match archive {
        Some(raw) => {
            let edit = archive_edit(raw)?;
            if !matches!(&edit.target, Target::Archive(key) if key.split_once(':').is_some_and(|(registered, _)| registered == owner))
            {
                return None;
            }
            Some(edit)
        }
        None => None,
    };
    let path = saved_data::world_save_path(world);
    let id = Uuid::new_v4();
    let Some(cell) = cell else {
        complete(commit_images(&path, id, archive, None, &mut NoExternal))?;
        return Some(None);
    };
    let server = world.server.upgrade()?;
    let gate = world.try_entity_checkpoint()?;
    let pos = content::block_pos(cell.position);
    let before = BlockCellSnapshot {
        state: BlockStateId::from_runtime_id(cell.state)?,
        incarnation: cell.incarnation,
        entity: optional_entity(cell.expected)?,
    };
    if (before.incarnation == 0) != before.entity.is_none() {
        return None;
    }
    let state = BlockStateId::from_runtime_id(cell.replacement_state)?;
    let entity = optional_entity(cell.replacement)?;
    let dimension = menu_checkpoint::dimension_key(world)?;
    let ((), change) = world.with_block_checkpoint(&gate, pos, |checkpoint| {
        let (mut storage, edit) = LiveCellStorage::prepare(
            &server,
            checkpoint,
            dimension,
            [pos.0.x, pos.0.y, pos.0.z],
            before,
            state,
            entity,
            NoExternal,
        )?;
        complete(commit_images(&path, id, archive, edit, &mut storage))
    })?;
    drop(gate);
    Some(change)
}
