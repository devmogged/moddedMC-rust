//! Guarded same-save and cross-world paired player slot settlement.

use super::{
    EntityBase, EntityRef, Player, Target, Transfer, TransferEdit, TransferOutcome, Uuid, World,
    WorldRef, abi, direct_player_checkpoint, menu_checkpoint, parse_edits, prepare, saved_data,
    sync_slot_edits,
};

pub static PAIR_SLOTS: abi::PlayerPairSlotsV1 = abi::PlayerPairSlotsV1 {
    size: size_of::<abi::PlayerPairSlotsV1>(),
    compare: compare_pair_slots,
};

pub static CROSS_WORLD_PAIR_SLOTS: abi::CrossWorldPlayerPairSlotsV1 =
    abi::CrossWorldPlayerPairSlotsV1 {
        size: size_of::<abi::CrossWorldPlayerPairSlotsV1>(),
        compare: compare_cross_world_pair_slots,
    };

unsafe extern "C" fn compare_pair_slots(
    world: WorldRef,
    first: EntityRef,
    first_slot: *const abi::PlayerSlotEdit,
    second: EntityRef,
    second_slot: *const abi::PlayerSlotEdit,
) -> bool {
    // SAFETY: the v1 caller borrows both players in this one world.
    unsafe { compare_cross_world_pair_slots(world, first, first_slot, world, second, second_slot) }
}

unsafe extern "C" fn compare_cross_world_pair_slots(
    world: WorldRef,
    first: EntityRef,
    first_slot: *const abi::PlayerSlotEdit,
    other: WorldRef,
    second: EntityRef,
    second_slot: *const abi::PlayerSlotEdit,
) -> bool {
    // SAFETY: both entity and world handles and slot descriptors are borrowed.
    let (Some(world), Some(first), Some(first_slot), Some(other), Some(second), Some(second_slot)) =
        (unsafe {
            (
                crate::content::world(world),
                crate::content::entity(first).and_then(EntityBase::get_player),
                first_slot.as_ref(),
                crate::content::world(other),
                crate::content::entity(second).and_then(EntityBase::get_player),
                second_slot.as_ref(),
            )
        })
    else {
        return false;
    };
    let (Some(first_edits), Some(second_edits)) = (
        parse_edits(std::slice::from_ref(first_slot), false),
        parse_edits(std::slice::from_ref(second_slot), false),
    ) else {
        return false;
    };
    if first.gameprofile.id == second.gameprofile.id
        || !can_compare_pair_slot(world, first)
        || !can_compare_pair_slot(other, second)
        || !same_pair_save(world, other)
    {
        return false;
    }
    let ((first, first_edits), (second, second_edits)) =
        if first.gameprofile.id < second.gameprofile.id {
            ((first, first_edits), (second, second_edits))
        } else {
            ((second, second_edits), (first, first_edits))
        };
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    let storage = &server.player_data_storage;
    let path = saved_data::world_save_path(world);
    storage
        .with_transfer_save(first, |first_save| {
            storage.with_transfer_save(second, |second_save| {
                let first_prepared = prepare(first.inventory(), &first_edits)?;
                let second_prepared = prepare(second.inventory(), &second_edits)?;
                let (first_checkpoint, first_marker) = direct_player_checkpoint(
                    first,
                    &first_prepared,
                    first_save,
                    &first_edits,
                    path.clone(),
                )?;
                let (second_checkpoint, second_marker) = direct_player_checkpoint(
                    second,
                    &second_prepared,
                    second_save,
                    &second_edits,
                    path.clone(),
                )?;
                let stages = [first_checkpoint, second_checkpoint];
                let mut edits = Vec::with_capacity(stages.len());
                for stage in stages {
                    if storage
                        .save_menu_preimage(&stage.player, stage.before_order, stage.before_nbt)
                        .is_err()
                    {
                        return None;
                    }
                    edits.push(TransferEdit {
                        target: Target::Player(stage.player),
                        before: Some(stage.before),
                        after: Some(stage.after),
                    });
                }
                let transfer = Transfer {
                    id: Uuid::new_v4(),
                    edits,
                };
                match saved_data::commit_transfer(
                    &path,
                    &transfer,
                    &mut menu_checkpoint::transfer::player::PlayerStorage(storage),
                ) {
                    TransferOutcome::Rejected(_) => return None,
                    TransferOutcome::CommittedPending(_) => {
                        saved_data::fail_stop("paired player slots require recovery")
                    }
                    TransferOutcome::Applied => {}
                }
                first.menu_checkpoint.store(first_marker);
                second.menu_checkpoint.store(second_marker);
                first_prepared.commit(&first_edits);
                second_prepared.commit(&second_edits);
                Some(())
            })
        })
        .map(|()| {
            sync_slot_edits(first, first_edits);
            sync_slot_edits(second, second_edits);
        })
        .is_some()
}

fn same_pair_save(world: &World, other: &World) -> bool {
    std::ptr::eq(world, other)
        || (world.server.ptr_eq(&other.server)
            && saved_data::world_save_path(world) == saved_data::world_save_path(other))
}

fn can_compare_pair_slot(world: &World, player: &Player) -> bool {
    std::ptr::eq(world, player.world().as_ref())
        && world
            .get_player_by_uuid(player.gameprofile.id)
            .is_some_and(|live| std::ptr::eq(live.as_ref(), player))
        && player.living_entity.is_alive()
        && !crate::interaction::has_staged_hand_use(player)
}
