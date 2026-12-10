//! Optional durable settlement of an already admitted native block pair.
use crate::{block_output, content, menu_checkpoint::transfer::Edit, player_transactions};
use moddedmc_api::abi::{self, Str};
use pumpkin_core::{
    block::registry::{JournaledPlacementCell, NativePairPlacementResult},
    entity::{EntityBase, player::Player},
    world::World,
};
use pumpkin_data::{Block, BlockStateId, item_stack::ItemStack};
use pumpkin_nbt::{Nbt, compound::NbtCompound};
use pumpkin_util::{GameMode, math::position::BlockPos};
use std::{ffi::c_void, ptr};

#[derive(Clone, Copy)]
pub struct Hooks {
    pub plan: abi::NativePairPlacementFn,
    pub committed: Option<abi::PlayerPlacedFn>,
}

pub static TABLE: abi::NativePairPlacementV1 = abi::NativePairPlacementV1 {
    size: size_of::<abi::NativePairPlacementV1>(),
    register: content::on_native_pair_placement,
};

struct Proposal {
    entities: [Option<NbtCompound>; 2],
    archive: Option<Edit>,
}

#[derive(Default)]
struct Submission {
    submitted: bool,
    proposal: Option<Proposal>,
}

unsafe extern "C" fn submit(raw: *mut c_void, edit: *const abi::NativePairPlacementEdit) -> bool {
    // SAFETY: both descriptors are borrowed for this synchronous callback.
    let Some(slot) = (unsafe { raw.cast::<Submission>().as_mut() }) else {
        return false;
    };
    if std::mem::replace(&mut slot.submitted, true) {
        slot.proposal = None;
        return false;
    }
    slot.proposal = (|| {
        // SAFETY: the mod lends the complete edit descriptor for this call.
        let edit = unsafe { edit.as_ref() }?;
        let entities = [
            block_output::optional_entity(edit.entities[0])?,
            block_output::optional_entity(edit.entities[1])?,
        ];
        let archive = if edit.archive.is_null() {
            None
        } else {
            // SAFETY: the non-null archive descriptor is borrowed for this call.
            Some(block_output::archive_edit(unsafe { &*edit.archive })?)
        };
        Some(Proposal { entities, archive })
    })();
    slot.proposal.is_some()
}

const fn position(pos: BlockPos) -> abi::Pos {
    abi::Pos {
        x: pos.0.x,
        y: pos.0.y,
        z: pos.0.z,
    }
}

fn cell(
    (position, before, after): (BlockPos, BlockStateId, BlockStateId),
    entity: Option<NbtCompound>,
) -> Option<JournaledPlacementCell> {
    let id = pumpkin_data::content::state(after.as_u32())?.entity?;
    let entity = entity.unwrap_or_else(|| {
        let mut entity = NbtCompound::new();
        entity.put_string("id", id.to_owned());
        entity.put_int("x", position.0.x);
        entity.put_int("y", position.0.y);
        entity.put_int("z", position.0.z);
        entity
    });
    Some(JournaledPlacementCell {
        position,
        before,
        after,
        entity: Some(entity),
    })
}

pub fn place(
    world: &World,
    player: &Player,
    cells: [(BlockPos, BlockStateId, BlockStateId); 2],
    slot: usize,
    expected: &ItemStack,
    hooks: Hooks,
) -> NativePairPlacementResult {
    use NativePairPlacementResult::{Committed, Denied, Pass};
    let mode = player.gamemode.load();
    if mode == GameMode::Spectator
        || expected.is_empty()
        || !Block::from_item_id(expected.item.id)
            .is_some_and(|block| block == cells[0].2.to_block())
    {
        return Denied;
    }
    let Some(stack) = expected
        .to_nbt()
        .map(|nbt| Nbt::from(nbt).write_canonical())
    else {
        return Denied;
    };
    if stack.len() > abi::MAX_STACK_BYTES {
        return Denied;
    }
    let actor: &dyn EntityBase = player;
    let context = abi::NativePairPlacementContext {
        world: ptr::from_ref(world).cast(),
        player: ptr::from_ref(&actor).cast(),
        cells: cells.map(|(pos, before, after)| abi::NativePairPlacementCell {
            position: position(pos),
            before: before.as_u32(),
            after: after.as_u32(),
        }),
        stack: Str::new(&stack),
        creative: mode == GameMode::Creative,
    };
    let mut submission = Submission::default();
    let sink = abi::NativePairPlacementSink {
        ctx: ptr::from_mut(&mut submission).cast(),
        submit,
    };
    // SAFETY: the callback receives borrowed handles, bytes and a synchronous copying sink.
    let decision = unsafe { (hooks.plan)(&raw const context, sink) };
    if decision == abi::PAIR_PLACEMENT_PASS && !submission.submitted {
        return Pass;
    }
    if decision != abi::PAIR_PLACEMENT_PLANNED {
        return Denied;
    }
    let Some(Proposal {
        entities: [lower, upper],
        archive,
    }) = submission.proposal
    else {
        return Denied;
    };
    let (Some(lower), Some(upper)) = (cell(cells[0], lower), cell(cells[1], upper)) else {
        return Denied;
    };
    let Some(remaining) = player_transactions::settle_native_pair(
        world,
        player,
        &[lower, upper],
        archive,
        slot,
        expected,
        mode,
    ) else {
        return Denied;
    };
    if let Some(committed) = hooks.committed {
        // SAFETY: settlement released its locks; the notification borrows live handles.
        unsafe {
            committed(
                context.world,
                context.player,
                context.cells[0].position,
                context.cells[0].after,
            );
        }
    }
    Committed(remaining)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_valid_submission_is_accepted() {
        let mut submission = Submission::default();
        let edit = abi::NativePairPlacementEdit {
            entities: [Str::new(&[]); 2],
            archive: ptr::null(),
        };
        let raw = ptr::from_mut(&mut submission).cast();
        // SAFETY: the descriptors are live for this synchronous call.
        assert!(unsafe { submit(raw, &raw const edit) });
        assert!(submission.proposal.is_some());
        // SAFETY: both descriptors remain live for the repeated call.
        assert!(!unsafe { submit(raw, &raw const edit) });
        assert!(submission.proposal.is_none());
    }
}
