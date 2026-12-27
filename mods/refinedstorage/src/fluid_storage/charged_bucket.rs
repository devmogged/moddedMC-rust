//! A Receiver-side handheld pays one exact bucket and its own physical FE together.
use moddedmc_api::{
    abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS,
    containers::{
        CatalogueEnd, LinkedCatalogueBucketCharge, LinkedCatalogueBucketDeviceSplitPayment,
    },
};

use super::{
    Action, BUCKET, BucketCell, BucketTargets, CatalogueView, ContainerSource, FluidClick, Grid,
    Network, Permission, Record, Resource, Runtime, Stack, World, aggregate_targets, catalogue,
    combined_banks::{Banks, Quote, participants},
    containers, from_bucket, player_storage, security_manager, storage_policy,
};
use crate::{Opened, bridge, wireless_energy::Cost};

pub(crate) fn can_open(opened: Opened, link: Option<bridge::WiredGrid>) -> bool {
    matches!(opened, Opened::WirelessGrid(_))
                // The protected item cohort has a third policy witness. Fluid paths
        // do not carry that witness, so do not expose their view or gestures.
        && link.is_some_and(|link| link.wireless() && !link.secured())
        && containers::require_linked_catalogue_bucket_device().is_ok()
        && moddedmc_api::multi_entity_cas::require_catalogue_menu().is_ok()
}

// Unknown or opted-in external sources need their own payment cohort, not a
// fallback that jumps ahead of a real provider in the released order.
fn targets(api: Runtime, world: World<'_>, net: &Network, insert: bool) -> Option<BucketTargets> {
    if !net.external.is_empty() {
        return None;
    }
    Some(BucketTargets::digital(storage_policy::targets(
        api, world, net, insert,
    )?))
}

pub(super) fn records(
    api: Runtime,
    local: World<'_>,
    remote: World<'_>,
    net: &Network,
    route: bridge::WiredGrid,
) -> Option<Vec<Record>> {
    let mut records = aggregate_targets(remote, targets(api, remote, net, false)?)?;
    records.retain(|record| record.resource.plain_bucket_fluid());
    if containers::require_linked_catalogue_bucket_device_split().is_ok()
        && let Some(banks) = Banks::owned(api, local, remote, net, route, false)
    {
        banks.records(&mut records)?;
    }
    Some(records)
}

pub(super) fn action(
    grid: &Grid,
    api: Runtime,
    ctx: &Action<'_>,
    shown: Option<&Record>,
    cursor: &[u8],
    gesture: FluidClick,
) {
    if !cursor.is_empty() {
        if !gesture.deposit_only()
            && let Some(shown) = shown.filter(|record| record.resource.plain_bucket_fluid())
            && Stack::parse(cursor).is_some_and(|stack| {
                stack.count == 1
                    && Stack::of("minecraft:bucket").is_some_and(|empty| stack.same_item(&empty))
            })
        {
            let _ = settle(
                grid,
                api,
                ctx,
                &shown.resource,
                cursor,
                if ctx.quick_move {
                    CatalogueEnd::ToInventory
                } else {
                    CatalogueEnd::ToCursor
                },
                (gesture == FluidClick::Right).then_some(shown),
            );
            return;
        }
        if !ctx.quick_move && shown.is_some() {
            deposit(grid, api, ctx, ContainerSource::cursor_container(cursor));
        }
        return;
    }
    let Some(shown) = shown.filter(|record| record.resource.plain_bucket_fluid()) else {
        return;
    };
    if gesture.deposit_only() {
        return;
    }
    let _ = settle(
        grid,
        api,
        ctx,
        &shown.resource,
        cursor,
        if ctx.quick_move {
            CatalogueEnd::ToInventory
        } else {
            CatalogueEnd::ToCursor
        },
        (gesture == FluidClick::Right).then_some(shown),
    );
}

pub(super) fn deposit(grid: &Grid, api: Runtime, ctx: &Action<'_>, input: ContainerSource<'_>) {
    let Some(resource) = Stack::parse(input.observed())
        .as_ref()
        .and_then(from_bucket)
        .filter(Resource::plain_bucket_fluid)
    else {
        return;
    };
    let payer = match input.physical {
        Some((slot @ 0..=35, stack)) if ctx.quick_move && input.cursor.is_empty() => {
            CatalogueEnd::FromSlot(slot as u8, stack)
        }
        None if !ctx.quick_move => CatalogueEnd::FromCursor,
        _ => return,
    };
    let _ = settle(grid, api, ctx, &resource, input.cursor, payer, None);
}

