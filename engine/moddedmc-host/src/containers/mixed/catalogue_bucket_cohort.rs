//! Real carried bucket settlement against owned digital stock on both loaded worlds.
use moddedmc_api::abi::{self, Str, WorldRef};
use pumpkin_data::{item::Item, item_stack::ItemStack};

use super::{
    MenuTarget,
    catalogue_bucket_device::{bucket_end, charged, participants},
    stack_or_empty, world,
};
use crate::player_transactions;

pub(super) unsafe extern "C" fn transfer(
    raw: WorldRef,
    actor: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    cursor: Str,
    descriptor: *const abi::LinkedCatalogueBucketCohortEdit,
) -> bool {
    // SAFETY: the caller lends the descriptor until return.
    let Some(request) = (unsafe { descriptor.as_ref() }) else {
        return false;
    };
    settle(raw, actor, (kind, inventory), cursor, request, None)
}

pub(super) unsafe extern "C" fn transfer_device(
    raw: WorldRef,
    actor: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    cursor: Str,
    descriptor: *const abi::LinkedCatalogueBucketDeviceSplitEdit,
) -> bool {
    // SAFETY: the caller lends the descriptor until return.
    let Some(offer) = (unsafe { descriptor.as_ref() }) else {
        return false;
    };
    charged(&offer.device)
        && settle(
            raw,
            actor,
            (kind, inventory),
            cursor,
            &offer.bucket,
            Some(&offer.device),
        )
}

fn settle(
    raw: WorldRef,
    actor: abi::PlayerRef,
    menu: (u64, u64),
    cursor: Str,
    request: &abi::LinkedCatalogueBucketCohortEdit,
    device: Option<&abi::PlayerSlotEdit>,
) -> bool {
    // SAFETY: the entry point lends both live handles and cursor bytes until return.
    let (Some(remote), Some(player), Some(cursor)) = (unsafe {
        (
            world(raw),
            crate::native::player(actor),
            stack_or_empty(cursor),
        )
    }) else {
        return false;
    };
    let current = player.world();
    if std::ptr::eq(remote, current.as_ref())
        || super::linked_world_server(remote, &current).is_none()
        || request.local_count < 3
        || request.remote_count < 3
        || request.local_cells.is_null()
        || request.remote_cells.is_null()
        || request.local_count.saturating_add(request.remote_count)
            > abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
        || request.fluid.ptr.is_null()
        || !(1..=1024).contains(&request.fluid.len)
    {
        return false;
    }
    // SAFETY: both descriptor arrays and fluid identifier are bounded and lent through return.
    let (local, remote_image, fluid) = unsafe {
        (
            std::slice::from_raw_parts(request.local_cells, request.local_count),
            std::slice::from_raw_parts(request.remote_cells, request.remote_count),
            request.fluid.str(),
        )
    };
    let filled = match fluid {
        "minecraft:water" => &Item::WATER_BUCKET,
        "minecraft:lava" => &Item::LAVA_BUCKET,
        _ => return false,
    };
    let (Some(local), Some(remote_cells), Some(end)) = (
        participants(local, 2),
        participants(remote_image, 2),
        bucket_end(
            request.end,
            request.expected_slot,
            &cursor,
            filled,
            device.map(|edit| edit.slot),
            false,
        ),
    ) else {
        return false;
    };
    let target = if device.is_some() {
        MenuTarget::LinkedDeviceSplit {
            local: &local,
            remote: &remote_cells,
        }
    } else {
        MenuTarget::LinkedBucketCohort {
            local: &local,
            remote: &remote_cells,
        }
    };
    player_transactions::transfer_menu::<true>(
        remote,
        player,
        Some((menu, &cursor)),
        &ItemStack::new(1, filled),
        &end,
        target,
        device,
    )
}
