//! One real whole bucket can be funded by two owned banks of a paid Receiver.
use super::{
    Action, BUCKET, BucketCell, CarriedBucket, CatalogueView, ContainerSource, FluidClick, Grid,
    Network, Participant, Permission, Record, Resource, Runtime, Stack, World,
    aggregate_linked_catalogue, catalogue, containers, from_bucket, security_manager,
};
use crate::{bridge, storage_policy};
use moddedmc_api::{
    Pos,
    containers::{CatalogueEnd, LinkedCatalogueBucketCohortPayment},
    fluid_world::{self, LinkedNativeFluidCell},
};
use std::cmp::Reverse;

pub(super) fn supported() -> bool {
    containers::require_linked_catalogue_bucket_cohort().is_ok()
}

#[derive(Clone, Copy)]
enum Side {
    Controller,
    Receiver,
}

pub(crate) struct Banks<'receiver, 'controller> {
    receiver: World<'receiver>,
    controller: World<'controller>,
    local: Vec<storage_policy::Target>,
    remote: Vec<storage_policy::Target>,
}

pub(crate) struct Split {
    pub(crate) local: Vec<BucketCell>,
    pub(crate) remote: Vec<BucketCell>,
}

pub(crate) enum Quote {
    /// No receiver-side bank needs to participate: leave the far-only path intact.
    FarOnly,
    Refused,
    Both(Split),
}

impl<'receiver, 'controller> Banks<'receiver, 'controller> {
    pub(super) fn of(
        api: Runtime,
        receiver: World<'receiver>,
        controller: World<'controller>,
        net: &Network,
        route: bridge::WiredGrid,
        insert: bool,
    ) -> Option<Self> {
        if route.wireless() {
            return None;
        }
        let banks = Self::owned(api, receiver, controller, net, route, insert)?;
        (!banks.local.is_empty() && !banks.remote.is_empty()).then_some(banks)
    }

    pub(crate) fn owned(
        api: Runtime,
        receiver: World<'receiver>,
        controller: World<'controller>,
        net: &Network,
        route: bridge::WiredGrid,
        insert: bool,
    ) -> Option<Self> {
        if !net.external.is_empty() {
            return None;
        }
        let local = fluid_owners(receiver, route.owned_receiver_banks(api, receiver)?)?;
        let remote = fluid_owners(
            controller,
            storage_policy::targets(api, controller, net, insert)?,
        )?;
        Some(Self {
            receiver,
            controller,
            local,
            remote,
        })
    }

    // A local-only advertised row would promise a different transaction.
    // For this bounded route, combine only an existing plain far variant.
    pub(super) fn records(&self, far: &mut [Record]) -> Option<()> {
        for bank in &self.local {
            for record in bank.fluid_records(self.receiver)? {
                if record.resource.plain_bucket_fluid()
                    && let Some(row) = far.iter_mut().find(|far| far.resource == record.resource)
                {
                    row.amount = row.amount.saturating_add(record.amount);
                }
            }
        }
        Some(())
    }

    pub(super) fn quote(&self, fluid: &Resource, insert: bool, actor: &str) -> Quote {
        self.prepare(fluid, insert, actor, 4, true)
    }

    pub(super) fn charged_quote(&self, fluid: &Resource, insert: bool, actor: &str) -> Quote {
        // Keep an ordered local-only quote distinct from the old far-only path.
        self.prepare(fluid, insert, actor, 4, false)
    }

    pub(crate) fn pay_machine(
        &self,
        link: bridge::WiredGrid,
        site: Pos,
        fluid: &Resource,
        edit: LinkedNativeFluidCell<'_>,
        actor: &str,
    ) -> MachinePayment {
        let Ok(transfer) = fluid_world::require_linked_machine_source_cohort() else {
            return MachinePayment::FarOnly;
        };
        // Two topology witnesses per world and one actual native source cell.
        let plan = match self.prepare(fluid, !edit.insert, actor, 5, false) {
            Quote::FarOnly => return MachinePayment::FarOnly,
            Quote::Refused => return MachinePayment::Refused,
            Quote::Both(plan) => plan,
        };
        let (Some(local_route), Some(remote_route)) = (
            bridge::route_witnesses(self.receiver, [site, link.receiver_guard()]),
            bridge::route_witnesses(self.controller, link.source_guards()),
        ) else {
            return MachinePayment::Refused;
        };
        let local = participants(&plan.local);
        let remote = participants(&plan.remote);
        if transfer.compare(
            self.receiver,
            edit,
            &bridge::with_route(&local, &local_route),
            self.controller,
            &bridge::with_route(&remote, &remote_route),
        ) {
            MachinePayment::Paid
        } else {
            MachinePayment::Refused
        }
    }

