use super::{
    Action, BACK, BUCKET, BucketQuote, BucketTargets, CarriedBucket, ContainerMove, ContainerSource,
    EXTRACT, FluidClick, Grid, Layout, NetworkBucketPayment, Page, Participant, Permission,
    PhysicalBucketProvider, PhysicalMeasure, Player, Record, RegisteredBucketPayer, Resource,
    Runtime, Sort, Stack, World,
    aggregate_linked_catalogue, aggregate_network, blocks, bucket_item, carried_bucket_slots,
    catalogue, charged_bucket, charged_receiver_available, combined_banks, containers, from_bucket,
    grid_preferences, linked_bucket_cells, linked_network_bucket_cells, pattern_fluid_outputs,
    pattern_fluids, player_transactions, prepare_records, security_manager, settle_container_menu,
    storage_policy, transfer,
};

impl Grid {
    pub fn valid(
        &self,
        api: Runtime,
        world: World<'_>,
        player: &Player<'_>,
        dimension: &str,
    ) -> bool {
        (if self.opened.wireless() {
            crate::wireless_access(api, world, player, self.site, self.opened)
                && (self.opened.valid(player, dimension, self.site)
                    || self.depleted(player, dimension))
        } else {
            crate::within_reach(player, dimension, self.site)
        }) && world.entity_snapshot(self.site).is_some_and(|snapshot| {
            snapshot.incarnation == self.incarnation
                && blocks::same_view_state(api.content, self.state, snapshot.state)
        }) && security_manager::allowed(api, world, self.site, player, Permission::Open)
            && self.wired.is_none_or(|bound| {
                crate::with_grid_network(api, world, self.site, Some(bound), |source, net| {
                    security_manager::allowed(api, source, net.controller, player, Permission::Open)
                        .then_some(())
                })
                .is_some()
            })
    }

