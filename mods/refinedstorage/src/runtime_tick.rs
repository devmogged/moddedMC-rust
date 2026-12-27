//! Detector callbacks and ordered world automation ticks.
use super::*;

/// A Receiver-side Detector starts from its paid Controller and follows
/// every admitted leaf, not only the connection which supplies the Detector.
fn receiver_detector_amount(
    api: Runtime,
    local: World<'_>,
    site: Pos,
    config: &detector::Detector,
) -> Option<u64> {
    bridge::with_receiver_device(
        api,
        local,
        site,
        Role::Detector,
        None,
        |source, root, link| {
            // External fluid providers have no universally available pure
            // remote view. Do not treat one attached to the Receiver as empty.
            if config.fluid.is_some() && !link.receiver_external(api, local, false)?.is_empty() {
                return None;
            }
            config.rooted_amount(api, source, root)
        },
    )
}

fn root_detector_amount(
    api: Runtime,
    world: World<'_>,
    (net, linked): (&Network, &[bridge::OutboundTarget]),
    config: &detector::Detector,
) -> Option<u64> {
    let amount = if let Some(resource) = &config.fluid {
        fluid_storage::network_amount(api, world, net, resource, config.fuzzy)?
    } else {
        network_amount(api, world, net, config.filter.as_ref()?, config.fuzzy)?
    };
    linked.iter().try_fold(amount, |total, target| {
        let amount = target
            .link
            .observe(|remote| config.stored_in(remote, &target.target))??;
        Some(total.saturating_add(amount))
    })
}

/// A Detector is off without a powered reachable network.
fn refresh_detector(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    state: u32,
    root: Option<(&Network, &[bridge::OutboundTarget])>,
) {
    let Some((definition, face)) = blocks::kind(api.content, state) else {
        return;
    };
    let powered = detector::load(world, site).is_some_and(|config| {
        let variants = (config.fluid.is_some() && config.fuzzy)
            .then(|| moddedmc_api::fluid_world::require_stock_variants().ok())
            .flatten();
        let amount = if config.fluid.is_some()
            && (!config.fuzzy || variants.is_some())
            && let Ok(view) = moddedmc_api::fluid_world::require_stock_view()
        {
            if let Some((root, _)) = root {
                config.rooted_fluid_amount(api, world, world, root, view, variants)
            } else {
                bridge::with_receiver_device(
                    api,
                    world,
                    site,
                    Role::Detector,
                    None,
                    |source, root, _| {
                        config.rooted_fluid_amount(api, world, source, root, view, variants)
                    },
                )
            }
        } else if let Some(root) = root {
            root_detector_amount(api, world, root, &config)
        } else {
            receiver_detector_amount(api, world, site, &config)
        };
        amount.is_some_and(|stored| config.activated(stored))
    });
    if powered != blocks::powered(api.content, state)
        && let Some(next) = blocks::state(api.content, &definition, face, powered)
    {
        world.compare_state(site, state, next);
    }
}

/// `DetectorBlock.getSignal`: 15 on every side while powered, no direct signal.
pub(super) fn redstone_signal(query: &interaction::RedstoneQuery<'_>) -> u8 {
    let powered = RUNTIME.get().is_some_and(|api| {
        blocks::kind(api.content, query.state)
            .is_some_and(|(definition, _)| definition.role == Role::Detector)
            && blocks::powered(api.content, query.state)
    });
    if powered && !query.direct { 15 } else { 0 }
}

pub(super) fn redstone_connects(state: u32, _direction: u8) -> bool {
    RUNTIME.get().is_some_and(|api| {
        blocks::node(api.content, state).is_some_and(|node| node.role == Role::Detector)
    })
}

pub(super) fn tick(world: World<'_>, now: u64, events: &[ContentEvent]) {
    let Some(api) = RUNTIME.get().copied() else {
        return;
    };
    disk::oversized_block::tick(api, world, now);
    constructor::drop_output::tick(world, now);
    storage_monitor::tick_attacks(api, world, now);
    fluid_processing::observe_requested(api, world, events);
    pattern_station::tick(api, world);
    portable_grid::tick(api, world, now, events);
    grid_search::catalogue::tick_placed(api, world, now);
    grid_search::deferred::tick(api, world, now);
    monitor_visual::tick(api, world, now, events);
    let has_monitor = now.is_multiple_of(10) && HAS_MONITOR_SESSIONS.load(Ordering::Acquire);
    if events.is_empty()
        && !matrix_menu::has_pending()
        && !has_monitor
        && !HAS_PORTS.load(Ordering::Acquire)
        && !energy::has_controllers()
    {
        return;
    }
    let Some(dim) = world.dimension_id() else {
        return;
    };
    if !events.is_empty() {
        if api.local_provider_ticks {
            provider_clock::observe(api, dim, events);
        }
        bridge::index(api, dim, events);
        constructor::observe_events(api, dim, events);
        export_status::observe_events(api, dim, events);
    }
    tick_work(api, world, dim, now, events);
    energy::tick(api, world, dim, now, events);
}