    fn prepare(
        &self,
        fluid: &Resource,
        insert: bool,
        actor: &str,
        occupied: usize,
        legacy_local_fallback: bool,
    ) -> Quote {
        let mut offers = self
            .remote
            .iter()
            .map(|target| (Side::Controller, target))
            .chain(self.local.iter().map(|target| (Side::Receiver, target)))
            .collect::<Vec<_>>();
        // Stable priority ordering retains the ordinary drive-first and
        // Controller-first tie order already used by the item Grid.
        offers.sort_by_key(|(_, target)| {
            Reverse(if insert {
                target.policy.insert_priority
            } else {
                target.policy.extract_priority
            })
        });
        let mut remaining = BUCKET;
        let mut edits = Split {
            local: Vec::new(),
            remote: Vec::new(),
        };
        for (side, bank) in offers {
            let (world, cells) = match side {
                Side::Controller => (self.controller, &mut edits.remote),
                Side::Receiver => (self.receiver, &mut edits.local),
            };
            let Some((before, replacement, (accepted, retained))) =
                bank.prepare_fluid_move_as(world, fluid, remaining, insert, Some(actor))
            else {
                continue;
            };
            if accepted != retained {
                return Quote::Refused;
            }
            let Some(left) = remaining.checked_sub(accepted) else {
                return Quote::Refused;
            };
            remaining = left;
            cells.push(BucketCell {
                site: bank.site,
                before,
                replacement,
            });
            if remaining == 0 {
                break;
            }
        }
        if edits.local.is_empty()
            || (legacy_local_fallback && remaining == 0 && edits.remote.is_empty())
        {
            // This suffix is only for a real split. Leave single-world
            // selection on the old path before borrowing any click token.
            return Quote::FarOnly;
        }
        if remaining != 0
            || edits.remote.is_empty()
            || edits.local.len() + edits.remote.len() + occupied
                > moddedmc_api::abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
        {
            return Quote::Refused;
        }
        Quote::Both(edits)
    }
}

pub(crate) enum MachinePayment {
    FarOnly,
    Refused,
    Paid,
}

pub(super) fn participants(cells: &[BucketCell]) -> Vec<Participant<'_>> {
    cells
        .iter()
        .map(|cell| Participant {
            position: cell.site,
            expected: &cell.before,
            replacement: &cell.replacement,
        })
        .collect()
}

fn fluid_owners(
    world: World<'_>,
    raw: Vec<storage_policy::Target>,
) -> Option<Vec<storage_policy::Target>> {
    let mut owned = Vec::new();
    for target in raw {
        if target.fluid_capacity(world)? == 0 {
            continue;
        }
        // A live redstone neighbor is outside these owned guards.
        if target.is_interface() || target.policy.redstone != storage_policy::Redstone::Ignore {
            return None;
        }
        owned.push(target);
    }
    Some(owned)
}

pub(super) fn withdraw(
    grid: &Grid,
    api: Runtime,
    ctx: &Action<'_>,
    link: bridge::WiredGrid,
    shown: &Record,
    gesture: FluidClick,
) -> bool {
    if !shown.resource.plain_bucket_fluid() || gesture.deposit_only() {
        return false;
    }
    let player = if ctx.quick_move {
        CatalogueEnd::ToInventory
    } else {
        CatalogueEnd::ToCursor
    };
    pay(
        grid,
        api,
        ctx,
        link,
        Offer {
            fluid: &shown.resource,
            cursor: &[],
            end: player,
            half: (gesture == FluidClick::Right).then_some(shown),
        },
    )
}

pub(super) fn deposit(
    grid: &Grid,
    api: Runtime,
    ctx: &Action<'_>,
    link: bridge::WiredGrid,
    input: ContainerSource<'_>,
    on_row: bool,
) -> bool {
    let Some(fluid) = Stack::parse(input.observed())
        .as_ref()
        .and_then(from_bucket)
        .filter(Resource::plain_bucket_fluid)
    else {
        return false;
    };
    let player = match input.physical {
        Some((slot @ 0..=35, raw)) if ctx.quick_move && input.cursor.is_empty() => {
            CatalogueEnd::FromSlot(slot as u8, raw)
        }
        None if !ctx.quick_move && on_row => CatalogueEnd::FromCursor,
        _ => return false,
    };
    pay(
        grid,
        api,
        ctx,
        link,
        Offer {
            fluid: &fluid,
            cursor: input.cursor,
            end: player,
            half: None,
        },
    )
}

