//! Real carried bucket settlement against owned digital stock on both loaded worlds.
use moddedmc_api::abi::{self, Str, WorldRef};
use pumpkin_data::{item::Item, item_stack::ItemStack};

use super::{
    MenuTarget,
    catalogue_bucket_device::{bucket_end, participants},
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
    // SAFETY: the caller lends live handles, the descriptor and stack bytes until return.
    let (Some(remote), Some(player), Some(request), Some(cursor)) = (unsafe {
        (
            world(raw),
            crate::native::player(actor),
            descriptor.as_ref(),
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
        bucket_end(request.end, request.expected_slot, &cursor, filled, None),
    ) else {
        return false;
    };
    player_transactions::transfer_menu::<true>(
        remote,
        player,
        Some(((kind, inventory), &cursor)),
        &ItemStack::new(1, filled),
        &end,
        MenuTarget::LinkedBucketCohort {
            local: &local,
            remote: &remote_cells,
        },
        None,
    )
}
