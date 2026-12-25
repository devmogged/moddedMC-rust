//! Compare one real paid control with a physical device and one remote owned edit.
use moddedmc_api::abi::{self, PlayerRef, WorldRef};
use pumpkin_core::{
    entity::{EntityBase, player::Player},
    world::World,
};
use pumpkin_util::GameMode;
use std::{ptr, slice, sync::Arc};

use super::{
    Edit, Image, apply_archive_slot_edits, commit_catalogue_peer, parse_edits,
    player_block_transfer, prepare, same, sync_give, withdrawal_worlds,
};
use crate::{
    containers::MenuTarget,
    content,
    interaction::{self, TransactionAccess},
    inventory_menu::{ScreenView, paid_control},
    menu_checkpoint::{
        self,
        transfer::block::{ContentEntitySettlement, decode_participant},
    },
};

pub static TABLE: abi::LinkedManagedSlotEditV1 = abi::LinkedManagedSlotEditV1 {
    size: size_of::<abi::LinkedManagedSlotEditV1>(),
    allow: paid_control::allow,
    compare,
};

pub static TABLE_V2: abi::LinkedManagedSlotEditV2 = abi::LinkedManagedSlotEditV2 {
    size: size_of::<abi::LinkedManagedSlotEditV2>(),
    allow: paid_control::allow,
    compare: compare_v2,
};

struct Cohort<const N: usize> {
    local: [ContentEntitySettlement; N],
    remote: [ContentEntitySettlement; 3],
}

struct Payment<'a> {
    kind: u64,
    inventory: u64,
    control: u8,
    reserved: [u8; 7],
    device: &'a abi::PlayerSlotEdit,
    local: *const abi::ContentEntityEdit,
    remote: *const abi::ContentEntityEdit,
}

fn decode<const N: usize>(
    cells: &[abi::ContentEntityEdit],
    owner: &str,
    changed: Option<usize>,
) -> Option<[ContentEntitySettlement; N]> {
    let mut decoded = Vec::with_capacity(N);
    for (index, cell) in cells.iter().enumerate() {
        let cell = decode_participant(cell)?;
        if content::block_owner(cell.expected.state.to_block()) != Some(owner)
            || (cell.expected.entity.as_ref() != Some(&cell.replacement))
                != (changed == Some(index))
            || decoded
                .iter()
                .any(|prior: &ContentEntitySettlement| prior.position == cell.position)
        {
            return None;
        }
        decoded.push(cell);
    }
    decoded.try_into().ok()
}

unsafe extern "C" fn compare(
    actor: PlayerRef,
    local: WorldRef,
    remote: WorldRef,
    payment: *const abi::LinkedManagedSlotEdit,
) -> bool {
    // SAFETY: V1 lends a descriptor with exactly two local and three remote cells.
    let Some(payment) = (unsafe { payment.as_ref() }) else {
        return false;
    };
    // SAFETY: these are the V1 descriptor's exact borrowed arrays and handles.
    unsafe {
        compare_bounded::<2>(
            actor,
            local,
            remote,
            &Payment {
                kind: payment.kind,
                inventory: payment.inventory,
                control: payment.control,
                reserved: payment.reserved,
                device: &payment.device,
                local: payment.local,
                remote: payment.remote,
            },
        )
    }
}

unsafe extern "C" fn compare_v2(
    actor: PlayerRef,
    local: WorldRef,
    remote: WorldRef,
    payment: *const abi::LinkedManagedSlotEditV2Request,
) -> bool {
    // SAFETY: V2 lends a descriptor with exactly three local and three remote cells.
    let Some(payment) = (unsafe { payment.as_ref() }) else {
        return false;
    };
    // SAFETY: these are the V2 descriptor's exact borrowed arrays and handles.
    unsafe {
        compare_bounded::<3>(
            actor,
            local,
            remote,
            &Payment {
                kind: payment.kind,
                inventory: payment.inventory,
                control: payment.control,
                reserved: payment.reserved,
                device: &payment.device,
                local: payment.local,
                remote: payment.remote,
            },
        )
    }
}

