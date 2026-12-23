//! Bounded ordinary Grid through a pair of paid cards: local root, one
//! two-device transit segment in another dimension, local terminal.
use super::{Location, Transmitter, WorldKey, find_sender, only_sender};
use crate::{
    Network, Runtime, energy,
    network::{self, Role},
    settings::{self, Settings},
    storage_policy::Redstone,
};
use moddedmc_api::{
    Pos,
    content::{EntitySnapshot, World, loaded_worlds},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Site {
    pos: Pos,
    incarnation: u64,
}

impl Site {
    fn observe(world: World<'_>, pos: Pos) -> Option<Self> {
        Some(Self {
            pos,
            incarnation: world.entity_snapshot(pos)?.incarnation,
        })
    }

    fn snapshot(self, world: World<'_>) -> Option<EntitySnapshot> {
        let snapshot = world.entity_snapshot(self.pos)?;
        (snapshot.incarnation == self.incarnation).then_some(snapshot)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Route {
    local: WorldKey,
    transit: WorldKey,
    grid: Site,
    terminal: Site,
    root_transmitter: Site,
    controller: Site,
    storage: Site,
    relay_receiver: Site,
    relay_transmitter: Site,
}

impl Route {
    pub(crate) fn storage(self) -> Pos {
        self.storage.pos
    }

    /// Take the exact post-revalidation unchanged route images for payment.
    pub(crate) fn local_guards(self, world: World<'_>) -> Option<[(Pos, EntitySnapshot); 4]> {
        if !self.local.matches(world.dimension_id()?) {
            return None;
        }
        let [grid, terminal, transmitter, controller] = [
            self.grid,
            self.terminal,
            self.root_transmitter,
            self.controller,
        ];
        let sender = transmitter.snapshot(world)?;
        if saved_target(&sender)?
            != (Location {
                dimension: self.transit.name()?,
                position: self.relay_receiver.pos,
            })
        {
            return None;
        }
        Some([
            (grid.pos, grid.snapshot(world)?),
            (terminal.pos, terminal.snapshot(world)?),
            (transmitter.pos, sender),
            (controller.pos, controller.snapshot(world)?),
        ])
    }

    pub(crate) fn with_transit<R>(
        self,
        visit: impl FnOnce(World<'_>, [(Pos, EntitySnapshot); 2]) -> Option<R>,
    ) -> Option<R> {
        loaded_worlds::require()
            .ok()?
            .with_world(&self.transit.name()?, |world| {
                let receiver = self.relay_receiver;
                let transmitter = self.relay_transmitter;
                let sender = transmitter.snapshot(world)?;
                if saved_target(&sender)?
                    != (Location {
                        dimension: self.local.name()?,
                        position: self.terminal.pos,
                    })
                {
                    return None;
                }
                visit(
                    world,
                    [
                        (receiver.pos, receiver.snapshot(world)?),
                        (transmitter.pos, sender),
                    ],
                )
            })?
    }

    pub(crate) fn still_owns_storage(self, world: World<'_>, snapshot: &EntitySnapshot) -> bool {
        self.local.matches(world.dimension_id().unwrap_or_default())
            && self.storage.incarnation == snapshot.incarnation
    }
}

fn adjacent(a: Pos, b: Pos) -> bool {
    (0..6).any(|direction| network::neighbor(a, direction) == Some(b))
}

/// This first scope fences each real connected device; it does not infer an
/// intermediate cable path or let unrelated branches enter this topology.
fn pair(api: Runtime, world: World<'_>, (a, own, other): (Pos, Role, Role)) -> Option<Pos> {
    let (nodes, controller) =
        network::component(|site| crate::loaded_node(api, world, site), a, &[]).ok()?;
    if controller.is_some() || nodes.len() != 2 || nodes.get(&a)?.role != own {
        return None;
    }
    nodes
        .into_iter()
        .find_map(|(pos, node)| (node.role == other && adjacent(a, pos)).then_some(pos))
}

fn root(api: Runtime, world: World<'_>, transmitter: Pos) -> Option<(Network, Pos)> {
    let topology = crate::raw_graph(api, world, transmitter).ok()?;
    let &[storage] = topology.storage_blocks.as_slice() else {
        return None;
    };
    let bank = crate::storage_block_tier(api, world, storage)?;
    if bank.fluid() || bank.unlimited() {
        return None;
    }
    let controller = world.entity_snapshot(topology.controller)?;
    let (definition, _) = crate::blocks::kind(api.content, controller.state)?;
    (definition.base() == "refinedstorage:controller"
        && crate::storage_policy::load(world, storage)?.redstone == Redstone::Ignore
        && topology.nodes.len() == 3
        && topology.nodes.get(&transmitter)?.role == Role::NetworkTransmitter
        && adjacent(topology.controller, transmitter)
        && adjacent(topology.controller, storage))
    .then_some((topology, storage))
}

fn saved_target(snapshot: &EntitySnapshot) -> Option<Location> {
    let data = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let saved = Transmitter::decode(&data)?;
    (saved.redstone == Redstone::Ignore).then(|| saved.target())?
}

fn fixed_target(api: Runtime, world: World<'_>, at: Pos) -> Option<Location> {
    if !crate::current_block(api, world, at, Role::NetworkTransmitter) {
        return None;
    }
    let state = settings::load::<Transmitter>(world, at)?;
    // This first guarded route must not depend on an unfenced redstone input.
    (state.redstone == Redstone::Ignore).then(|| state.target())?
}

/// Reverse only the two observed paid edges, then use the Controller's real
/// ordinary energy budget (including the exact forward transit demand).
pub(crate) fn resolve(
    api: Runtime,
    local: World<'_>,
    grid: Pos,
    expected: Option<Route>,
) -> Option<(Network, Route)> {
    moddedmc_api::containers::require_relayed_catalogue().ok()?;
    let dimension = local.dimension_id()?;
    let local_key = WorldKey::find(dimension)?;
    let terminal = pair(api, local, (grid, Role::Grid, Role::NetworkReceiver))?;
    let terminal_key = Location {
        dimension: dimension.into(),
        position: terminal,
    };
    let (transit, relay_transmitter) = find_sender(api, &terminal_key)?;
    if transit == local_key {
        return None;
    }
    let transit_dimension = transit.name()?;
    let (relay_receiver, relay_transmitter) =
        loaded_worlds::require()
            .ok()?
            .with_world(&transit_dimension, |world| {
                if fixed_target(api, world, relay_transmitter).as_ref() != Some(&terminal_key) {
                    return None;
                }
                let receiver = pair(
                    api,
                    world,
                    (
                        relay_transmitter,
                        Role::NetworkTransmitter,
                        Role::NetworkReceiver,
                    ),
                )?;
                Some((
                    Site::observe(world, receiver)?,
                    Site::observe(world, relay_transmitter)?,
                ))
            })??;
    let relay_key = Location {
        dimension: transit_dimension,
        position: relay_receiver.pos,
    };
    let (origin, root_transmitter) = find_sender(api, &relay_key)?;
    if origin != local_key
        || fixed_target(api, local, root_transmitter).as_ref() != Some(&relay_key)
    {
        return None;
    }
    let (raw, storage) = root(api, local, root_transmitter)?;
    let controller = raw.controller;
    let net = energy::usable(api, local, raw, root_transmitter).ok()?;
    if !net.nodes.contains_key(&storage) {
        return None;
    }
    let route = Route {
        local: local_key,
        transit,
        grid: Site::observe(local, grid)?,
        terminal: Site::observe(local, terminal)?,
        root_transmitter: Site::observe(local, root_transmitter)?,
        controller: Site::observe(local, controller)?,
        storage: Site::observe(local, storage)?,
        relay_receiver,
        relay_transmitter,
    };
    expected
        .is_none_or(|old| old == route)
        .then_some((net, route))
}

/// Only the forward end of the same bounded topology is included in power
/// accounting. Never recurse through a Transmitter's own usage logic.
pub(super) fn forward_usage(
    api: Runtime,
    world: World<'_>,
    transmitter: Pos,
    relay: &Location,
) -> Option<i64> {
    moddedmc_api::containers::require_relayed_catalogue().ok()?;
    if fixed_target(api, world, transmitter).as_ref() != Some(relay) {
        return None;
    }
    let local = world.dimension_id()?;
    root(api, world, transmitter)?;
    let (sender, terminal, middle) =
        loaded_worlds::require()
            .ok()?
            .with_world(&relay.dimension, |middle| {
                let sender = pair(
                    api,
                    middle,
                    (
                        relay.position,
                        Role::NetworkReceiver,
                        Role::NetworkTransmitter,
                    ),
                )?;
                let terminal = fixed_target(api, middle, sender)?;
                let amount =
                    energy::device_usage(api, middle, relay.position, Role::NetworkReceiver)?
                        .saturating_add(energy::transmitter_base_usage());
                Some((sender, terminal, amount))
            })??;
    if terminal.dimension != local
        || !only_sender(
            api,
            &Location {
                dimension: relay.dimension.clone(),
                position: sender,
            },
            &terminal,
        )
    {
        return None;
    }
    let grid = pair(
        api,
        world,
        (terminal.position, Role::NetworkReceiver, Role::Grid),
    )?;
    Some(
        middle
            .saturating_add(energy::device_usage(
                api,
                world,
                terminal.position,
                Role::NetworkReceiver,
            )?)
            .saturating_add(energy::device_usage(api, world, grid, Role::Grid)?),
    )
}

/// Project the real powered route's second sender, which deliberately has
/// no Controller in its own physical transit segment.
pub(super) fn transmitter_active(api: Runtime, middle: World<'_>, sender: Pos) -> bool {
    let Some(terminal) = fixed_target(api, middle, sender) else {
        return false;
    };
    let Some(middle_name) = middle.dimension_id() else {
        return false;
    };
    if terminal.dimension == middle_name {
        return false;
    }
    loaded_worlds::require().ok().and_then(|worlds| {
        worlds.with_world(&terminal.dimension, |local| {
            let grid = pair(
                api,
                local,
                (terminal.position, Role::NetworkReceiver, Role::Grid),
            )?;
            let (_, route) = resolve(api, local, grid, None)?;
            Some(
                route.transit.matches(middle_name)
                    && route.relay_transmitter.pos == sender
                    && route.relay_transmitter.snapshot(middle).is_some(),
            )
        })?
    }) == Some(true)
}
