//! Plan only the exact owned digital stock a paid wireless gesture can move.

use moddedmc_api::{
    Pos,
    abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS,
    containers::{CatalogueEnd, CatalogueView, LinkedCatalogueCharge, LinkedCatalogueCohort},
    content::{EntitySnapshot, World},
    multi_entity_cas::Participant,
};

use super::{
    Backend, Charge, Direction, Gesture, GhostClick, Session, native_stack, player_storage,
};
use crate::{bridge, transfer};

struct Bank {
    position: Pos,
    before: EntitySnapshot,
    after: Vec<u8>,
}

impl Bank {
    fn participant(&self) -> Participant<'_> {
        Participant {
            position: self.position,
            expected: &self.before,
            replacement: &self.after,
        }
    }
}

pub(super) fn pay(
    transfer: LinkedCatalogueCohort,
    gesture: &Gesture,
    backend: Backend<'_, '_>,
    ctx: &GhostClick<'_>,
    session: &Session,
    providers: &[transfer::Provider<'_>],
    charge: &Charge,
) -> Option<u32> {
    let link = session.wired_grid.filter(|link| link.wireless())?;
    let local = bridge::route_witnesses(ctx.world, [session.site, link.receiver_guard()])?;
    let remote = bridge::route_witnesses(backend.world, link.source_guards())?;
    let insert = matches!(gesture.direction, Direction::Deposit { .. });
    let (banks, quantity) = plan(backend.world, ctx.player.name(), gesture, insert, providers)?;
    let stack = native_stack(&gesture.item, quantity)?;
    let carried;
    let end = match gesture.direction {
        Direction::Withdraw { quick: true } => CatalogueEnd::ToInventory,
        Direction::Withdraw { quick: false } => CatalogueEnd::ToCursor,
        Direction::Deposit { slot: Some(slot) } if u32::from(slot) != charge.slot => {
            carried = native_stack(&gesture.item, gesture.item.count)?;
            CatalogueEnd::FromSlot(slot, &carried)
        }
        Direction::Deposit { slot: None } => CatalogueEnd::FromCursor,
        Direction::Deposit { .. } => return None,
    };
    let edits = banks.iter().map(Bank::participant).collect::<Vec<_>>();
    let changes = bridge::with_route(&edits, &remote);
    transfer
        .transfer(
            backend.world,
            CatalogueView {
                player: &ctx.player,
                menu: (backend.api.matrix_kind, ctx.inventory),
                cursor: ctx.cursor.unwrap_or_default(),
            },
            LinkedCatalogueCharge {
                local_guards: &bridge::route_participants(&local),
                remote_cells: &changes,
                moved: &stack,
                player: end,
                device: player_storage::device(charge),
            },
        )
        .then_some(quantity)
}

fn plan(
    remote: World<'_>,
    actor: &str,
    gesture: &Gesture,
    insert: bool,
    providers: &[transfer::Provider<'_>],
) -> Option<(Vec<Bank>, u32)> {
    let mut edits = Vec::<Bank>::new();
    let mut remaining = gesture.amount;
    for provider in providers {
        if remaining == 0 {
            break;
        }
        let transfer::Provider::Digital(target) = provider else {
            return None;
        };
        if target.is_interface() {
            return None;
        }
        if edits.iter().any(|p| p.position == target.site) {
            continue;
        }
        let Some((before, after, part)) =
            target.prepare_move_as(remote, &gesture.item, remaining, insert, Some(actor))
        else {
            continue;
        };
        if part.accepted != part.stored
            || part.accepted > remaining
            || edits.len() + 4 >= MAX_MULTI_ENTITY_CAS_PARTICIPANTS
        {
            // Do not reinterpret a requested Void policy or an unbounded plan
            // as a paid partial transfer to some lower-priority stock.
            return None;
        }
        remaining -= part.accepted;
        edits.push(Bank {
            position: target.site,
            before,
            after,
        });
    }
    (!edits.is_empty()).then_some((edits, gesture.amount - remaining))
}