struct Offer<'a> {
    fluid: &'a Resource,
    cursor: &'a [u8],
    end: CatalogueEnd<'a>,
    half: Option<&'a Record>,
}

enum Outcome {
    FarOnly,
    Refused,
    Paid,
}

fn pay(
    grid: &Grid,
    api: Runtime,
    ctx: &Action<'_>,
    link: bridge::WiredGrid,
    offer: Offer<'_>,
) -> bool {
    let Ok(transfer) = containers::require_linked_catalogue_bucket_cohort() else {
        return false;
    };
    if link.wireless() || !matches!(grid.opened, crate::Opened::AtBlock) {
        return false;
    }
    let insert = matches!(
        offer.end,
        CatalogueEnd::FromCursor | CatalogueEnd::FromSlot(..)
    );
    let permission = if insert {
        Permission::Insert
    } else {
        Permission::Extract
    };
    let result = bridge::with_wired_grid(
        api,
        ctx.world,
        grid.site,
        Some(link),
        |remote, net, link| {
            let Some(banks) = Banks::of(api, ctx.world, remote, net, link, insert) else {
                return Some(Outcome::FarOnly);
            };
            let split = match banks.quote(offer.fluid, insert, ctx.player.name()) {
                Quote::FarOnly => return Some(Outcome::FarOnly),
                Quote::Refused => return Some(Outcome::Refused),
                Quote::Both(split) => split,
            };
            if !security_manager::allowed(api, ctx.world, grid.site, &ctx.player, permission)
                || !security_manager::allowed(
                    api,
                    remote,
                    net.controller,
                    &ctx.player,
                    Permission::Open,
                )
                || !security_manager::allowed(api, remote, net.controller, &ctx.player, permission)
            {
                return Some(Outcome::Refused);
            }
            if let Some(shown) = offer.half {
                let mut current = aggregate_linked_catalogue(api, remote, net)?;
                banks.records(&mut current)?;
                if u64::from(FluidClick::Right.available(shown.amount)) < BUCKET
                    || !current.contains(shown)
                {
                    return Some(Outcome::Refused);
                }
            }
            if insert {
                let receipt = crate::fluid_processing::ResourceReceipts::plan(
                    remote,
                    net,
                    crate::autocrafting::Resource::Fluid(offer.fluid.clone()),
                    BUCKET as u32,
                );
                // A two-bank return does not quietly bypass a real pending order.
                // The far-only path above already has its own released receipt plan.
                if receipt.observed() {
                    return Some(Outcome::Refused);
                }
            } else if !ctx
                .player
                .with_entity_context(|_, entity| CarriedBucket::find(entity).is_some())?
            {
                return Some(Outcome::Refused);
            }
            let local_guards =
                bridge::route_witnesses(ctx.world, [grid.site, link.receiver_guard()])?;
            let remote_guards = bridge::route_witnesses(remote, link.source_guards())?;
            fn edits(changes: &[BucketCell]) -> Vec<Participant<'_>> {
                changes
                    .iter()
                    .map(|cell| Participant {
                        position: cell.site,
                        expected: &cell.before,
                        replacement: &cell.replacement,
                    })
                    .collect()
            }
            let paid = transfer.transfer(
                remote,
                CatalogueView {
                    player: &ctx.player,
                    menu: (api.matrix_kind, ctx.inventory),
                    cursor: offer.cursor,
                },
                LinkedCatalogueBucketCohortPayment {
                    local_cells: &bridge::with_route(&edits(&split.local), &local_guards),
                    remote_cells: &bridge::with_route(&edits(&split.remote), &remote_guards),
                    fluid: &offer.fluid.id,
                    player: offer.end,
                },
            );
            Some(if paid {
                Outcome::Paid
            } else {
                Outcome::Refused
            })
        },
    );
    match result {
        Some(Outcome::FarOnly) => false,
        Some(Outcome::Paid) => {
            ctx.player.action_bar(if insert {
                "Stored 1000 mB in fluid storage"
            } else {
                "Extracted 1000 mB from fluid storage"
            });
            let _ = catalogue::redraw_fluid(api, ctx.world, &ctx.player, ctx.inventory);
            true
        }
        Some(Outcome::Refused) | None => true,
    }
}
