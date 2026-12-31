use super::{
    Action, BucketTargets, CarriedBucket, CatalogueView, ContainerMove, ContainerPayment,
    ContainerSource, Entity, FluidClick, GhostClick, GhostClickKind, Grid, LinkedBankQuote,
    LinkedFluidContainer, LinkedFluidProvider, Participant, Permission, Player, Record, Runtime,
    Stack, World, aggregate_linked_catalogue, catalogue, charged_bucket, combined_banks,
    containers, fence_linked_cells, security_manager, settle_container_menu, transfer,
};

impl Grid {
    pub(crate) fn catalogue_cells_owned(&self, api: Runtime, world: World<'_>) -> bool {
        if self.wired.is_some() {
            return true;
        }
        crate::graph(api, world, self.site)
            .is_ok_and(|net| !transfer::has_unplanned_external(world, &net))
    }

    /// An already-open ordinary typed Grid remains usable for one exact
    /// empty-cursor water gesture after a single registered item contact joins
    /// its live graph. Initial openings keep their original legacy/typed
    /// decision. All other formerly blocked stale-typed gestures stay blocked.
    pub(crate) fn local_registered_water_click(&self, api: Runtime, ctx: &GhostClick<'_>) -> bool {
        if self.wired.is_some()
            || self.opened.wireless()
            || ctx.kind != GhostClickKind::Pickup
            || ctx.button != 0
            || ctx.cursor.is_some()
            || ctx.player_slot.is_some()
            || ctx.slot.is_none_or(|slot| slot >= catalogue::CAPACITY)
            || !ctx
                .stack
                .and_then(Stack::parse)
                .is_some_and(|sample| sample.id == "minecraft:water_bucket" && sample.count == 1)
            || containers::require_local_registered_catalogue_water().is_err()
            || !ctx
                .player
                .with_entity_context(|_, entity| CarriedBucket::find(entity))
                .is_some_and(|carried| carried.is_none())
        {
            return false;
        }
        let Ok(net) = crate::graph(api, ctx.world, self.site) else {
            return false;
        };
        if net.external.len() != 1 {
            return false;
        }
        let external = transfer::external_connections(ctx.world, &net, false);
        let [(endpoint, policy)] = external.as_slice() else {
            return false;
        };
        policy.redstone == crate::storage_policy::Redstone::Ignore
            && Stack::of("minecraft:bucket").is_some_and(|plain| policy.permits_item(&plain, false))
            && api
                .containers
                .has_handler(ctx.world, endpoint.pos, endpoint.face)
            && ctx.world.entity_snapshot(endpoint.pos).is_some()
    }

    pub(crate) fn depleted(&self, player: &Player<'_>, dimension: &str) -> bool {
        self.opened.discharged(player, dimension, self.site)
    }

    pub(crate) fn shift_container(&self, api: Runtime, ctx: &GhostClick<'_>) {
        let Some(source) = ContainerSource::shift(ctx) else {
            return;
        };
        let action = Action::click(ctx.player, ctx.world, ctx.inventory, 0, true);
        if let Some(link) = self.wired {
            if link.wireless() {
                charged_bucket::deposit(self, api, &action, source);
            } else {
                self.linked_carried(api, &action, link, source, None, FluidClick::Entire);
            }
        } else {
            self.container_click(api, &action, None, source, FluidClick::Entire);
        }
    }

    pub(super) fn linked_carried(
        &self,
        api: Runtime,
        ctx: &Action<'_>,
        link: crate::bridge::WiredGrid,
        source: ContainerSource<'_>,
        shown: Option<&Record>,
        gesture: FluidClick,
    ) {
        if combined_banks::deposit(self, api, ctx, link, source, shown.is_some()) {
            return;
        }
        if source.registered() {
            let _ = self.exchange_linked_container(api, ctx, link, source, shown, gesture);
            return;
        }
        if containers::require_linked_catalogue_bucket_provider().is_ok()
            && self.exchange_linked_container(api, ctx, link, source, shown, gesture) != Some(false)
        {
            return;
        }
        if shown.is_some() || source.physical.is_some() {
            let _ = self.deposit_linked_bucket(api, ctx, link, source);
        }
    }

