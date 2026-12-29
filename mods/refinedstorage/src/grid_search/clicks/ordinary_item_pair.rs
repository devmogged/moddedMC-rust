//! Exact ordinary direct Receiver-side item payments across both owned banks.
use moddedmc_api::{
    Pos,
    containers::{
        self, CatalogueEnd, CatalogueView, LinkedCatalogueItemPair, LinkedCatalogueItemPairPayment,
    },
    content::{EntitySnapshot, World},
    multi_entity_cas::Participant,
};

use super::{Backend, Direction, Gesture, GhostClick, ItemOutcome, Session, native_stack};
use crate::{Opened, Role, bridge, storage_policy, transfer};

struct Bank {
    site: Pos,
    before: EntitySnapshot,
    after: Vec<u8>,
    moved: u32,
}

impl Bank {
    fn quote(
        world: World<'_>,
        target: &storage_policy::Target,
        gesture: &Gesture,
        remaining: u32,
        actor: &str,
        exhaustive_disks: Option<usize>,
    ) -> Option<Self> {
        let (before, after, moved) = if let Some(disks) = exhaustive_disks {
            if !matches!(gesture.direction, Direction::Withdraw { quick: false }) {
                return None;
            }
            target.prepare_exhaustive_drive_pair_withdraw(
                world,
                &gesture.item,
                remaining,
                disks,
                actor,
            )?
        } else {
            target.prepare_item_pair_move(
                world,
                &gesture.item,
                remaining,
                matches!(gesture.direction, Direction::Deposit { .. }),
                actor,
            )?
        };
        Some(Self {
            site: target.site,
            before,
            after,
            moved: moved.accepted,
        })
    }

    fn cells<'a>(&'a self, route: &'a [(Pos, EntitySnapshot); 2]) -> [Participant<'a>; 3] {
        let [first, second] = bridge::route_participants(route);
        [
            first,
            second,
            Participant {
                position: self.site,
                expected: &self.before,
                replacement: &self.after,
            },
        ]
    }
}

fn outcome(moved: u32, stored: u32, completed: bool) -> ItemOutcome {
    ItemOutcome {
        moved,
        stored,
        voided: 0,
        completed,
    }
}

