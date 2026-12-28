use super::{
    Network, Opened, Player, Pos, Role, Runtime, WirelessSite, World, blocks, bridge, energy,
    graph, monitor, raw_graph, security_manager, wireless,
};

/// Refined 3.2.1 resolves the item's saved network device in its own world,
/// then requires one live transmitter on that network near the user.
fn wireless_site(
    api: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    anchor: Pos,
    foreign: Option<bridge::WorldKey>,
) -> Option<WirelessSite> {
    if world.dimension_id() != Some(player.dimension()) {
        return None;
    }
    let network = if let Some(foreign) = foreign {
        bridge::local_access_network(api, world, foreign, anchor)
    } else {
        let snapshot = world.entity_snapshot(anchor)?;
        blocks::node(api.content, snapshot.state)?;
        let net = raw_graph(api, world, anchor).ok()?;
        let controller = net.controller;
        energy::usable(api, world, net, controller).ok()
    };
    let player = player.position();
    let player = [player.x, player.y, player.z];
    if let Some(net) = network
        && net.transmitters.into_iter().any(|at| {
            wireless::load(world, at)
                .is_some_and(|transmitter| transmitter.allows_player(world, at, player))
        })
    {
        return Some(WirelessSite {
            site: net.controller,
            wired: None,
        });
    }
    let (site, link) = bridge::receiver_wireless(api, world, foreign?, anchor, player)?;
    Some(WirelessSite {
        site,
        wired: Some(link),
    })
}

/// Keep a recognized but unavailable protected Monitor distinct from an
/// ordinary missing transmitter: only the latter may open an inactive menu.
pub(super) fn resolve_wireless_site(
    api: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    anchor: Pos,
    foreign: Option<bridge::WorldKey>,
    opened: Opened,
) -> Result<Option<WirelessSite>, ()> {
    if matches!(opened, Opened::WirelessMonitor(_))
        && world.dimension_id() == Some(player.dimension())
        && let Some(foreign) = foreign
    {
        let position = player.position();
        match bridge::secured_monitor_wireless(
            api,
            world,
            foreign,
            anchor,
            [position.x, position.y, position.z],
        ) {
            bridge::SecuredMonitorAccess::Available(site, link) => {
                let access = WirelessSite {
                    site,
                    wired: Some(link),
                };
                return receiver_wireless_item(api, world, access, opened)
                    .then_some(Some(access))
                    .ok_or(());
            }
            bridge::SecuredMonitorAccess::Refused => return Err(()),
            bridge::SecuredMonitorAccess::Missing => {}
        }
    }
    Ok(wireless_site(api, world, player, anchor, foreign)
        .filter(|access| receiver_wireless_item(api, world, *access, opened)))
}

pub(super) fn current_wireless_site(
    api: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    opened: Opened,
) -> Option<WirelessSite> {
    let (remote, _) = opened.remote()?;
    resolve_wireless_site(api, world, player, remote.anchor?, remote.foreign, opened)
        .ok()
        .flatten()
}

fn receiver_wireless_item(
    api: Runtime,
    world: World<'_>,
    access: WirelessSite,
    opened: Opened,
) -> bool {
    access.wired.is_none_or(|wired| match opened {
        Opened::WirelessMonitor(_) => {
            monitor::receiver_cancel_supported(wired)
                && monitor::with_receiver(api, world, access.site, wired, |_, _, _| Some(()))
                    .is_some()
        }
        Opened::CreativeWirelessMonitor(_) => false,
        _ => !wired.secured() || matches!(opened, Opened::WirelessGrid(_)),
    })
}

/// Visit the network in its authoritative world without changing the world
/// that owns the player's screen and local Grid block.
pub(super) fn with_grid_network<R>(
    api: Runtime,
    local: World<'_>,
    site: Pos,
    wired: Option<bridge::WiredGrid>,
    visit: impl FnOnce(World<'_>, &Network) -> Option<R>,
) -> Option<R> {
    match wired {
        Some(link) if link.wireless() => bridge::with_receiver_device(
            api,
            local,
            site,
            Role::Wireless,
            Some(link),
            |world, net, _| visit(world, net),
        ),
        Some(link) => bridge::with_wired_grid(api, local, site, Some(link), |world, net, _| {
            visit(world, net)
        }),
        None => {
            let net = graph(api, local, site).ok()?;
            visit(local, &net)
        }
    }
}

pub(super) fn with_item_grid_network<R>(
    api: Runtime,
    local: World<'_>,
    site: Pos,
    wired: Option<bridge::WiredGrid>,
    relayed: Option<bridge::relayed::Route>,
    visit: impl FnOnce(World<'_>, &Network) -> Option<R>,
) -> Option<R> {
    if let Some(route) = relayed {
        let (net, _) = bridge::relayed::resolve(api, local, site, Some(route))?;
        visit(local, &net)
    } else {
        with_grid_network(api, local, site, wired, visit)
    }
}

pub(super) fn secured_monitor_permissions(
    api: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    wired: Option<bridge::WiredGrid>,
) -> Option<bool> {
    let link = wired.filter(|link| link.secured_monitor())?;
    Some(
        link.security_witness(api, world, player, &monitor::SECURED_PERMISSIONS)
            .is_some(),
    )
}

pub(super) fn wireless_access(
    api: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    root: Pos,
    opened: Opened,
) -> bool {
    current_wireless_site(api, world, player, opened).is_some_and(|access| {
        access.site == root
            && secured_monitor_permissions(api, world, player, access.wired).unwrap_or_else(|| {
                security_manager::allowed(
                    api,
                    world,
                    root,
                    player,
                    security_manager::Permission::Open,
                )
            })
    })
}
