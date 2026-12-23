//! A real uncharged catalogue action through one adjacent, read-only relay.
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

fn distinct(cells: &[ContentEntitySettlement]) -> bool {
    cells.iter().enumerate().all(|(index, cell)| {
        cells[..index]
            .iter()
            .all(|other| other.position != cell.position)
    })
}

fn decode<const N: usize>(
    records: &[abi::ContentEntityEdit; N],
) -> Option<[ContentEntitySettlement; N]> {
    records
        .iter()
        .map(decode_participant)
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()
}

fn admitted(
    [grid, receiver, transmitter, controller, bank]: &[ContentEntitySettlement; 5],
    [relay_receiver, relay_transmitter]: &[ContentEntitySettlement; 2],
) -> bool {
    [
        grid,
        receiver,
        transmitter,
        controller,
        relay_receiver,
        relay_transmitter,
    ]
    .into_iter()
    .all(unchanged)
        && !unchanged(bank)
        && adjacent(grid, receiver)
        && adjacent(transmitter, controller)
        && adjacent(controller, bank)
        && adjacent(relay_receiver, relay_transmitter)
}

pub(super) unsafe extern "C" fn transfer(
    raw: WorldRef,
    player: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    cursor: Str,
    descriptor: *const abi::RelayedCatalogueEdit,
) -> bool {
    // SAFETY: the caller lends the initialized fixed-size descriptor and both live handles.
    let (Some(transit), Some(player), Some(offer)) = (unsafe {
        (
            world(raw),
            crate::native::player(player),
            descriptor.as_ref(),
        )
    }) else {
        return false;
    };
    let local_world = player.world();
    if std::ptr::eq(transit, local_world.as_ref())
        || super::linked_world_server(transit, &local_world).is_none()
    {
        return false;
    }
    let (Some(cursor), Some(moved), Some(local), Some(relay)) = (
        stack_or_empty(cursor),
        read_exact_stack(offer.moved),
        decode(&offer.local),
        decode(&offer.transit),
    ) else {
        return false;
    };
    if moved.is_empty()
        || moved.item_count > moved.get_max_stack_size()
        || !player.can_interact_with_block_at(&local[0].position, 1.0)
        || !distinct(&local)
        || !admitted(&local, &relay)
    {
        return false;
    }
    let Some(end) = catalogue_end(&cursor, &moved, offer.end, offer.expected_slot) else {
        return false;
    };
    crate::player_transactions::transfer_menu::<true>(
        transit,
        player,
        Some(((kind, inventory), &cursor)),
        &moved,
        &end,
        MenuTarget::RelayedCatalogue {
            local: &local,
            transit: &relay,
        },
        None,
    )
}