    // False means no provider was chosen and no gesture was consumed. A refused
    // or stale provider must never fall back to a different payment.
    fn exchange_linked_container(
        &self,
        api: Runtime,
        ctx: &Action<'_>,
        link: crate::bridge::WiredGrid,
        source: ContainerSource<'_>,
        shown: Option<&Record>,
        gesture: FluidClick,
    ) -> Option<bool> {
        if !matches!(source.payment, ContainerPayment::Container)
            || Stack::parse(source.observed())?.count != 1
        {
            return None;
        }
        let movement = source.movement(shown, gesture)?;
        let (plain, transfer) = if movement.plain_bucket() {
            (
                Some(containers::require_linked_catalogue_bucket_provider().ok()?),
                None,
            )
        } else {
            movement.provider?;
            (
                None,
                Some(containers::require_linked_catalogue_fluid_container().ok()?),
            )
        };
        let payer = match source.physical {
            Some((slot, item))
                if ctx.quick_move && source.cursor.is_empty() && movement.into_grid =>
            {
                LinkedFluidContainer::MainSlot(u8::try_from(slot).ok()?, item)
            }
            None if !ctx.quick_move => LinkedFluidContainer::Cursor,
            _ => return None,
        };
        let live = containers::require_linked_catalogue_fluid_provider().ok();
        let permission = if movement.into_grid {
            Permission::Insert
        } else {
            Permission::Extract
        };
        let paid = crate::bridge::with_wired_grid(
            api,
            ctx.world,
            self.site,
            Some(link),
            |remote, net, link| {
                if !security_manager::allowed(
                    api,
                    remote,
                    net.controller,
                    &ctx.player,
                    Permission::Open,
                ) || !security_manager::allowed(
                    api,
                    remote,
                    net.controller,
                    &ctx.player,
                    permission,
                ) {
                    return None;
                }
                if (gesture == FluidClick::Right || gesture.deposit_only())
                    && let Some(shown) = shown
                    && !aggregate_linked_catalogue(api, remote, net)?
                        .iter()
                        .any(|current| current == shown)
                {
                    return None;
                }
                let targets =
                    BucketTargets::linked_catalogue(api, remote, net, movement.into_grid, live)?;
                if plain.is_some() && targets.external.is_empty() {
                    return Some(None);
                }
                let (
                    amount,
                    _,
                    LinkedBankQuote {
                        mut cells,
                        tank: grouped,
                    },
                ) = movement.prepare(|offered| {
                    targets.prepare_linked(remote, live, &movement, offered, ctx.player.name())
                })?;
                if plain.is_some() && grouped.is_none() {
                    return Some(None);
                }
                let group = grouped.map(|group| {
                    cells.push(group.station);
                    (group.endpoint, group.before, group.amount)
                });
                let cells = fence_linked_cells(remote, link, cells)?;
                let participants = cells
                    .iter()
                    .map(|cell| Participant {
                        position: cell.site,
                        expected: &cell.before,
                        replacement: &cell.replacement,
                    })
                    .collect::<Vec<_>>();
                let view = CatalogueView {
                    player: &ctx.player,
                    menu: (api.matrix_kind, ctx.inventory),
                    cursor: source.cursor,
                };
                let settled = if let Some((endpoint, before, paid)) = &group {
                    let provider = LinkedFluidProvider {
                        target: (endpoint.pos, endpoint.face, before),
                        fluid: &movement.fluid,
                        amount: *paid,
                        insert: movement.into_grid,
                    };
                    if let Some(plain) = plain {
                        plain.exchange(remote, view, &participants, provider, payer)
                    } else {
                        live?.exchange(remote, view, &participants, provider, amount, payer)
                    }
                } else {
                    transfer?.exchange(
                        remote,
                        view,
                        &participants,
                        &movement.fluid,
                        amount,
                        !movement.into_grid,
                        payer,
                    )
                };
                settled.then_some(Some(amount))
            },
        )?;
        let Some(amount) = paid else {
            return Some(false);
        };
        ctx.player.action_bar(&if movement.into_grid {
            format!("Stored {amount} mB in fluid storage")
        } else {
            format!("Extracted {amount} mB from fluid storage")
        });
        let _ = catalogue::redraw_fluid(api, ctx.world, &ctx.player, ctx.inventory);
        Some(true)
    }

    pub(super) fn container_click(
        &self,
        api: Runtime,
        ctx: &Action<'_>,
        record: Option<&Record>,
        source: ContainerSource<'_>,
        gesture: FluidClick,
    ) {
        let Some(movement) = source.movement(record, gesture) else {
            return;
        };
        let permission = if movement.into_grid {
            Permission::Insert
        } else {
            Permission::Extract
        };
        if !security_manager::allowed(api, ctx.world, self.site, &ctx.player, permission) {
            return;
        }
        let result = ctx.player.with_entity_context(|_, entity| {
            self.exchange_container(api, ctx, entity, source, &movement)
        });
        if let Some(Some(amount)) = result {
            ctx.player.action_bar(&if movement.into_grid {
                format!("Stored {amount} mB in fluid storage")
            } else {
                format!("Extracted {amount} mB from fluid storage")
            });
            let _ = catalogue::redraw_fluid(api, ctx.world, &ctx.player, ctx.inventory);
        }
    }

    fn exchange_container(
        &self,
        api: Runtime,
        ctx: &Action<'_>,
        entity: Entity<'_>,
        source: ContainerSource<'_>,
        movement: &ContainerMove,
    ) -> Option<u32> {
        let world = ctx.world;
        let charge = self.opened.charge(
            &ctx.player,
            world.dimension_id()?,
            self.site,
            if movement.into_grid {
                crate::wireless_energy::Cost::Insert
            } else {
                crate::wireless_energy::Cost::Extract
            },
        );
        if self.opened.wireless() && charge.is_none() {
            return None;
        }
        let net = crate::graph(api, world, self.site).ok()?;
        let targets = BucketTargets::network(api, world, &net, movement.into_grid)?;
        let (amount, replacement, cells) = movement.prepare(|amount| {
            if movement.into_grid {
                let quote = targets.prepare_processing_return(
                    world,
                    &net,
                    &movement.resource,
                    amount,
                    ctx.player.name(),
                    false,
                )?;
                Some((quote.accepted, quote.cells))
            } else {
                let quote = targets.prepare_amount(
                    world,
                    &movement.resource,
                    amount,
                    false,
                    Some(ctx.player.name()),
                )?;
                Some((quote.accepted, quote.cells))
            }
        })?;
        let cells: Vec<_> = cells
            .iter()
            .map(|cell| Participant {
                position: cell.site,
                expected: &cell.before,
                replacement: &cell.replacement,
            })
            .collect();
        settle_container_menu(
            api,
            ctx,
            entity,
            source,
            &replacement,
            &cells,
            charge.as_ref(),
        )?;
        Some(amount)
    }
}