fn transfer_seed(now: u64, site: Pos) -> u64 {
    now ^ (site.x as u64).rotate_left(17) ^ (site.z as u64).rotate_left(39) ^ site.y as u64
}

fn save_export_schedule(world: World<'_>, site: Pos, before: usize, policy: &transfer::Port) {
    if before != policy.index {
        transfer::update(world, site, true, |current| {
            if current.scheduling != policy.scheduling || current.index != before {
                return false;
            }
            current.index = policy.index;
            true
        });
    }
}

fn work_receiver_port(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    (role, face): (Role, u8),
    policy: &mut transfer::Port,
    now: u64,
) {
    let Some(attached) = transfer::endpoint(site, face) else {
        return;
    };
    let insert = role == Role::Importer;
    let prior = policy.index;
    let mut results = [None; transfer::FILTER_SLOTS];
    let done = bridge::with_receiver_device(api, world, site, role, None, |source, net, link| {
        let targets = storage_policy::targets(api, source, net, insert)?;
        let nearby = link.receiver_targets(api)?;
        let fluids = mixed_fluid::LinkedBanks {
            world: source,
            network: net,
            digital: &targets,
            nearby: &nearby,
            local: [site, link.receiver_guard()],
            remote: link.source_guards(),
        };
        let link = bridge::MachineLink::Upstream {
            device: site,
            role,
            link,
        };
        let mut providers = targets
            .iter()
            .filter(|target| !target.is_interface())
            .map(|target| transfer::MachineProvider {
                provider: transfer::Provider::Digital(target),
                link: Some(link),
            })
            .chain(nearby.iter().map(|target| transfer::MachineProvider {
                provider: transfer::Provider::Digital(&target.target),
                link: None,
            }))
            .collect::<Vec<_>>();
        providers.sort_by_key(|source| source.provider.order(insert));
        let mut io = transfer::Live {
            containers: api.containers,
            transactions: api.transfers,
            world,
        };
        if insert {
            if mixed_import::import(api, &mut io, attached, &providers, policy).is_none() {
                fluids.import(api, world, attached, policy);
            }
        } else {
            // The adjacent inventory or vessel belongs to the receiver's
            // world; only the actual linked digital banks are remote.
            let policy_fuzzy = policy.fuzzy;
            mixed_export::export(
                api,
                &mut io,
                &providers,
                attached,
                policy,
                transfer_seed(now, site),
                |policy, filter| fluids.export(api, world, attached, policy, filter),
                |filter, amount| {
                    // The complete receiver-side transfer already checked its local
                    // banks. Request on the paid Controller, never at a same-position
                    // block here or via an unknown foreign provider.
                    if !transfer::has_unplanned_external(source, net)
                        && network_amount(api, source, net, filter, policy_fuzzy) == Some(0)
                    {
                        export_status::Status::from_request(request::ensure(
                            api,
                            source,
                            net.controller,
                            net,
                            filter,
                            amount,
                        ))
                    } else {
                        export_status::Status::Neutral
                    }
                },
                &mut results,
            );
        }
        Some(())
    });
    if !insert && done.is_some() {
        save_export_schedule(world, site, prior, policy);
        export_status::publish(api, world, site, results);
    }
}

