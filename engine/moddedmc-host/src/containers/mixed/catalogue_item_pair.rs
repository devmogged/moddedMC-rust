//! One direct ordinary Receiver-side item gesture and two exact owned banks.
use moddedmc_api::abi::{self, Str, WorldRef};

use super::{
    ContentEntitySettlement, MenuTarget, catalogue_end, decode_participant, read_exact_stack,
    stack_or_empty, world,
};

fn unchanged(cell: &ContentEntitySettlement) -> bool {
    cell.expected.entity.as_ref() == Some(&cell.replacement)
}

const fn adjacent(a: &ContentEntitySettlement, b: &ContentEntitySettlement) -> bool {
    let (a, b) = (a.position.0, b.position.0);
    a.x.abs_diff(b.x)
        .saturating_add(a.y.abs_diff(b.y))
        .saturating_add(a.z.abs_diff(b.z))
        == 1
}

fn direct([first, route, bank]: &[ContentEntitySettlement; 3]) -> bool {
    first.position != bank.position
        && unchanged(first)
        && unchanged(route)
        && adjacent(first, route)
        && adjacent(route, bank)
}

fn decode(records: &[abi::ContentEntityEdit; 3]) -> Option<[ContentEntitySettlement; 3]> {
    records
        .iter()
        .map(decode_participant)
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()
}

pub(super) unsafe extern "C" fn transfer(
    raw: WorldRef,
    actor: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    cursor: Str,
    descriptor: *const abi::LinkedCatalogueItemPairEdit,
) -> bool {
    // SAFETY: the caller lends the initialized fixed descriptor and both live handles.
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
        || player.is_spectator()
        || !player.living_entity.is_alive()
    {
        return false;
    }
    let (Some(moved), Some(local), Some(cells)) = (
        read_exact_stack(offer.moved),
        decode(&offer.local),
        decode(&offer.remote),
    ) else {
        return false;
    };
    if moved.is_empty()
        || moved.item_count > moved.get_max_stack_size()
        || !direct(&local)
        || !direct(&cells)
        || (unchanged(&local[2]) && unchanged(&cells[2]))
        || !player.can_interact_with_block_at(&local[0].position, 1.0)
    {
        return false;
    }
    let Some(end) = catalogue_end(&cursor, &moved, offer.end, offer.expected_slot) else {
        return false;
    };
    // Both owned route arrays, the exact ordinary typed click and the physical
    // cursor/player destination enter the existing one-decision journal. No
    // device debit is fabricated for the ordinary placed Grid.
    crate::player_transactions::transfer_menu::<true>(
        remote,
        player,
        Some(((kind, inventory), &cursor)),
        &moved,
        &end,
        MenuTarget::LinkedItemPair {
            local: &local,
            remote: &cells,
        },
        None,
    )
}
