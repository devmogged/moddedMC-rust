//! Pay one ordinary hand/cursor gesture through the authenticated two-card
//! view; the owned bank and player are local, the two transit cells are not.
use moddedmc_api::{
    containers::{self, CatalogueEnd, CatalogueView, RelayedCataloguePayment},
    multi_entity_cas::Participant,
};

use super::{Backend, Direction, Gesture, GhostClick, native_stack};
use crate::{
    bridge,
    security_manager::{self, Permission},
    storage_policy::{self, Redstone},
};

pub(super) fn pay(
    route: bridge::relayed::Route,
    gesture: &Gesture,
    backend: Backend<'_, '_>,
    click: &GhostClick<'_>,
) -> Option<u32> {
    let transfer = containers::require_relayed_catalogue().ok()?;
    let insert = matches!(gesture.direction, Direction::Deposit { .. });
    let authority = if insert {
        Permission::Insert
    } else {
        Permission::Extract
    };
    if !security_manager::allowed(
        backend.api,
        backend.world,
        backend.net.controller,
        &click.player,
        Permission::Open,
    ) || !security_manager::allowed(
        backend.api,
        backend.world,
        backend.net.controller,
        &click.player,
        authority,
    ) {
        return None;
    }
    let targets = storage_policy::targets(backend.api, backend.world, backend.net, insert)?;
    let [target] = targets.as_slice() else {
        return None;
    };
    if target.site != route.storage()
        || target.is_interface()
        || target.policy.redstone != Redstone::Ignore
    {
        // One admitted owned bank and no dependence on unfenced power input.
        return None;
    }
    let (before, after, count) = target.prepare_move_as(
        backend.world,
        &gesture.item,
        gesture.amount,
        insert,
        Some(click.player.name()),
    )?;
    if !route.still_owns_storage(backend.world, &before)
        || count.accepted != count.stored
        || count.accepted > gesture.amount
    {
        return None;
    }

    let moved = native_stack(&gesture.item, count.accepted)?;
    let carried;
    let player = match gesture.direction {
        Direction::Withdraw { quick: true } => CatalogueEnd::ToInventory,
        Direction::Withdraw { quick: false } => CatalogueEnd::ToCursor,
        Direction::Deposit { slot: Some(slot) } => {
            carried = native_stack(&gesture.item, gesture.item.count)?;
            CatalogueEnd::FromSlot(slot, &carried)
        }
        Direction::Deposit { slot: None } => CatalogueEnd::FromCursor,
    };
    let attached = route.local_guards(backend.world)?;
    let [grid, terminal, transmitter, controller] =
        attached.each_ref().map(|(position, expected)| Participant {
            position: *position,
            expected,
            replacement: &expected.nbt,
        });
    let local = [
        grid,
        terminal,
        transmitter,
        controller,
        Participant {
            position: target.site,
            expected: &before,
            replacement: &after,
        },
    ];
    let view = CatalogueView {
        player: &click.player,
        menu: (backend.api.matrix_kind, click.inventory),
        cursor: click.cursor.unwrap_or_default(),
    };
    route.with_transit(|world, witnesses| {
        transfer
            .transfer(
                world,
                view,
                RelayedCataloguePayment {
                    local: &local,
                    transit: &bridge::route_participants(&witnesses),
                    moved: &moved,
                    player,
                },
            )
            .then_some(count.accepted)
    })
}
