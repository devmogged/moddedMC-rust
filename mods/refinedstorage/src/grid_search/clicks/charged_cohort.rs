//! Plan only the exact owned digital stock a paid wireless gesture can move.

use moddedmc_api::{
    Pos,
    abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS,
    containers::{
        self, CatalogueEnd, CatalogueView, LinkedCatalogueCharge, LinkedCatalogueCohort,
        LinkedCatalogueDeviceSplitPayment,
    },
    content::{EntitySnapshot, World},
    multi_entity_cas::Participant,
};

use super::{
    Backend, Charge, Direction, Gesture, GhostClick, Session, native_stack, player_storage,
};
use crate::{bridge, security_manager::Permission, transfer};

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
    let split = containers::require_linked_catalogue_device_split().ok();
    let receivers = match split.as_ref() {
        Some(_) => link.receiver_targets(backend.api)?,
        None => Vec::new(),
    };
    let mut candidates = providers
        .iter()
        .map(|provider| (false, provider))
        .collect::<Vec<_>>();
    let local_providers = receivers
        .iter()
        .map(|entry| transfer::Provider::Digital(&entry.target))
        .collect::<Vec<_>>();
    candidates.extend(local_providers.iter().map(|provider| (true, provider)));
    // The normal order spans both sides, with Controller providers first on a
    // true tie. Same coordinates in the two actual dimensions are distinct.
    candidates.sort_by_key(|(_, provider)| provider.order(insert));
    let plan = plan(
        backend.world,
        ctx.world,
        ctx.player.name(),
        gesture,
        insert,
        candidates,
    )?;
    let stack = native_stack(&gesture.item, plan.quantity)?;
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
    let edits = plan
        .remote
        .iter()
        .map(Bank::participant)
        .collect::<Vec<_>>();
    let remote = bridge::with_route(&edits, &remote);
    let view = CatalogueView {
        player: &ctx.player,
        menu: (backend.api.matrix_kind, ctx.inventory),
        cursor: ctx.cursor.unwrap_or_default(),
    };
    let device = player_storage::device(charge);
    let accepted = if link.secured() {
        if !plan.local.is_empty() || plan.remote.len() != 1 {
            return None;
        }
        let permission = if insert {
            Permission::Insert
        } else {
            Permission::Extract
        };
        let (position, policy) = link.security_witness(
            backend.api,
            ctx.world,
            &ctx.player,
            &[Permission::Open, permission],
        )?;
        let [antenna, receiver] = bridge::route_participants(&local);
        let policy = Participant {
            position,
            expected: &policy,
            replacement: &policy.nbt,
        };
        // The established cohort already fences every unchanged local
        // witness. This is the guarded path, not a lower-authority retry.
        transfer.transfer(
            backend.world,
            view,
            LinkedCatalogueCharge {
                local_guards: &[antenna, receiver, policy],
                remote_cells: &remote,
                moved: &stack,
                player: end,
                device,
            },
        )
    } else if plan.local.is_empty() {
        transfer.transfer(
            backend.world,
            view,
            LinkedCatalogueCharge {
                local_guards: &bridge::route_participants(&local),
                remote_cells: &remote,
                moved: &stack,
                player: end,
                device,
            },
        )
    } else {
        let edits = plan.local.iter().map(Bank::participant).collect::<Vec<_>>();
        split?.transfer(
            backend.world,
            view,
            LinkedCatalogueDeviceSplitPayment {
                local_cells: &bridge::with_route(&edits, &local),
                remote_cells: &remote,
                moved: &stack,
                player: end,
                device,
            },
        )
    };
    accepted.then_some(plan.quantity)
}

#[derive(Default)]
struct Plan {
    local: Vec<Bank>,
    remote: Vec<Bank>,
    quantity: u32,
}

fn plan<'a>(
    remote: World<'_>,
    actor_world: World<'_>,
    actor: &str,
    gesture: &Gesture,
    insert: bool,
    providers: impl IntoIterator<Item = (bool, &'a transfer::Provider<'a>)>,
) -> Option<Plan> {
    let mut plan = Plan::default();
    let mut remaining = gesture.amount;
    for (local, provider) in providers {
        if remaining == 0 {
            break;
        }
        let transfer::Provider::Digital(target) = provider else {
            return None;
        };
        if target.is_interface() {
            return None;
        }
        let cell_count = plan.local.len() + plan.remote.len();
        let edits = if local {
            &mut plan.local
        } else {
            &mut plan.remote
        };
        let world = if local { actor_world } else { remote };
        if edits.iter().any(|p| p.position == target.site) {
            continue;
        }
        let Some((before, after, part)) =
            target.prepare_move_as(world, &gesture.item, remaining, insert, Some(actor))
        else {
            continue;
        };
        if part.accepted != part.stored
            || part.accepted > remaining
            || cell_count + 4 >= MAX_MULTI_ENTITY_CAS_PARTICIPANTS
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
    plan.quantity = gesture.amount - remaining;
    (plan.quantity != 0).then_some(plan)
}