    pub fn draw(
        &mut self,
        api: Runtime,
        world: World<'_>,
        player: &Player<'_>,
        page: &mut Page,
    ) -> Option<Layout> {
        if self.depleted(player, world.dimension_id()?) {
            let (empty, mut layout) = page.select(Vec::new(), EXTRACT);
            self.records = empty;
            self.preview_rows = 0;
            layout.title = self.opened.label().to_owned();
            return Some(layout);
        }
        let preferences = grid_preferences::get(world, player);
        let (mut records, history, craftable) =
            crate::with_grid_network(api, world, self.site, self.wired, |source, net| {
                let mut history = Vec::new();
                if preferences.sort == Sort::LastModified {
                    for target in storage_policy::targets(api, source, net, true)? {
                        history.extend(target.fluid_tracked(source)?);
                    }
                }
                if let Some(link) = self.wired.filter(|link| link.wireless()) {
                    // Ordinary paid roots may show their owned bucket outputs
                    // without dispatching a foreign provider or warming a cache.
                    let records = charged_bucket::records(api, world, source, net, link)?;
                    let craftable = if charged_receiver_available(self.opened, Some(link)) {
                        link.ordinary_wireless_orders(api, world, source, net)
                            .map(|orders| {
                                pattern_fluid_outputs(crate::patterns_admitted(
                                    api, source, &orders, false,
                                ))
                                .into_iter()
                                .filter(Resource::plain_bucket_fluid)
                                .collect()
                            })
                            .unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    return Some((records, history, craftable));
                }
                if self.wired.is_none() || containers::require_linked_registered_bucket().is_ok() {
                    crate::fluid_processing::warm(api, source, net);
                }
                if self.wired.is_some() {
                    let mut records = aggregate_linked_catalogue(api, source, net)?;
                    if combined_banks::supported()
                        && let Some(link) = self.wired
                        && let Some(banks) =
                            combined_banks::Banks::of(api, world, source, net, link, false)
                    {
                        banks.records(&mut records)?;
                    }
                    Some((records, history, pattern_fluids(api, source, net)))
                } else {
                    Some((
                        aggregate_network(api, source, net)?,
                        history,
                        pattern_fluids(api, source, net),
                    ))
                }
            })?;
        for resource in &craftable {
            if !records.iter().any(|r| &r.resource == resource) {
                records.push(Record {
                    resource: resource.clone(),
                    amount: 0,
                });
            }
        }
        prepare_records(
            api,
            &mut records,
            preferences,
            &history,
            &page.query,
            &craftable,
        );
        let (shown, mut layout) = page.select(records, EXTRACT);
        self.preview_rows = shown.iter().enumerate().fold(0, |mask, (n, record)| {
            if craftable.contains(&record.resource) {
                mask | (1 << n)
            } else {
                mask
            }
        });
        self.records = shown;
        for (i, record) in self.records.iter().enumerate() {
            layout.slots[i] = record.icon();
        }
        layout.title = page.title("Fluid storage");
        layout.button(49, BACK, "minecraft:chest", "Back to items");
        grid_preferences::buttons(
            preferences,
            &mut layout.slots,
            &mut layout.controls,
            [50, 51, 52],
        );
        Some(layout)
    }

    /// The exact physical payer remains in the viewer's open Fluid Grid. Only
    /// the powered Controller's owned digital cells are offered to the host.
    pub(super) fn deposit_linked_bucket(
        &self,
        api: Runtime,
        ctx: &Action<'_>,
        link: crate::bridge::WiredGrid,
        carried: ContainerSource<'_>,
    ) -> Option<()> {
        use moddedmc_api::containers::{self, CatalogueView, LinkedBucketPayer};
        let item = Stack::parse(carried.observed())?;
        let fluid = from_bucket(&item)?;
        if !matches!(fluid.id.as_str(), "minecraft:water" | "minecraft:lava") {
            return None;
        }
        let payer = match carried.physical {
            Some((slot, stack)) if ctx.quick_move && carried.cursor.is_empty() => {
                LinkedBucketPayer::MainSlot(u8::try_from(slot).ok()?, stack)
            }
            None if !ctx.quick_move => LinkedBucketPayer::Cursor,
            _ => return None,
        };
        let settlement = containers::require_linked_carried_catalogue_deposit().ok()?;
        crate::bridge::with_wired_grid(
            api,
            ctx.world,
            self.site,
            Some(link),
            |destination, net, link| {
                if !security_manager::allowed(
                    api,
                    destination,
                    net.controller,
                    &ctx.player,
                    Permission::Open,
                ) || !security_manager::allowed(
                    api,
                    destination,
                    net.controller,
                    &ctx.player,
                    Permission::Insert,
                ) {
                    return None;
                }
                let cells = linked_bucket_cells(
                    api,
                    destination,
                    net,
                    link,
                    &fluid,
                    true,
                    ctx.player.name(),
                )?;
                let participants = cells
                    .iter()
                    .map(|cell| Participant {
                        position: cell.site,
                        expected: &cell.before,
                        replacement: &cell.replacement,
                    })
                    .collect::<Vec<_>>();
                settlement
                    .deposit(
                        destination,
                        CatalogueView {
                            player: &ctx.player,
                            menu: (api.matrix_kind, ctx.inventory),
                            cursor: carried.cursor,
                        },
                        &participants,
                        &fluid.id,
                        payer,
                    )
                    .then_some(())
            },
        )?;
        ctx.player.action_bar("Stored 1000 mB in fluid storage");
        let _ = catalogue::redraw_fluid(api, ctx.world, &ctx.player, ctx.inventory);
        Some(())
    }

    fn withdraw_linked_bucket(
        &self,
        api: Runtime,
        ctx: &Action<'_>,
        link: crate::bridge::WiredGrid,
        displayed: &Record,
        gesture: FluidClick,
    ) -> Option<()> {
        use moddedmc_api::containers::{
            self, ItemSnapshotCell, LinkedCarriedCatalogueBucket, LinkedNetworkCatalogueBucket,
            LinkedRegisteredBucket, LinkedRegisteredBucketPayment,
        };

        enum Payer {
            Carried(LinkedCarriedCatalogueBucket),
            Network {
                digital: LinkedNetworkCatalogueBucket,
                registered: Option<LinkedRegisteredBucket>,
            },
        }

        let cursor = api
            .cursor
            .get(&ctx.player, api.matrix_kind, ctx.inventory)?;
        if gesture.deposit_only()
            || !cursor.is_empty()
            || !displayed.resource.components.is_empty()
            || !matches!(
                displayed.resource.id.as_str(),
                "minecraft:water" | "minecraft:lava"
            )
        {
            return None;
        }
        // One genuine result can be settled only once. Choose from the actual
        // inventory before either ABI consumes the typed click; both Host
        // paths recheck the chosen payer under the saved player fence.
        let has_carried = ctx
            .player
            .with_entity_context(|_, entity| CarriedBucket::find(entity).is_some())?;
        let payer = if has_carried {
            Payer::Carried(containers::require_linked_carried_catalogue_bucket().ok()?)
        } else {
            Payer::Network {
                digital: containers::require_linked_network_catalogue_bucket().ok()?,
                registered: (!link.wireless())
                    .then(|| containers::require_linked_registered_bucket().ok())
                    .flatten(),
            }
        };
        let paid = crate::bridge::with_wired_grid(
            api,
            ctx.world,
            self.site,
            Some(link),
            |source, net, link| {
                if !security_manager::allowed(
                    api,
                    source,
                    net.controller,
                    &ctx.player,
                    Permission::Open,
                ) || !security_manager::allowed(
                    api,
                    source,
                    net.controller,
                    &ctx.player,
                    Permission::Extract,
                ) {
                    return None;
                }
                if gesture == FluidClick::Right {
                    let current = aggregate_linked_catalogue(api, source, net)?;
                    if u64::from(gesture.available(displayed.amount)) < BUCKET
                        || !current.iter().any(|record| record == displayed)
                    {
                        return None;
                    }
                }
                let actor = ctx.player.name();
                // The old empty-cursor routes can only settle digital stock. Do
                // not leapfrog a selected registered side to pay those instead.
                if let Ok(live) = containers::require_linked_catalogue_fluid_provider()
                    && containers::require_linked_catalogue_bucket_provider().is_ok()
                {
                    let targets =
                        BucketTargets::linked_catalogue(api, source, net, false, Some(live))?;
                    if !targets.external.is_empty() {
                        let movement = ContainerMove::inspect(
                            &Stack::of("minecraft:bucket")?.raw,
                            Some(displayed),
                            gesture,
                        )?;
                        let (_, _, quote) = movement.prepare(|amount| {
                            targets.prepare_linked(source, Some(live), &movement, amount, actor)
                        })?;
                        if quote.tank.is_some() {
                            ctx.player.action_bar(
                                "Hold one empty bucket on the cursor to draw from this Tank",
                            );
                            return None;
                        }
                    }
                }
                let (paid, registered_payer) = match payer {
                    Payer::Carried(_) => (
                        linked_bucket_cells(
                            api,
                            source,
                            net,
                            link,
                            &displayed.resource,
                            false,
                            actor,
                        )?,
                        None,
                    ),
                    Payer::Network { registered, .. } => linked_network_bucket_cells(
                        api,
                        source,
                        net,
                        link,
                        &displayed.resource,
                        actor,
                        registered.is_some(),
                    )?,
                };
                let participants = paid
                    .iter()
                    .map(|cell| Participant {
                        position: cell.site,
                        expected: &cell.before,
                        replacement: &cell.replacement,
                    })
                    .collect::<Vec<_>>();
                let view = containers::CatalogueView {
                    player: &ctx.player,
                    menu: (api.matrix_kind, ctx.inventory),
                    cursor: &cursor,
                };
                let fluid = displayed.resource.id.as_str();
                match payer {
                    Payer::Carried(settlement) => {
                        settlement.fill(source, view, &participants, fluid, ctx.quick_move)
                    }
                    Payer::Network {
                        digital,
                        registered,
                    } => match registered_payer {
                        None => digital.fill(source, view, &participants, fluid, ctx.quick_move),
                        Some(payer) => {
                            let local = crate::bridge::route_witnesses(
                                ctx.world,
                                [self.site, link.receiver_guard()],
                            )?;
                            registered?.fill(
                                source,
                                view,
                                LinkedRegisteredBucketPayment {
                                    local_guards: &crate::bridge::route_participants(&local),
                                    remote_cells: &participants,
                                    provider: ItemSnapshotCell {
                                        world: source,
                                        position: payer.endpoint.pos,
                                        face: payer.endpoint.face,
                                        before: &payer.before,
                                    },
                                    slot: payer.slot,
                                    fluid,
                                    quick_move: ctx.quick_move,
                                },
                            )
                        }
                    },
                }
                .then_some(())
            },
        );
        paid?;
        ctx.player
            .action_bar("Extracted 1000 mB from fluid storage");
        let _ = catalogue::redraw_fluid(api, ctx.world, &ctx.player, ctx.inventory);
        Some(())
    }

    fn withdraw_network_bucket(
        &self,
        api: Runtime,
        ctx: &Action<'_>,
        resource: &Resource,
        charge: Option<&crate::wireless_energy::Charge>,
        gesture: FluidClick,
    ) -> Option<()> {
        let world = ctx.world;
        let empty = Stack::of("minecraft:bucket")?;
        let filled = Stack::of(&bucket_item(resource)?)?;
        let committed =
            ctx.player.with_entity_context(|_, entity| {
                let snapshot = player_transactions::require_archive_transfers()
                    .ok()?
                    .snapshot(entity)?;
                if !snapshot.cursor.is_empty()
                    || carried_bucket_slots().any(|slot| {
                        snapshot
                            .slots
                            .get(slot)
                            .and_then(|raw| Stack::parse(raw))
                            .is_some_and(|stack| stack.same_item(&empty))
                    })
                {
                    // The released order prefers a container on the cursor, then
                    // a plain carried bucket, even if its result doesn't fit.
                    return None;
                }
                let destination =
                    if ctx.quick_move {
                        Some(snapshot.slots[..36].iter().enumerate().find_map(
                            |(slot, bytes)| {
                                (bytes.is_empty()
                                    && !charge.is_some_and(|pay| pay.slot as usize == slot))
                                .then_some((slot, bytes.as_slice()))
                            },
                        )?)
                    } else {
                        None
                    };
                let net = crate::graph(api, world, self.site).ok()?;
                let targets = BucketTargets::network(api, world, &net, false)?;
                let actor = ctx.player.name();
                let BucketQuote {
                    mut cells,
                    physical,
                    ..
                } = targets
                    .prepare_amount(world, resource, BUCKET as u32, false, Some(actor))
                    .filter(|quote| u64::from(quote.accepted) == BUCKET)?;
                let native = moddedmc_api::containers::require_catalogue_bucket().ok();
                let typed = catalogue::typed_fluids(ctx.inventory);
                // A legacy initial opening is never converted into a typed
                // session. This is only the previously blocked owned typed
                // view after its live graph gains one ordinary foreign item
                // contact. Only a selected exact registered plain slot can
                // pay; an empty, unsupported or stale quote refuses here.
                let local_registered = if typed && transfer::has_unplanned_external(world, &net) {
                    if gesture != FluidClick::Entire
                        || ctx.quick_move
                        || self.opened.wireless()
                        || charge.is_some()
                        || resource.id != "minecraft:water"
                        || !resource.components.is_empty()
                        || !matches!(physical, PhysicalMeasure::None)
                        || cells.len() != 1
                        || cells[0].before.nbt == cells[0].replacement
                        || net.external.len() != 1
                    {
                        return None;
                    }
                    let service = containers::require_local_registered_catalogue_water().ok()?;
                    let [(endpoint, policy)] = targets.external.as_slice() else {
                        return None;
                    };
                    if policy.redstone != storage_policy::Redstone::Ignore
                        || endpoint.pos == cells[0].site
                        || !policy.permits_item(&empty, false)
                        || !api.containers.has_handler(world, endpoint.pos, endpoint.face)
                    {
                        return None;
                    }
                    let before = world.entity_snapshot(endpoint.pos)?;
                    match crate::fluid_processing::monitor_bucket_quote(
                        world, *endpoint, before, &empty,
                    )? {
                        crate::fluid_processing::LinkedBucketQuote::Slot { before, slot } => {
                            Some((
                                service,
                                RegisteredBucketPayer {
                                    endpoint: *endpoint,
                                    before,
                                    slot,
                                },
                            ))
                        }
                        // No exact foreign-empty fence exists in the owned
                        // settlement. The old pure-owned view still pays
                        // normally after this foreign contact is removed.
                        crate::fluid_processing::LinkedBucketQuote::Empty => return None,
                    }
                } else {
                    None
                };
                let payment = targets.pay_empty_bucket(
                    api,
                    world,
                    &empty,
                    actor,
                    &mut cells,
                    // Legacy keeps its original provider-planned foreign cell
                    // route. The dynamic typed view may use only the exact
                    // gated registered payment; the original pure-owned
                    // typed view has its unchanged owned-only route.
                    if local_registered.is_some() {
                        PhysicalBucketProvider::LocalCatalogueRegistered
                    } else if native.is_some() && !typed {
                        PhysicalBucketProvider::LegacyCatalogue
                    } else {
                        PhysicalBucketProvider::None
                    },
                )?;
                if local_registered.is_some()
                    && !matches!(&payment, NetworkBucketPayment::Registered(_))
                {
                    return None;
                }
                let participants = cells
                    .iter()
                    .map(|cell| Participant {
                        position: cell.site,
                        expected: &cell.before,
                        replacement: &cell.replacement,
                    })
                    .collect::<Vec<_>>();
                if let NetworkBucketPayment::Registered(payer) = &payment {
                    let (service, expected) = local_registered?;
                    if payer.endpoint.pos != expected.endpoint.pos
                        || payer.endpoint.face != expected.endpoint.face
                        || payer.before.state != expected.before.state
                        || payer.before.incarnation != expected.before.incarnation
                        || payer.before.nbt != expected.before.nbt
                        || payer.slot != expected.slot
                    {
                        return None;
                    }
                    let shown = self
                        .records
                        .get(usize::try_from(ctx.tag.checked_sub(EXTRACT)?).ok()?)?;
                    if !aggregate_network(api, world, &net)?
                        .iter()
                        .any(|entry| entry.resource == shown.resource && entry.amount >= BUCKET)
                    {
                        return None;
                    }
                    return service
                        .fill(
                            world,
                            moddedmc_api::containers::CatalogueView {
                                player: &ctx.player,
                                menu: (api.matrix_kind, ctx.inventory),
                                cursor: &snapshot.cursor,
                            },
                            moddedmc_api::containers::LocalRegisteredCatalogueWaterPayment {
                                cells: &participants,
                                provider: moddedmc_api::containers::ItemSnapshotCell {
                                    world,
                                    position: payer.endpoint.pos,
                                    face: payer.endpoint.face,
                                    before: &payer.before,
                                },
                                slot: payer.slot,
                            },
                        )
                        .then_some(());
                }
                if let NetworkBucketPayment::Native {
                    endpoint,
                    state,
                    slot,
                    expected,
                } = payment
                {
                    let shown = self
                        .records
                        .get(usize::try_from(ctx.tag.checked_sub(EXTRACT)?).ok()?)?;
                    if !aggregate_network(api, world, &net)?
                        .iter()
                        .any(|entry| entry == shown)
                    {
                        return None;
                    }
                    return native?
                        .fill(
                            world,
                            moddedmc_api::containers::CatalogueView {
                                player: &ctx.player,
                                menu: (api.matrix_kind, ctx.inventory),
                                cursor: &snapshot.cursor,
                            },
                            moddedmc_api::containers::CatalogueBucket {
                                source: moddedmc_api::containers::LinkedItemEnd::Native {
                                    position: endpoint.pos,
                                    state,
                                    slot,
                                    face: endpoint.face,
                                    expected: &expected,
                                },
                                cells: &participants,
                                fluid: &resource.id,
                                quick: ctx.quick_move,
                                device: charge.map(crate::player_storage::device),
                            },
                        )
                        .then_some(());
                }
                settle_container_menu(
                    api,
                    ctx,
                    entity,
                    ContainerSource::network_result(&snapshot.cursor, destination)?,
                    &filled.raw,
                    &participants,
                    charge,
                )
            })?;
        committed?;
        ctx.player
            .action_bar("Extracted 1000 mB from fluid storage");
        // The live cursor now owns the fill; reopening would return it.
        let _ = catalogue::redraw_fluid(api, world, &ctx.player, ctx.inventory);
        Some(())
    }

    pub fn action(&self, api: Runtime, ctx: &Action<'_>, page: &Page, dimension: &str) {
        self.action_with(api, ctx, page, dimension, FluidClick::Entire);
    }

    pub(crate) fn catalogue_action(
        &self,
        api: Runtime,
        ctx: &Action<'_>,
        page: &Page,
        dimension: &str,
        slot: usize,
        mode: FluidClick,
    ) {
        let action = Action::click(
            ctx.player,
            ctx.world,
            ctx.inventory,
            EXTRACT + slot as u64,
            ctx.quick_move,
        );
        self.action_with(api, &action, page, dimension, mode);
    }

    pub(crate) fn preview_row(&self, api: Runtime, ctx: &Action<'_>, slot: usize) {
        if slot < catalogue::CAPACITY
            && self.preview_rows & (1 << slot) != 0
            && let Some(record) = self.records.get(slot)
        {
            self.preview_fluid(api, ctx, record);
        }
    }

    fn preview_fluid(&self, api: Runtime, ctx: &Action<'_>, shown: &Record) {
        let allowed = crate::request::with_owner(
            api,
            ctx.world,
            self.site,
            &ctx.player,
            self.wired,
            self.opened,
            |source, owner, admitted| {
                let net = if let Some(orders) = admitted {
                    orders.net.clone()
                } else {
                    crate::graph(api, source, owner).ok()?
                };
                let current = if let Some(link) = self.wired.filter(|link| link.wireless()) {
                    charged_bucket::records(api, ctx.world, source, &net, link)?
                } else if self.wired.is_some() {
                    aggregate_linked_catalogue(api, source, &net)?
                } else {
                    aggregate_network(api, source, &net)?
                };
                let craftable = if let Some(orders) = admitted {
                    pattern_fluid_outputs(crate::patterns_admitted(api, source, orders, false))
                } else {
                    pattern_fluids(api, source, &net)
                };
                (craftable.contains(&shown.resource)
                    && current
                        .iter()
                        .find(|r| r.resource == shown.resource)
                        .map_or(0, |r| r.amount)
                        == shown.amount)
                    .then_some(())
            },
        );
        if allowed.is_none() {
            return;
        }
        let _ = crate::show_view_scoped(
            &ctx.player,
            ctx.world,
            self.site,
            0,
            self.opened,
            crate::ViewMode::Request(
                crate::autocrafting::Resource::Fluid(shown.resource.clone()),
                BUCKET,
            ),
            self.wired,
        );
    }

    fn action_with(
        &self,
        api: Runtime,
        ctx: &Action<'_>,
        page: &Page,
        dimension: &str,
        gesture: FluidClick,
    ) {
        if ctx.tag == BACK {
            crate::show_view_scoped(
                &ctx.player,
                ctx.world,
                self.site,
                0,
                self.opened,
                crate::ViewMode::GridSearch(&page.query),
                self.wired,
            );
            return;
        }
        let Some(index) = ctx.tag.checked_sub(EXTRACT).map(|index| index as usize) else {
            return;
        };
        let record = self.records.get(index);
        if index < catalogue::CAPACITY
            && !ctx.quick_move
            && let Some(shown) = record
            && shown.amount == 0
            && api
                .cursor
                .get(&ctx.player, api.matrix_kind, ctx.inventory)
                .is_some_and(|s| s.is_empty())
        {
            self.preview_fluid(api, ctx, shown);
            return;
        }
        if let Some(link) = self.wired {
            if index >= catalogue::CAPACITY {
                return;
            }
            let Some(cursor) = api.cursor.get(&ctx.player, api.matrix_kind, ctx.inventory) else {
                return;
            };
            if link.wireless() {
                charged_bucket::action(self, api, ctx, record, &cursor, gesture);
                return;
            }
            if cursor.is_empty() {
                if let Some(record) = record
                    && !combined_banks::withdraw(self, api, ctx, link, record, gesture)
                {
                    let _ = self.withdraw_linked_bucket(api, ctx, link, record, gesture);
                }
            } else if !ctx.quick_move {
                let source = ContainerSource::cursor_container(&cursor);
                self.linked_carried(api, ctx, link, source, record, gesture);
            }
            return;
        }
        if gesture.deposit_only() && record.is_none() {
            return;
        }
        if (gesture == FluidClick::Right || gesture.deposit_only())
            && let Some(shown) = record
        {
            let Some(live) = crate::graph(api, ctx.world, self.site)
                .ok()
                .and_then(|g| aggregate_network(api, ctx.world, &g))
            else {
                return;
            };
            if !live
                .iter()
                .any(|entry| entry.resource == shown.resource && entry.amount == shown.amount)
            {
                return;
            }
        }
        if index < catalogue::CAPACITY {
            let Some(cursor) = api.cursor.get(&ctx.player, api.matrix_kind, ctx.inventory) else {
                return;
            };
            if cursor.is_empty() && gesture.deposit_only() {
                return;
            }
            if !cursor.is_empty() {
                // Fabric tries the actual cursor first, even for Shift extraction.
                // Shift routes the result only when it uses a carried container.
                self.container_click(
                    api,
                    ctx,
                    record,
                    ContainerSource::cursor_container(&cursor),
                    gesture,
                );
                return;
            }
        }
        let Some(record) = record else { return };
        // Ordinary result slots identify the resource, not a fixed amount:
        // a network can grow from 999 to 1000 mB without reopening this view.
        // Only a typed half extraction needs the authenticated displayed amount.
        if gesture == FluidClick::Right && u64::from(gesture.available(record.amount)) < BUCKET {
            return;
        }
        if !security_manager::allowed(api, ctx.world, self.site, &ctx.player, Permission::Extract) {
            ctx.player.action_bar("No permission to extract resources");
            return;
        }
        // A carried bucket is the same paid gesture in the typed and legacy
        // result views. Only Shift changes the destination to inventory.
        let Some(carried) = ctx
            .player
            .with_entity_context(|_, entity| CarriedBucket::find(entity))
        else {
            return;
        };
        if let Some(bucket) = carried {
            self.container_click(
                api,
                ctx,
                Some(record),
                bucket.for_gesture(ctx.quick_move),
                gesture,
            );
            return;
        }
        let charge = self.opened.charge(
            &ctx.player,
            dimension,
            self.site,
            crate::wireless_energy::Cost::Extract,
        );
        if self.opened.wireless() && charge.is_none() {
            return;
        }
        if self
            .withdraw_network_bucket(api, ctx, &record.resource, charge.as_ref(), gesture)
            .is_none()
        {
            ctx.player
                .action_bar("A whole bucket and an available inventory slot are required");
        }
    }
}
