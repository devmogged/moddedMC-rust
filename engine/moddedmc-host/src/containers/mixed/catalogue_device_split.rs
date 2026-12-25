//! Exact charged item gestures with a live Receiver-side owned bank.
use moddedmc_api::abi::{self, Str, WorldRef};

use super::{
    MenuTarget,
    catalogue_bucket_device::{charged, participants},
    catalogue_end, read_exact_stack, stack_or_empty, world,
};

pub(super) unsafe extern "C" fn transfer(
    raw: WorldRef,
    actor: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    cursor: Str,
    descriptor: *const abi::LinkedCatalogueDeviceSplitEdit,
) -> bool {
    // SAFETY: the view, descriptor and both world handles are lent through return.
    let (Some(remote), Some(player), Some(offer), Some(cursor)) = (unsafe {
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
        || offer.local_count < 3
        || offer.remote_count < 2
        || offer.local_cells.is_null()
        || offer.remote_cells.is_null()
        || offer.local_count.saturating_add(offer.remote_count)
            > abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
        || !charged(&offer.device)
    {
        return false;
    }
    // SAFETY: both descriptor arrays are non-null, bounded and lent through return.
    let (local, remote_cells) = unsafe {
        (
            std::slice::from_raw_parts(offer.local_cells, offer.local_count),
            std::slice::from_raw_parts(offer.remote_cells, offer.remote_count),
        )
    };
    let (Some(moved), Some(local), Some(cells)) = (
        read_exact_stack(offer.moved),
        participants(local, 2),
        participants(remote_cells, 2),
    ) else {
        return false;
    };
    if moved.is_empty() || moved.item_count > moved.get_max_stack_size() {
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
        MenuTarget::LinkedDeviceSplit {
            local: &local,
            remote: &cells,
        },
        Some(&offer.device),
    )
}