/// None means an unrelated existing route; Some means this exact scope is
/// selected and no sequential fallback may pay part of the offered gesture.
pub(super) fn try_pay(
    gesture: &Gesture,
    backend: Backend<'_, '_>,
    ctx: &GhostClick<'_>,
    session: &Session,
    providers: &[transfer::Provider<'_>],
    other: &bridge::OutboundStock,
) -> Option<ItemOutcome> {
    if !backend.remote
        || session.role != Role::Grid
        || session.opened != Opened::AtBlock
        || !matches!(ctx.button, 0 | 1)
        || ctx.player_slot.is_some() && ctx.cursor.is_some()
        || !other.external.is_empty()
    {
        return None;
    }
    let link = session
        .wired_grid
        .filter(|link| !link.wireless() && !link.secured())?;
    let [transfer::Provider::Digital(far)] = providers else {
        return None;
    };
    let [near] = other.digital.as_slice() else {
        return None;
    };
    let near = &near.target;
    let far = *far;
    let (bank_role, exhaustive) = if near.ordinary_item_pair() && far.ordinary_item_pair() {
        (Role::Storage, false)
    } else if near.ordinary_drive_pair_current(ctx.world) == Some(true)
        && far.ordinary_drive_pair_current(backend.world) == Some(true)
        && near.policy.insert_priority != far.policy.insert_priority
        && near.policy.extract_priority != far.policy.extract_priority
    {
        // The existing finite single-cartridge pair is unchanged.
        (Role::Drive, false)
    } else if ctx.kind == super::GhostClickKind::Pickup
        && ctx.button == 1
        && matches!(gesture.direction, Direction::Withdraw { quick: false })
        && near.policy.insert_priority != far.policy.insert_priority
        && near.policy.extract_priority != far.policy.extract_priority
    {
        // Exactly two positive physical item cartridges in the higher
        // extraction-priority Drive, and one that can pay the whole
        // remainder in the other Drive. Exhausting both higher disks is
        // independent of the release's internal equal-priority source order.
        let ((high, high_world), (low, low_world)) =
            if near.policy.extract_priority > far.policy.extract_priority {
                ((near, ctx.world), (far, backend.world))
            } else {
                ((far, backend.world), (near, ctx.world))
            };
        let high_total = high.ordinary_drive_pair_current_total(high_world, &gesture.item, 2)?;
        let remaining = gesture.amount.checked_sub(high_total)?;
        if remaining == 0
            || low.ordinary_drive_pair_current_total(low_world, &gesture.item, 1)? < remaining
        {
            return None;
        }
        (Role::Drive, true)
    } else {
        return None;
    };
    let positions = [session.site, near.site, far.site];
    let direct = link.direct_item_pair(
        backend.api,
        ctx.world,
        backend.world,
        backend.net,
        positions,
        bank_role,
    );
    if direct == Some(false) {
        return None;
    }
    Some(
        direct
            .and_then(|_| containers::require_linked_catalogue_item_pair().ok())
            .and_then(|transfer| {
                pay(
                    transfer,
                    gesture,
                    backend,
                    ctx,
                    session,
                    (near, far, bank_role, exhaustive),
                    link,
                )
            })
            .unwrap_or_else(|| outcome(0, 0, false)),
    )
}

fn pay(
    transfer: LinkedCatalogueItemPair,
    gesture: &Gesture,
    backend: Backend<'_, '_>,
    ctx: &GhostClick<'_>,
    session: &Session,
    (near, far, bank_role, exhaustive): (
        &storage_policy::Target,
        &storage_policy::Target,
        Role,
        bool,
    ),
    link: bridge::WiredGrid,
) -> Option<ItemOutcome> {
    let insert = matches!(gesture.direction, Direction::Deposit { .. });
    let priority = |target: &storage_policy::Target| {
        if insert {
            target.policy.insert_priority
        } else {
            target.policy.extract_priority
        }
    };
    let actor = ctx.player.name();
    // Both are ordinary same-kind owned banks. Preserve the old Storage
    // Block tie order; a Drive pair has distinct signed directional priorities.
    // The new exhaustion quote is bound to exactly two disks first and one
    // last, so a replaced or newly insufficient bank cannot pay a prefix.
    let first_disks = exhaustive.then_some(2);
    let last_disks = exhaustive.then_some(1);
    let (local, remote) = if priority(near) > priority(far) {
        let local = Bank::quote(ctx.world, near, gesture, gesture.amount, actor, first_disks)?;
        let remote = Bank::quote(
            backend.world,
            far,
            gesture,
            gesture.amount.checked_sub(local.moved)?,
            actor,
            last_disks,
        )?;
        (local, remote)
    } else {
        let remote = Bank::quote(
            backend.world,
            far,
            gesture,
            gesture.amount,
            actor,
            first_disks,
        )?;
        let local = Bank::quote(
            ctx.world,
            near,
            gesture,
            gesture.amount.checked_sub(remote.moved)?,
            actor,
            last_disks,
        )?;
        (local, remote)
    };
    let amount = local.moved.checked_add(remote.moved)?;
    if exhaustive && amount != gesture.amount {
        return None;
    }
    if amount == 0 {
        return Some(outcome(0, 0, true));
    }
    let moved = native_stack(&gesture.item, amount)?;
    let carried;
    let end = match gesture.direction {
        Direction::Withdraw { quick: true } => CatalogueEnd::ToInventory,
        Direction::Withdraw { quick: false } => CatalogueEnd::ToCursor,
        Direction::Deposit { slot: Some(slot) } => {
            carried = native_stack(&gesture.item, gesture.item.count)?;
            CatalogueEnd::FromSlot(slot, &carried)
        }
        Direction::Deposit { slot: None } => CatalogueEnd::FromCursor,
    };
    // Resolve and authenticate the actual route again before its same-save
    // paired commit. Even a bank that paid zero remains an exact guard.
    let (here, there) =
        link.item_pair_route_witnesses(backend.api, ctx.world, backend.world, session.site)?;
    (link.direct_item_pair(
        backend.api,
        ctx.world,
        backend.world,
        backend.net,
        [session.site, near.site, far.site],
        bank_role,
    ) == Some(true))
    .then_some(())?;
    let view = CatalogueView {
        player: &ctx.player,
        menu: (backend.api.matrix_kind, ctx.inventory),
        cursor: ctx.cursor.unwrap_or_default(),
    };
    transfer
        .transfer(
            backend.world,
            view,
            LinkedCatalogueItemPairPayment {
                local: &local.cells(&here),
                remote: &remote.cells(&there),
                moved: &moved,
                player: end,
            },
        )
        .then_some(outcome(amount, remote.moved, true))
}