fn settle(
    grid: &Grid,
    api: Runtime,
    ctx: &Action<'_>,
    fluid: &Resource,
    cursor: &[u8],
    end: CatalogueEnd<'_>,
    half: Option<&Record>,
) -> Option<()> {
    let route = grid
        .wired
        .filter(|route| can_open(grid.opened, Some(*route)))?;
    let dimension = ctx.world.dimension_id()?;
    if !grid.valid(api, ctx.world, &ctx.player, dimension) {
        return None;
    }
    let split = if route.receiver_has_storage(api, ctx.world)? {
        Some(containers::require_linked_catalogue_bucket_device_split().ok()?)
    } else {
        None
    };
    let insert = matches!(end, CatalogueEnd::FromSlot(..) | CatalogueEnd::FromCursor);
    // The direct charged Host path admits the exact physical singleton cursor.
    // The existing two-bank cohort intentionally keeps its prior admission.
    if !insert && !cursor.is_empty() && split.is_some() {
        return None;
    }
    let access = if insert {
        Permission::Insert
    } else {
        Permission::Extract
    };
    // The opener's exact slot, nonce and foreign Controller anchor must still
    // match. The Host compares this physical edit alongside the separate payer.
    let charge = grid.opened.charge(
        &ctx.player,
        dimension,
        grid.site,
        if insert { Cost::Insert } else { Cost::Extract },
    )?;
    if charge.before == charge.after
        || !security_manager::allowed(api, ctx.world, grid.site, &ctx.player, access)
    {
        return None;
    }
    let local = bridge::route_witnesses(ctx.world, [grid.site, route.receiver_guard()])?;
    let transfer = containers::require_linked_catalogue_bucket_device().ok()?;
    bridge::with_receiver_device(
        api,
        ctx.world,
        grid.site,
        crate::network::Role::Wireless,
        Some(route),
        |remote, net, link| {
            if !security_manager::allowed(
                api,
                remote,
                net.controller,
                &ctx.player,
                Permission::Open,
            ) || !security_manager::allowed(api, remote, net.controller, &ctx.player, access)
            {
                return None;
            }
            if let Some(shown) = half
                && (u64::from(FluidClick::Right.available(shown.amount)) < BUCKET
                    || !records(api, ctx.world, remote, net, link)?.contains(shown))
            {
                return None;
            }
            let remote_route = bridge::route_witnesses(remote, link.source_guards())?;
            let view = CatalogueView {
                player: &ctx.player,
                menu: (api.matrix_kind, ctx.inventory),
                cursor,
            };
            let device = player_storage::device(&charge);
            if let Some(split) = split {
                let banks = Banks::owned(api, ctx.world, remote, net, link, insert)?;
                let Quote::Both(plan) = banks.charged_quote(fluid, insert, ctx.player.name())
                else {
                    // No charged local-only fallback or second token consumption.
                    return None;
                };
                if insert
                    && crate::fluid_processing::ResourceReceipts::plan(
                        remote,
                        net,
                        crate::autocrafting::Resource::Fluid(fluid.clone()),
                        BUCKET as u32,
                    )
                    .observed()
                {
                    // This suffix cannot pay a pending order as well as both banks.
                    return None;
                }
                return split
                    .transfer(
                        remote,
                        view,
                        LinkedCatalogueBucketDeviceSplitPayment {
                            local_cells: &bridge::with_route(&participants(&plan.local), &local),
                            remote_cells: &bridge::with_route(
                                &participants(&plan.remote),
                                &remote_route,
                            ),
                            fluid: &fluid.id,
                            player: end,
                            device,
                        },
                    )
                    .then_some(());
            }
            let cells = far_plan(api, remote, net, fluid, insert, ctx.player.name())?;
            transfer
                .transfer(
                    remote,
                    view,
                    LinkedCatalogueBucketCharge {
                        local_guards: &bridge::route_participants(&local),
                        remote_cells: &bridge::with_route(&participants(&cells), &remote_route),
                        fluid: &fluid.id,
                        player: end,
                        device,
                    },
                )
                .then_some(())
        },
    )?;
    ctx.player.action_bar(if insert {
        "Stored 1000 mB in fluid storage"
    } else {
        "Extracted 1000 mB from fluid storage"
    });
    let _ = catalogue::redraw_fluid(api, ctx.world, &ctx.player, ctx.inventory);
    Some(())
}

fn far_plan(
    api: Runtime,
    remote: World<'_>,
    net: &Network,
    fluid: &Resource,
    insert: bool,
    actor: &str,
) -> Option<Vec<BucketCell>> {
    let banks = targets(api, remote, net, insert)?;
    if banks
        .digital
        .iter()
        .any(|target| target.policy.redstone != storage_policy::Redstone::Ignore)
    {
        return None;
    }
    let plan = if insert {
        banks.prepare_processing_return(remote, net, fluid, BUCKET as u32, actor, true)?
    } else {
        banks.prepare_amount(remote, fluid, BUCKET as u32, false, Some(actor))?
    };
    (u64::from(plan.accepted) == BUCKET
        && u64::from(plan.retained) == BUCKET
        && plan.cells.len() + 4 <= MAX_MULTI_ENTITY_CAS_PARTICIPANTS)
        .then_some(plan.cells)
}