/// Both published versions share the actual paid control and journal path.
/// The private const arity is selected only by the corresponding ABI entry.
unsafe fn compare_bounded<const N: usize>(
    actor: PlayerRef,
    local: WorldRef,
    remote: WorldRef,
    payment: &Payment<'_>,
) -> bool {
    // SAFETY: the caller lends the actual player and both loaded worlds for this call.
    let (Some(player), Some(local), Some(remote)) = (unsafe {
        (
            actor.0.cast::<Player>().as_ref(),
            content::world(local),
            content::world(remote),
        )
    }) else {
        return false;
    };
    if payment.reserved != [0; 7]
        || payment.local.is_null()
        || payment.remote.is_null()
        || !matches!(payment.device.slot, 0..=8 | 40)
        || !actor_current(player, local)
        || ptr::eq(local, remote)
        || !matches!(
            interaction::transaction_hand(player),
            Ok(TransactionAccess::Live)
        )
    {
        return false;
    }
    let Some((view, owner, owner_index)) =
        paid_control::claim(player, payment.kind, payment.inventory, payment.control)
    else {
        return false;
    };
    // SAFETY: each published descriptor lends its exact local arity and three remote cells.
    let (Some(local_cells), Some(remote_cells)) = (unsafe {
        (
            decode::<N>(slice::from_raw_parts(payment.local, N), owner, None),
            decode(slice::from_raw_parts(payment.remote, 3), owner, Some(2)),
        )
    }) else {
        return false;
    };
    let Some(edits) = parse_edits(slice::from_ref(payment.device), false) else {
        return false;
    };
    let edit = &edits[0];
    if edit.expected.is_empty()
        || edit.expected.item != edit.replacement.item
        || edit.expected.item_count != edit.replacement.item_count
        || same(&edit.expected, &edit.replacement)
        || !content::owns_content_item(owner_index, edit.expected.item.id)
    {
        return false;
    }

    sync_give(
        player,
        settle(
            player,
            local,
            remote,
            &view,
            &Cohort {
                local: local_cells,
                remote: remote_cells,
            },
            edits,
        ),
    )
}

fn actor_current(player: &Player, world: &World) -> bool {
    ptr::eq(world, player.world().as_ref())
        && !player.get_entity().is_removed()
        && player.gamemode.load() == GameMode::Survival
        && player.living_entity.is_alive()
}

fn settle<const N: usize>(
    player: &Player,
    local: &World,
    remote: &World,
    view: &ScreenView,
    cohort: &Cohort<N>,
    edits: Vec<Edit>,
) -> Option<Vec<Edit>> {
    let (server, destination, true) = withdrawal_worlds::<true>(remote, player)? else {
        return None;
    };
    if !ptr::eq(local, destination.as_ref()) {
        return None;
    }
    server
        .player_data_storage
        .with_transfer_cursor(player, |save, cursor, _| {
            if !actor_current(player, local)
                || !Arc::ptr_eq(view, &*player.current_screen_handler.try_lock().ok()?)
                || !cursor.is_empty()
                || *server.player_data_storage.save_root()? != remote.level.level_folder.root_folder
                || menu_checkpoint::metadata(&save.nbt)? != save.predecessor
            {
                return None;
            }
            let remote_gate = remote.try_entity_checkpoint()?;
            let local_gate = local.try_entity_checkpoint()?;
            let id = player.gameprofile.id;
            let mut image = Image::from_nbt(id, &save.nbt)?;
            if !image.cursor.is_empty() {
                return None;
            }
            let prepared = prepare(player.inventory(), &edits)?;
            if !prepared.matches_image(&image) {
                return None;
            }
            let before = image.encode()?;
            apply_archive_slot_edits(&mut image, &edits)?;
            image.revision = image.revision.checked_add(1)?;
            let after = image.encode()?;
            let mut nbt = save.nbt.clone();
            image.write_nbt(&mut nbt)?;
            let metadata = menu_checkpoint::metadata(&nbt)?;
            let persisted = server
                .player_data_storage
                .save_menu_preimage(&id, save.before_order, save.nbt.clone())
                .ok()?;
            if Image::from_nbt(id, &persisted)?.encode()? != before
                || !commit_catalogue_peer(
                    remote,
                    &server,
                    &remote_gate,
                    (local, Some(&local_gate)),
                    MenuTarget::LinkedDeviceCohort {
                        local: &cohort.local,
                        remote: &cohort.remote,
                    },
                    player_block_transfer(id, before, after, None),
                    Vec::new(),
                )
            {
                return None;
            }
            player.menu_checkpoint.store(metadata);
            prepared.commit(&edits);
            Some(edits)
        })
}
