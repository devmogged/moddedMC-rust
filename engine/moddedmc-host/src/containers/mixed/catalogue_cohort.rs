//! Exact charged catalogue gestures across a bounded owned bank cohort.

use moddedmc_api::abi::{self, Str, WorldRef};

use super::{
    ContentEntitySettlement, MenuTarget, catalogue_end, decode_participant, read_exact_stack,
    stack_or_empty, world,
};

fn unchanged(cell: &ContentEntitySettlement) -> bool {
    cell.expected.entity.as_ref() == Some(&cell.replacement)
}

pub(super) unsafe extern "C" fn transfer(
    raw: WorldRef,
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    cursor: Str,
    descriptor: *const abi::LinkedCatalogueCohortEdit,
) -> bool {
    // SAFETY: the caller lends the descriptor and live handles synchronously.
    let (Some(remote), Some(player), Some(offer)) = (unsafe {
        (
            world(raw),
            crate::native::player(player),
            descriptor.as_ref(),
        )
    }) else {
        return false;
    };
    let actor_world = player.world();
    if std::ptr::eq(remote, actor_world.as_ref())
        || super::linked_world_server(remote, &actor_world).is_none()
        || !matches!(offer.device.slot, 0..=8 | 40)
        || offer.local_guards.is_null()
        || offer.remote_cells.is_null()
        || offer.local_count < 2
        || offer.remote_count < 3
        || offer.local_count.saturating_add(offer.remote_count)
            > abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
    {
        return false;
    }
    // SAFETY: both initialized arrays are lent and their lengths are bounded above.
    let (local, cells) = unsafe {
        (
            std::slice::from_raw_parts(offer.local_guards, offer.local_count),
            std::slice::from_raw_parts(offer.remote_cells, offer.remote_count),
        )
    };
    let (Some(cursor), Some(moved), Some(local), Some(cells)) = (
        stack_or_empty(cursor),
        read_exact_stack(offer.moved),
        decode(local),
        decode(cells),
    ) else {
        return false;
    };
    if moved.is_empty()
        || moved.item_count > moved.get_max_stack_size()
        || !local.iter().all(unchanged)
        || !cells.iter().any(|cell| !unchanged(cell))
        || cells.iter().filter(|cell| unchanged(cell)).count() < 2
    {
        return false;
    }
    let (Some(device_before), Some(device_after)) = (
        read_exact_stack(offer.device.expected),
        read_exact_stack(offer.device.replacement),
    ) else {
        return false;
    };
    if device_before.are_items_and_components_equal(&device_after) {
        return false;
    }
    let Some(end) = catalogue_end(&cursor, &moved, offer.end, offer.expected_slot) else {
        return false;
    };
    crate::player_transactions::transfer_menu::<true>(
        remote,
        player,
        Some(((kind, inventory), &cursor)),
        &moved,
        &end,
        MenuTarget::LinkedDeviceCohort {
            local: &local,
            remote: &cells,
        },
        Some(&offer.device),
    )
}

fn decode(raw: &[abi::ContentEntityEdit]) -> Option<Vec<ContentEntitySettlement>> {
    raw.iter().map(decode_participant).collect()
}