fn tick_work(api: Runtime, world: World<'_>, dim: &str, now: u64, events: &[ContentEvent]) {
    matrix_menu::tick(api, world, dim);
    monitor::tick(api, world, dim, now);
    if events.is_empty() && !HAS_PORTS.load(Ordering::Acquire) {
        return;
    }
    let sites = {
        let Ok(mut index) = PORTS.lock() else { return };
        let current = if let Some(existing) = index.get_mut(dim) {
            existing
        } else if events.is_empty() {
            return;
        } else {
            index.entry(dim.to_string()).or_default()
        };
        for event in events {
            current.remove(&event.position);
            if event.reason != content::UNLOADED
                && event.reason != content::MOVED_STATE_CHANGED
                && blocks::node(api.content, event.state).is_some_and(|node| {
                    (!api.local_provider_ticks || node.role != Role::Autocrafter)
                        && matches!(
                            node.role,
                            Role::Importer
                                | Role::Exporter
                                | Role::Autocrafter
                                | Role::AutocrafterManager
                                | Role::Grid
                                | Role::CraftingGrid
                                | Role::PatternGrid
                                | Role::Relay
                                | Role::Destructor
                                | Role::Constructor
                                | Role::Detector
                                | Role::DiskInterface
                                | Role::Interface
                                | Role::NetworkTransmitter
                        )
                })
            {
                current.insert(event.position, now);
            }
        }
        let mut positions: Vec<_> = current.keys().copied().collect();
        if !events.is_empty() {
            HAS_PORTS.store(
                index.values().any(|positions| !positions.is_empty()),
                Ordering::Release,
            );
        }
        if positions.is_empty() {
            return;
        }
        positions.sort_by_key(|site| (site.x, site.y, site.z));
        let start = ((now as usize).wrapping_mul(64)) % positions.len();
        positions
            .iter()
            .cycle()
            .skip(start)
            .take(positions.len().min(64))
            .copied()
            .collect::<Vec<_>>()
    };
    let Ok(_guard) = OPERATIONS.try_lock() else {
        return;
    };
    let mut states = vec![content::UNLOADED_STATE; sites.len()];
    if !world.read(&sites, &mut states) {
        return;
    }
    let mut networks = Vec::<Network>::new();
    let mut outbound = HashMap::new();
    let mut registered_outbound = HashMap::new();
    let mut registered_import_outbound = HashMap::new();
    for (site, block_state) in sites.into_iter().zip(states) {
        if block_state == content::UNLOADED_STATE {
            continue;
        }
        let state = [block_state];
        let Some((definition, face)) = blocks::kind(api.content, state[0]) else {
            continue;
        };
        if !matches!(
            definition.role,
            Role::Importer
                | Role::Exporter
                | Role::Autocrafter
                | Role::AutocrafterManager
                | Role::Grid
                | Role::CraftingGrid
                | Role::PatternGrid
                | Role::Relay
                | Role::Destructor
                | Role::Detector
                | Role::DiskInterface
                | Role::Interface
                | Role::Constructor
                | Role::NetworkTransmitter
        ) {
            continue;
        }
        if definition.role == Role::Relay {
            relay::refresh_active(api, world, site, state[0], definition.id);
            continue;
        }
        if definition.role == Role::AutocrafterManager {
            manager::refresh_active(api, world, site, state[0]);
            continue;
        }
        if definition.role == Role::Interface {
            interface::tick(api, world, site, state[0]);
            continue;
        }
        let disk_interface = if definition.role == Role::DiskInterface {
            let Some(config) = settings::load::<disk_interface::Interface>(world, site) else {
                continue;
            };
            if !config.policy.enabled(world.has_neighbor_signal(site)) {
                continue;
            }
            Some(config)
        } else {
            None
        };
        let constructor = if definition.role == Role::Constructor {
            let Some(config) = settings::load::<constructor::Constructor>(world, site) else {
                continue;
            };
            if !config.redstone.active(world.has_neighbor_signal(site)) {
                continue;
            }
            Some(config)
        } else {
            None
        };
        let breaker = if definition.role == Role::Destructor {
            let Some(config) = destructor::load(world, site) else {
                continue;
            };
            if !config.redstone.active(world.has_neighbor_signal(site)) {
                continue;
            }
            Some(config)
        } else {
            None
        };
        let policy = if matches!(
            definition.role,
            Role::Grid
                | Role::CraftingGrid
                | Role::PatternGrid
                | Role::Autocrafter
                | Role::Destructor
                | Role::Detector
                | Role::DiskInterface
                | Role::Constructor
                | Role::NetworkTransmitter
        ) {
            None
        } else {
            let Some(policy) = transfer::load(world, site, definition.role == Role::Exporter)
            else {
                continue;
            };
            if !policy.enabled(world.has_neighbor_signal(site)) {
                continue;
            }
            Some(policy)
        };
        let due = {
            let Ok(mut current) = PORTS.lock() else {
                continue;
            };
            let Some(next) = current
                .get_mut(dim)
                .and_then(|positions| positions.get_mut(&site))
            else {
                continue;
            };
            if now < *next {
                false
            } else {
                *next = now.saturating_add(match &breaker {
                    Some(config) => config.work_tick_rate(),
                    None if matches!(definition.role, Role::Autocrafter | Role::Detector) => 1,
                    None if blocks::oriented_grid(definition.role) => 10,
                    None if definition.role == Role::NetworkTransmitter => 20,
                    None => constructor.as_ref().map_or_else(
                        || {
                            disk_interface
                                .as_ref()
                                .map(|config| &config.policy)
                                .or(policy.as_ref())
                                .map_or(9, transfer::Port::work_tick_rate)
                        },
                        constructor::Constructor::work_tick_rate,
                    ),
                });
                true
            }
        };
        if !due {
            continue;
        }
        if blocks::oriented_grid(definition.role) {
            // Use the same paid/reachable network authority as opening the Grid. Reuse the
            // budgeted result for neighboring Grids/Detectors in this existing bounded cohort.
            let active = networks.iter().any(|net| net.nodes.contains_key(&site))
                || match graph(api, world, site) {
                    Ok(net) => {
                        networks.push(net);
                        true
                    }
                    Err(network::Error::MissingController)
                        if matches!(definition.role, Role::Grid | Role::CraftingGrid) =>
                    {
                        bridge::with_wired_grid(api, world, site, None, |_, _, _| Some(()))
                            .is_some()
                            || (definition.role == Role::Grid
                                && bridge::relayed::resolve(api, world, site, None).is_some())
                    }
                    Err(_) => false,
                };
            if let Some(next) =
                blocks::grid_display_state(api.content, &definition, state[0], active, false)
                && next != state[0]
            {
                world.compare_state(site, state[0], next);
            }
            continue;
        }
        if definition.role == Role::NetworkTransmitter {
            bridge::refresh(api, world, site, state[0], definition.id);
            continue;
        }
        if definition.role == Role::DiskInterface {
            if let Ok(net) = graph(api, world, site) {
                disk_interface::work(api, world, site, &net);
            }
            continue;
        }
        if definition.role == Role::Detector {
            let index = match networks
                .iter()
                .position(|net| net.nodes.contains_key(&site))
            {
                Some(index) => Some(index),
                None => graph(api, world, site).ok().map(|net| {
                    networks.push(net);
                    networks.len() - 1
                }),
            };
            let root = index.and_then(|index| {
                let net = &networks[index];
                let linked = outbound
                    .entry(net.controller)
                    .or_insert_with(|| bridge::outbound_targets(api, world, net));
                Some((net, linked.as_deref()?))
            });
            refresh_detector(api, world, site, state[0], root);
            continue;
        }
        let index = if let Some(index) = networks
            .iter()
            .position(|net| net.nodes.contains_key(&site))
        {
            index
        } else {
            let net = match graph(api, world, site) {
                Ok(net) => net,
                Err(network::Error::MissingController)
                    if matches!(definition.role, Role::Importer | Role::Exporter) =>
                {
                    if let Some(mut policy) = policy {
                        work_receiver_port(
                            api,
                            world,
                            site,
                            (definition.role, face),
                            &mut policy,
                            now,
                        );
                    }
                    continue;
                }
                Err(network::Error::MissingController) if definition.role == Role::Destructor => {
                    if let Some(config) = &breaker {
                        destructor::work_receiver(api, world, site, face, config);
                        networks.clear();
                        outbound.clear();
                    }
                    continue;
                }
                Err(network::Error::MissingController) if definition.role == Role::Constructor => {
                    if let Some(config) = constructor {
                        constructor::work_linked(api, world, site, face, config, now);
                    }
                    continue;
                }
                Err(_) => continue,
            };
            networks.push(net);
            networks.len() - 1
        };
        let net = &networks[index];
        if definition.role == Role::Autocrafter {
            if let Some(state) = autocrafting::load(world, site) {
                run_autocrafter(api, world, site, net, state);
            }
            continue;
        }
        if let Some(config) = constructor {
            constructor::work(api, world, site, face, net, config, now);
            continue;
        }
        if let Some(config) = &breaker {
            destructor::work(api, world, site, face, net, config);
            // The broken block may have been part of a cached network.
            networks.clear();
            outbound.clear();
            continue;
        }
        let Some(mut policy) = policy else {
            continue;
        };
        let Some(attached) = transfer::endpoint(site, face) else {
            continue;
        };
        let external =
            transfer::external_connections(world, net, definition.role == Role::Importer);
        let Some(digital) =
            storage_policy::targets(api, world, net, definition.role == Role::Importer)
        else {
            continue;
        };
        let distant = outbound
            .entry(net.controller)
            .or_insert_with(|| bridge::outbound_targets(api, world, net));
        let linked = distant.as_deref().unwrap_or_default();
        let mut io = transfer::Live {
            containers: api.containers,
            transactions: api.transfers,
            world,
        };
        if definition.role == Role::Importer {
            // Fluid-only allowlists and extraction-only contacts cannot receive
            // an item. They remain available to the separate fluid route.
            let external: Vec<_> = external
                .into_iter()
                .filter(|(_, policy)| {
                    policy.can_insert
                        && (!policy.allowlist || policy.filters.iter().any(Option::is_some))
                })
                .collect();
            // The new ordinary registered leaf shares the released insertion
            // priority with owned banks. No processing receipt is admitted by
            // this route; its source is the one real native Barrel slot.
            if external.is_empty()
                && linked.is_empty()
                && digital.iter().all(|target| !target.is_interface())
                && !net.nodes.values().any(|node| node.role == Role::Autocrafter)
                && policy.allowlist
                && !policy.fuzzy
                && policy.upgrades.is_empty()
                && policy.fluid_filters.iter().all(Option::is_none)
            {
                let mut state = [content::UNLOADED_STATE];
                if world.read(&[attached.pos], &mut state)
                    && api.content.describe_state(state[0]).is_some_and(|description| {
                        description.split('[').next() == Some("minecraft:barrel")
                    })
                    && world.entity_snapshot(attached.pos).is_none()
                {
                    match registered_import_outbound
                        .entry(net.controller)
                        .or_insert_with(|| bridge::plain_registered_import_target(api, world, net))
                    {
                        Some(Some(target)) => {
                            let mut targets =
                                transfer::machine_providers(&external, &digital, linked, true);
                            targets.push(transfer::MachineProvider {
                                provider: transfer::Provider::Physical(target.endpoint, &target.policy),
                                link: Some(bridge::MachineLink::Outbound(target.link)),
                            });
                            targets.sort_by_key(|target| target.provider.order(true));
                            // An unavailable active target or declined exact
                            // material compare must not use another resource
                            // or a separate legacy transfer on this turn.
                            let _ =
                                mixed_import::import(api, &mut io, attached, &targets, &policy);
                            continue;
                        }
                        Some(None) => {}
                        None => continue,
                    }
                }
            }
            let waiting = waiting_tasks(world, net);
            let claimed = waiting.as_ref().and_then(|tasks| {
                mixed_import::typed_child_output(api, &mut io, attached, &policy, net, tasks)
                    .or_else(|| {
                        if !external.is_empty() || !linked.is_empty() {
                            return None;
                        }
                        let targets =
                            transfer::machine_providers(&external, &digital, linked, true);
                        mixed_import::guarded_root_output(
                            api, &mut io, attached, &policy, net, &targets, tasks,
                        )
                    })
            });
            let moved = match (claimed, waiting) {
                (Some(settled), _) => settled,
                (None, None) if digital.is_empty() && linked.is_empty() => {
                    transfer::route_configured(&mut io, attached, &external, &policy, None) > 0
                }
                (None, None) => {
                    let targets = transfer::machine_providers(&external, &digital, linked, true);
                    mixed_import::import(api, &mut io, attached, &targets, &policy).is_some()
                }
                (None, Some(mut waiting)) if external.is_empty() => {
                    let targets = transfer::machine_providers(&external, &digital, linked, true);
                    if let Some((item, local)) =
                        mixed_import::import(api, &mut io, attached, &targets, &policy)
                    {
                        if local > 0 {
                            waiting.notify(
                                &autocrafting::Resource::Item(item),
                                u64::from(local),
                                |task, item, left| task.after_insert(item, left),
                            );
                            waiting.save(world);
                        }
                        true
                    } else {
                        false
                    }
                }
                (None, Some(mut waiting)) => {
                    let mut io = Intercepting {
                        live: io,
                        api,
                        waiting: &mut waiting,
                    };
                    let moved =
                        transfer::route_configured(&mut io, attached, &external, &policy, None);
                    waiting.save(world);
                    moved > 0
                }
            };
            if !moved {
                mixed_fluid::import(api, world, net, attached, &digital, &policy);
            }
        } else {
            let index = policy.index;
            let seed = transfer_seed(now, site);
            let fuzzy = policy.fuzzy;
            use export_status::Status;
            let mut results = [None; transfer::FILTER_SLOTS];
            let missing = |filter: &Stack, amount| {
                if distant.is_some() && network_amount(api, world, net, filter, fuzzy) == Some(0) {
                    Status::from_request(request::ensure(api, world, site, net, filter, amount))
                } else {
                    Status::Neutral
                }
            };
            // A plain single-unit item task can use an actual registered Barrel
            // on this one paid outbound leaf. All other existing paths retain
            // their own established admission, scheduling and fluid handling.
            let registered = if external.is_empty()
                && linked.is_empty()
                && digital.iter().all(|target| !target.is_interface())
                && policy.allowlist
                && !policy.fuzzy
                && policy.upgrades.is_empty()
                && policy.fluid_filters.iter().all(Option::is_none)
            {
                let mut state = [content::UNLOADED_STATE];
                if world.read(&[attached.pos], &mut state)
                    && api.content.describe_state(state[0])
                        .is_some_and(|description| description.split('[').next() == Some("minecraft:barrel"))
                    && world.entity_snapshot(attached.pos).is_none()
                {
                    match registered_outbound
                        .entry(net.controller)
                        .or_insert_with(|| bridge::plain_registered_export_source(api, world, net))
                    {
                        Some(source) => source.as_ref(),
                        None => continue,
                    }
                } else {
                    None
                }
            } else {
                None
            };
            if digital.is_empty() && linked.is_empty() && registered.is_none() {
                transfer::export_with_missing(
                    &mut io,
                    &external,
                    attached,
                    &mut policy,
                    seed,
                    missing,
                    &mut results,
                );
            } else {
                let mut sources = transfer::machine_providers(&external, &digital, linked, false);
                if let Some(source) = registered {
                    sources.push(transfer::MachineProvider {
                        provider: transfer::Provider::Physical(source.endpoint, &source.policy),
                        link: Some(bridge::MachineLink::Outbound(source.link)),
                    });
                    sources.sort_by_key(|source| source.provider.order(false));
                }
                mixed_export::export(
                    api,
                    &mut io,
                    &sources,
                    attached,
                    &mut policy,
                    seed,
                    |policy, filter| {
                        mixed_fluid::export(
                            api,
                            world,
                            attached,
                            &digital,
                            policy,
                            filter,
                            |key, amount, autocraft, refused| {
                                let absent = distant.is_some()
                                    && !transfer::has_unplanned_external(world, net)
                                    && digital.iter().all(|cell| {
                                        mixed_fluid::fluid_absent(world, cell, key, policy.fuzzy)
                                    })
                                    && linked.iter().all(|cell| {
                                        cell.link.observe(|remote| {
                                            mixed_fluid::fluid_absent(
                                                remote,
                                                &cell.target,
                                                key,
                                                policy.fuzzy,
                                            )
                                        }) == Some(true)
                                    });
                                if absent {
                                    return Some(if autocraft {
                                        Status::from_request(request::ensure_resource(
                                            api,
                                            world,
                                            site,
                                            net,
                                            &autocrafting::Resource::Fluid(key.clone()),
                                            amount,
                                        ))
                                    } else {
                                        Status::Missing
                                    });
                                }
                                let present = digital.iter().any(|cell| {
                                    mixed_fluid::fluid_present(world, cell, key, policy.fuzzy)
                                }) || linked.iter().any(|cell| {
                                    cell.link.observe(|remote| {
                                        mixed_fluid::fluid_present(
                                            remote,
                                            &cell.target,
                                            key,
                                            policy.fuzzy,
                                        )
                                    }) == Some(true)
                                });
                                (present && refused).then_some(Status::Refused)
                            },
                        )
                    },
                    missing,
                    &mut results,
                );
            }
            save_export_schedule(world, site, index, &policy);
            export_status::publish(api, world, site, results);
        }
    }
}
