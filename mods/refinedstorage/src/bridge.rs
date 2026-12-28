//! Network Card and Transmitter persistence from released v3.2.1.
use crate::{
    Runtime, Stack, blocks, decorated,
    network::Role,
    player_storage,
    settings::{self, Compound, Settings},
    storage_policy::Redstone,
};
use fastnbt::Value;
use moddedmc_api::{
    Player, Pos,
    content::{self, ContentEvent, EntitySnapshot, World},
    interaction::{BlockUseResult, PlayerWillDestroy, UseBlock, UseItem, UseOnBlock, UseResult},
    inventory_menu::{Action, Control, MenuKind},
    multi_entity_cas::Participant,
    native_screen::{self, Layout, Role as ScreenRole, Slot, State},
};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

pub(crate) mod relayed;
mod secured_wireless;

pub const CARD: &str = "refinedstorage:network_card";
pub const RECEIVER: &str = "refinedstorage:network_receiver";
pub const TRANSMITTER: &str = "refinedstorage:network_transmitter";
const LOCATION: &str = "refinedstorage_network_location";
const KEY: &str = "refinedstorage_network_transmitter";
const EJECT: u64 = 1850;
const REDSTONE: u64 = 1851;
const STATUS_SLOT: usize = 4;
pub(crate) static HAS_VIEWS: AtomicBool = AtomicBool::new(false);

pub(crate) use crate::release_models::State as Status;

/// Loaded transmitter sites only. The card, current block and redstone are
/// re-read from the authoritative world on every graph query, never cached.
type ObservedDimensions = Vec<(String, HashSet<Pos>)>;
static SITES: LazyLock<Mutex<ObservedDimensions>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// An index into dimensions actually observed by the host, never a name
/// supplied by a stack. Entries stay stable while wireless menus are live.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WorldKey(usize);

impl WorldKey {
    pub fn find(name: &str) -> Option<Self> {
        SITES
            .lock()
            .ok()?
            .iter()
            .position(|(id, _)| id == name)
            .map(Self)
    }

    pub fn matches(self, name: &str) -> bool {
        SITES
            .lock()
            .ok()
            .is_some_and(|all| all.get(self.0).is_some_and(|(id, _)| id == name))
    }

    fn name(self) -> Option<String> {
        SITES.lock().ok()?.get(self.0).map(|(name, _)| name.clone())
    }
}

pub fn index(api: Runtime, dimension: &str, events: &[ContentEvent]) {
    if events.is_empty() {
        return;
    }
    let Ok(mut all) = SITES.lock() else { return };
    let i = all
        .iter()
        .position(|(id, _)| id == dimension)
        .unwrap_or_else(|| {
            all.push((dimension.to_owned(), HashSet::new()));
            all.len() - 1
        });
    let sites = &mut all[i].1;
    for event in events {
        sites.remove(&event.position);
        if event.reason != content::UNLOADED
            && event.reason != content::MOVED_STATE_CHANGED
            && blocks::node(api.content, event.state)
                .is_some_and(|node| node.role == Role::NetworkTransmitter)
        {
            sites.insert(event.position);
        }
    }
}

pub fn links(api: Runtime, world: World<'_>) -> Vec<(Pos, Pos)> {
    let Some(dimension) = world.dimension_id() else {
        return Vec::new();
    };
    let mut links: Vec<_> = transmitters(dimension)
        .into_iter()
        .filter_map(|site| {
            let target = live_target(api, world, site)?;
            (target.dimension == dimension
                && crate::current_block(api, world, target.position, Role::NetworkReceiver))
            .then_some((site, target.position))
        })
        .collect();
    links.sort_by_key(|(a, b)| (a.x, a.y, a.z, b.x, b.y, b.z));
    links
}

fn transmitters(dimension: &str) -> HashSet<Pos> {
    SITES
        .lock()
        .ok()
        .and_then(|all| {
            all.iter()
                .find(|(id, _)| id == dimension)
                .map(|(_, sites)| sites.clone())
        })
        .unwrap_or_default()
}

fn live_target(api: Runtime, world: World<'_>, site: Pos) -> Option<Location> {
    crate::current_block(api, world, site, Role::NetworkTransmitter).then_some(())?;
    let transmitter = settings::load::<Transmitter>(world, site)?;
    transmitter
        .redstone
        .active(world.has_neighbor_signal(site))
        .then_some(())?;
    transmitter.target()
}

/// One loaded receiver branch. Do not treat remote controllers, storage,
/// security managers or onward links as harmless access-only devices.
fn access_branch(
    api: Runtime,
    world: World<'_>,
    receiver: Pos,
) -> Option<HashMap<Pos, crate::network::Node>> {
    receiver_leaf(api, world, receiver, LeafStorage::None)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LeafStorage {
    None,
    Digital,
    ItemGrid,
    DirectDiskInterface,
    SecuredWireless,
    SecuredMonitor,
}

impl LeafStorage {
    fn for_device(role: Role) -> Self {
        match role {
            Role::Grid | Role::CraftingGrid | Role::Wireless | Role::Detector => Self::ItemGrid,
            // Source placement initially draws from the linked root only.
            // Do not omit the physical balance of a possible local bank.
            Role::Constructor | Role::Destructor => Self::None,
            _ => Self::Digital,
        }
    }
}

fn receiver_leaf(
    api: Runtime,
    world: World<'_>,
    receiver: Pos,
    storage: LeafStorage,
) -> Option<HashMap<Pos, crate::network::Node>> {
    if matches!(
        storage,
        LeafStorage::SecuredWireless | LeafStorage::SecuredMonitor
    ) {
        return secured_wireless::leaf(api, world, receiver).map(|leaf| leaf.nodes);
    }
    let (nodes, controller) =
        crate::network::component(|at| crate::loaded_node(api, world, at), receiver, &[]).ok()?;
    if storage == LeafStorage::DirectDiskInterface {
        return (controller.is_none()
            && nodes.len() == 2
            && nodes.get(&receiver)?.role == Role::NetworkReceiver
            && nodes.iter().any(|(site, node)| {
                node.role == Role::DiskInterface
                    && (0..6).any(|face| crate::network::neighbor(receiver, face) == Some(*site))
            }))
        .then_some(nodes);
    }
    (controller.is_none()
        && nodes.get(&receiver)?.role == Role::NetworkReceiver
        && nodes.iter().all(|(site, node)| {
            *site == receiver
                || matches!(
                    node.role,
                    Role::Grid
                        | Role::CraftingGrid
                        | Role::PatternGrid
                        | Role::Wireless
                        | Role::Cable
                        | Role::Importer
                        | Role::Exporter
                        | Role::Constructor
                        | Role::Detector
                        | Role::Destructor
                )
                || (!matches!(storage, LeafStorage::None)
                    && matches!(node.role, Role::Drive | Role::Storage))
                || (matches!(storage, LeafStorage::ItemGrid) && node.role == Role::External)
        }))
    .then_some(nodes)
}

fn find_sender(api: Runtime, target: &Location) -> Option<(WorldKey, Pos)> {
    let worlds = moddedmc_api::content::loaded_worlds::require().ok()?;
    let sources = SITES.lock().ok()?.clone();
    let mut found = None;
    for (index, (name, sites)) in sources.iter().enumerate() {
        if sites.is_empty() {
            continue;
        }
        worlds.with_world(name, |world| {
            for &sender in sites {
                if live_target(api, world, sender).as_ref() == Some(target)
                    && found.replace((WorldKey(index), sender)).is_some()
                {
                    return None;
                }
            }
            Some(())
        })??;
    }
    found
}

fn only_sender(api: Runtime, source: &Location, target: &Location) -> bool {
    let Some(worlds) = moddedmc_api::content::loaded_worlds::require().ok() else {
        return false;
    };
    let Some(sources) = SITES.lock().ok().map(|all| {
        all.iter()
            .filter(|(_, sites)| !sites.is_empty())
            .cloned()
            .collect::<Vec<_>>()
    }) else {
        return false;
    };
    sources.into_iter().all(|(dim, sites)| {
        worlds
            .with_world(&dim, |world| {
                sites.iter().all(|site| {
                    (dim == source.dimension && *site == source.position)
                        || live_target(api, world, *site).as_ref() != Some(target)
                })
            })
            .unwrap_or(false)
    })
}

// Initial Receiver-side requests use a direct, wholly active owned root.
// They must not discover an additional provider or forwarded controller as
// part of an otherwise authenticated handheld's request.
fn ordinary_order_role(role: Role, position: Pos, sender: Pos) -> bool {
    match role {
        Role::Controller
        | Role::Cable
        | Role::Drive
        | Role::Storage
        | Role::Grid
        | Role::CraftingGrid
        | Role::PatternGrid
        | Role::Autocrafter
        | Role::AutocrafterManager
        | Role::Wireless
        | Role::Monitor => true,
        Role::NetworkTransmitter => position == sender,
        _ => false,
    }
}

fn ordinary_bucket_sample(samples: &[Option<crate::processing::Sample>]) -> bool {
    use crate::processing::{DROPLETS_PER_MB, Sample};
    let mut occupied = samples.iter().flatten();
    matches!(
        occupied.next(),
        Some(Sample::Fluid { resource, droplets })
            if *droplets == crate::fluid_storage::BUCKET * DROPLETS_PER_MB
                && resource.components.is_empty()
                && matches!(resource.id.as_str(), "minecraft:water" | "minecraft:lava")
    ) && occupied.next().is_none()
}

fn same_order_snapshot(first: &EntitySnapshot, second: &EntitySnapshot) -> bool {
    first.state == second.state
        && first.incarnation == second.incarnation
        && first.nbt == second.nbt
}

struct OrderCrafter {
    site: Pos,
    saved: EntitySnapshot,
    signal: bool,
    machine: Option<(Pos, u32)>,
}

fn ordinary_order_crafter(
    api: Runtime,
    world: World<'_>,
    net: &crate::Network,
    site: Pos,
) -> Option<OrderCrafter> {
    use crate::autocrafting::Installed;
    let saved = world.entity_snapshot(site)?;
    if blocks::node(api.content, saved.state).as_ref() != net.nodes.get(&site) {
        return None;
    }
    let state = crate::autocrafting::from_nbt(&saved.nbt)?;
    let mut processing = false;
    for card in &state.patterns {
        if let Installed::Processing(pattern) = &card.recipe {
            if !ordinary_bucket_sample(&pattern.inputs) || !ordinary_bucket_sample(&pattern.outputs)
            {
                return None;
            }
            processing = true;
        }
    }
    let machine = if processing {
        // Resolve the chain in the same admitted graph, not a replacement
        // provider. Only the ordinary full cauldron states are in scope.
        let root = crate::network::chaining_root(|at| Ok(net.nodes.get(&at).copied()), site)?;
        if crate::chaining_root(api, world, site)? != root {
            return None;
        }
        let node = net.nodes.get(&root)?;
        (node.role == Role::Autocrafter).then_some(())?;
        let target = crate::network::neighbor(root, node.face)?;
        let mut states = [content::UNLOADED_STATE];
        if !world.read(&[target], &mut states)
            || states[0] == content::UNLOADED_STATE
            || !matches!(
                api.content.describe_state(states[0])?.as_str(),
                "minecraft:cauldron"
                    | "minecraft:water_cauldron[level=3]"
                    | "minecraft:lava_cauldron"
            )
        {
            return None;
        }
        Some((target, states[0]))
    } else {
        None
    };
    Some(OrderCrafter {
        site,
        saved,
        signal: world.has_neighbor_signal(site),
        machine,
    })
}

/// Each wireless order uses the same owned graph and canonical cards for
/// visibility, planning and the eventual selected task publication.
pub(super) struct WirelessOrders {
    pub(super) net: crate::Network,
    link: WiredGrid,
    source_guards: [(Pos, EntitySnapshot); 2],
    providers: Vec<OrderCrafter>,
}

impl WirelessOrders {
    pub(super) fn snapshots(
        &self,
    ) -> impl Iterator<Item = (Pos, EntitySnapshot, Option<bool>)> + '_ {
        self.providers
            .iter()
            .map(|card| (card.site, card.saved.clone(), Some(card.signal)))
    }

    pub(super) fn still_current(&self, api: Runtime, local: World<'_>, source: World<'_>) -> bool {
        let Some(guards) = self
            .link
            .ordinary_order_route(api, local, source, &self.net)
        else {
            return false;
        };
        guards
            .iter()
            .zip(&self.source_guards)
            .all(|(now, before)| now.0 == before.0 && same_order_snapshot(&now.1, &before.1))
            && self.providers.iter().all(|card| {
                ordinary_order_crafter(api, source, &self.net, card.site).is_some_and(|now| {
                    same_order_snapshot(&now.saved, &card.saved)
                        && now.signal == card.signal
                        && now.machine == card.machine
                })
            })
    }

    pub(super) fn publish(
        &self,
        world: World<'_>,
        provider: Pos,
        created: crate::task::Task<crate::autocrafting::Resource>,
        verify: impl FnOnce() -> bool,
    ) -> Option<()> {
        let selected = self.providers.iter().find(|card| card.site == provider)?;
        let (snapshot, bytes, ()) =
            crate::autocrafting::prepare_update(world, provider, |state| {
                state.add_task(created).then_some(())
            })?;
        if !same_order_snapshot(&selected.saved, &snapshot) {
            return None;
        }
        let guards = self
            .source_guards
            .iter()
            .map(|(position, saved)| Participant {
                position: *position,
                expected: saved,
                replacement: &saved.nbt,
            });
        let cards = self.providers.iter().map(|card| Participant {
            position: card.site,
            expected: &card.saved,
            replacement: if card.site == provider {
                &bytes
            } else {
                &card.saved.nbt
            },
        });
        let participants: Vec<_> = guards.chain(cards).collect();
        // The existing same-world compare admits only the selected edit;
        // all other exact source block entities are read-only witnesses.
        let compare = moddedmc_api::multi_entity_cas::require().ok()?;
        (verify() && compare.compare(world, &participants)).then_some(())
    }
}

/// Two exact loaded route cells on one side of an ordinary item pair.
pub(crate) type ItemPairSideWitnesses = [(Pos, EntitySnapshot); 2];
/// The local and far two-cell route images, in that order.
pub(crate) type ItemPairRouteWitnesses = (ItemPairSideWitnesses, ItemPairSideWitnesses);
pub(crate) type DirectDiskInterfaceRouteWitnesses = ((Pos, EntitySnapshot), ItemPairSideWitnesses);

/// A wired view is bound to the actual transmitter/receiver pair, not just
/// two coordinates that happen to exist in the same or another dimension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WiredGrid {
    source: WorldKey,
    sender: Pos,
    sender_incarnation: u64,
    receiver: Pos,
    receiver_world: WorldKey,
    receiver_incarnation: u64,
    controller: Pos,
    controller_incarnation: u64,
    device_role: Role,
    leaf_storage: LeafStorage,
    security: Option<secured_wireless::Contact>,
    monitor_provider: Option<(Pos, u64)>,
}

impl WiredGrid {
    pub(crate) fn wireless(self) -> bool {
        self.device_role == Role::Wireless
    }

    pub(crate) fn source_guards(self) -> [Pos; 2] {
        [self.sender, self.controller]
    }

    pub(crate) fn receiver_guard(self) -> Pos {
        self.receiver
    }

    pub(crate) fn secured(self) -> bool {
        self.security.is_some()
    }

    pub(crate) fn secured_monitor(self) -> bool {
        self.leaf_storage == LeafStorage::SecuredMonitor
    }

    pub(crate) fn monitor_provider(self) -> Option<(Pos, u64)> {
        self.monitor_provider
    }

    /// No secured payment may acquire a replacement with the old route's
    /// coordinates between its discovery and the subsequent exact compare.
    pub(crate) fn monitor_guards_match(
        self,
        api: Runtime,
        receiver: &(Pos, EntitySnapshot),
        source: &[(Pos, EntitySnapshot); 2],
    ) -> bool {
        let matches = |witness: &(Pos, EntitySnapshot), position, incarnation, role| {
            witness.0 == position
                && witness.1.incarnation == incarnation
                && blocks::node(api.content, witness.1.state).is_some_and(|node| node.role == role)
        };
        self.secured_monitor()
            && matches(
                receiver,
                self.receiver,
                self.receiver_incarnation,
                Role::NetworkReceiver,
            )
            && matches(
                &source[0],
                self.sender,
                self.sender_incarnation,
                Role::NetworkTransmitter,
            )
            && matches(
                &source[1],
                self.controller,
                self.controller_incarnation,
                Role::Controller,
            )
    }

    pub(crate) fn security_witness(
        self,
        api: Runtime,
        local: World<'_>,
        player: &moddedmc_api::Player<'_>,
        permissions: &[crate::security_manager::Permission],
    ) -> Option<(Pos, EntitySnapshot)> {
        let uuid = crate::security_manager::player_uuid(player)?;
        self.security_witness_uuid(api, local, &uuid, permissions)
    }

    pub(crate) fn security_witness_uuid(
        self,
        api: Runtime,
        local: World<'_>,
        uuid: &str,
        permissions: &[crate::security_manager::Permission],
    ) -> Option<(Pos, EntitySnapshot)> {
        let contact = self.security?;
        let before = contact.snapshot(local)?;
        let policy = secured_wireless::decode_policy(api, &before)?;
        permissions
            .iter()
            .all(|&permission| {
                crate::security_manager::allows_connected_policy(&policy, uuid, permission)
            })
            .then_some((contact.position, before))
    }

    pub(crate) fn observe_receiver<R>(self, visit: impl FnOnce(World<'_>) -> R) -> Option<R> {
        moddedmc_api::content::loaded_worlds::require()
            .ok()?
            .with_world(&self.receiver_world.name()?, visit)
    }

    fn receiver_nodes(
        self,
        api: Runtime,
        local: World<'_>,
    ) -> Option<HashMap<Pos, crate::network::Node>> {
        if !self.receiver_world.matches(local.dimension_id()?)
            || local.entity_snapshot(self.receiver)?.incarnation != self.receiver_incarnation
        {
            return None;
        }
        receiver_leaf(api, local, self.receiver, self.leaf_storage)
    }

    /// One deliberately direct ordinary Grid, Receiver and same-kind owned bank on
    /// this side, with one directly attached Controller, Transmitter and Bank
    /// at the source. No relays, extra cables, tasks or external providers can
    /// silently participate in this first item-pair settlement.
    pub(crate) fn direct_item_pair(
        self,
        api: Runtime,
        local: World<'_>,
        source: World<'_>,
        net: &crate::Network,
        [grid, near, far]: [Pos; 3],
        bank_role: Role,
    ) -> Option<bool> {
        let role = |nodes: &HashMap<Pos, crate::network::Node>, at, role| {
            nodes.get(&at).is_some_and(|node| node.role == role)
        };
        let adjacent = |a, b| (0..6).any(|side| crate::network::neighbor(a, side) == Some(b));
        if !matches!(bank_role, Role::Storage | Role::Drive)
            || self.device_role != Role::Grid
            || self.secured()
            || net.controller != self.controller
            || net.nodes.len() != 3
            || !role(&net.nodes, self.controller, Role::Controller)
            || !role(&net.nodes, self.sender, Role::NetworkTransmitter)
            || !role(&net.nodes, far, bank_role)
            || !adjacent(self.sender, self.controller)
            || !adjacent(self.controller, far)
            || !net.bridges.is_empty()
            || !net.external.is_empty()
        {
            return Some(false);
        }
        let transmitter = settings::load::<Transmitter>(source, self.sender)?;
        if transmitter.redstone != Redstone::Ignore {
            return Some(false);
        }
        let leaf = self.receiver_nodes(api, local)?;
        if leaf.len() != 3
            || !role(&leaf, grid, Role::Grid)
            || !role(&leaf, self.receiver, Role::NetworkReceiver)
            || !role(&leaf, near, bank_role)
            || !adjacent(grid, self.receiver)
            || !adjacent(self.receiver, near)
        {
            return Some(false);
        }
        let raw = crate::raw_graph(api, source, self.controller).ok()?;
        let active = crate::graph(api, source, self.sender).ok()?;
        (raw.nodes == net.nodes
            && raw.bridges.is_empty()
            && raw.external.is_empty()
            && active.controller == net.controller
            && active.nodes == net.nodes)
            .then_some(true)
    }

    pub(crate) fn item_pair_route_witnesses(
        self,
        api: Runtime,
        local: World<'_>,
        source: World<'_>,
        grid: Pos,
    ) -> Option<ItemPairRouteWitnesses> {
        if !self.receiver_world.matches(local.dimension_id()?)
            || !self.source.matches(source.dimension_id()?)
        {
            return None;
        }
        let local = route_witnesses(local, [grid, self.receiver])?;
        let remote = route_witnesses(source, self.source_guards())?;
        let transmitter = Transmitter::decode(&fastnbt::from_bytes(&remote[0].1.nbt).ok()?)?;
        let expected = Location {
            dimension: self.receiver_world.name()?,
            position: self.receiver,
        };
        let sender = Location {
            dimension: self.source.name()?,
            position: self.sender,
        };
        let role = |saved: &(Pos, EntitySnapshot), role| {
            blocks::node(api.content, saved.1.state).is_some_and(|node| node.role == role)
        };
        (role(&local[0], Role::Grid)
            && role(&local[1], Role::NetworkReceiver)
            && role(&remote[0], Role::NetworkTransmitter)
            && role(&remote[1], Role::Controller)
            && local[1].1.incarnation == self.receiver_incarnation
            && remote[0].1.incarnation == self.sender_incarnation
            && remote[1].1.incarnation == self.controller_incarnation
            && transmitter.redstone == Redstone::Ignore
            && transmitter.target().as_ref() == Some(&expected)
            && only_sender(api, &sender, &expected))
        .then_some((local, remote))
    }

    /// The first guarded Disk Interface work names only its directly adjacent
    /// Receiver and one directly connected far finite bank. The changed disk
    /// owner and bank are the paid endpoints, not additional route witnesses.
    pub(crate) fn direct_disk_interface_route(
        self,
        api: Runtime,
        local: World<'_>,
        source: World<'_>,
        net: &crate::Network,
        device: (Pos, &EntitySnapshot),
        bank: (Pos, &EntitySnapshot),
    ) -> Option<DirectDiskInterfaceRouteWitnesses> {
        let role = |nodes: &HashMap<Pos, crate::network::Node>, at, role| {
            nodes.get(&at).is_some_and(|node| node.role == role)
        };
        let adjacent = |a, b| (0..6).any(|face| crate::network::neighbor(a, face) == Some(b));
        let (device, owner) = device;
        let (far, bank) = bank;
        if self.device_role != Role::DiskInterface
            || self.leaf_storage != LeafStorage::DirectDiskInterface
            || self.secured()
            || !self.receiver_world.matches(local.dimension_id()?)
            || !self.source.matches(source.dimension_id()?)
            || net.controller != self.controller
            || !direct_disk_source(net, self.sender, far)
            || blocks::node(api.content, bank.state).as_ref() != net.nodes.get(&far)
        {
            return None;
        }
        let receiver = local.entity_snapshot(self.receiver)?;
        let remote = route_witnesses(source, self.source_guards())?;
        let transmitter = Transmitter::decode(&fastnbt::from_bytes(&remote[0].1.nbt).ok()?)?;
        let expected = Location {
            dimension: self.receiver_world.name()?,
            position: self.receiver,
        };
        let sender = Location {
            dimension: self.source.name()?,
            position: self.sender,
        };
        let leaf = self.receiver_nodes(api, local)?;
        let raw = crate::raw_graph(api, source, self.controller).ok()?;
        let active = crate::graph(api, source, self.sender).ok()?;
        (leaf.len() == 2
            && role(&leaf, device, Role::DiskInterface)
            && role(&leaf, self.receiver, Role::NetworkReceiver)
            && adjacent(device, self.receiver)
            && blocks::node(api.content, owner.state).as_ref() == leaf.get(&device)
            && blocks::node(api.content, receiver.state).as_ref() == leaf.get(&self.receiver)
            && receiver.incarnation == self.receiver_incarnation
            && blocks::node(api.content, remote[0].1.state).as_ref() == net.nodes.get(&self.sender)
            && remote[0].1.incarnation == self.sender_incarnation
            && blocks::node(api.content, remote[1].1.state).as_ref()
                == net.nodes.get(&self.controller)
            && remote[1].1.incarnation == self.controller_incarnation
            && direct_disk_controller(api, remote[1].1.state)
            && transmitter.redstone == Redstone::Ignore
            && transmitter.target().as_ref() == Some(&expected)
            && only_sender(api, &sender, &expected)
            && raw.nodes == net.nodes
            && raw.bridges.is_empty()
            && raw.external.is_empty()
            && active.controller == net.controller
            && active.nodes == net.nodes)
            .then_some(((self.receiver, receiver), remote))
    }

    /// The first paid wireless fluid path selects far owned banks only.
    pub(crate) fn receiver_has_storage(self, api: Runtime, world: World<'_>) -> Option<bool> {
        Some(
            self.receiver_nodes(api, world)?
                .values()
                .any(|node| matches!(node.role, Role::Drive | Role::Storage | Role::External)),
        )
    }

    /// A direct ordinary request reuses the source Controller's existing
    /// planner. No leaf bank, foreign provider, protected or forwarded
    /// topology may be included in this first handheld ordering path.
    pub(super) fn ordinary_wireless_orders(
        self,
        api: Runtime,
        local: World<'_>,
        source: World<'_>,
        net: &crate::Network,
    ) -> Option<WirelessOrders> {
        let source_guards = self.ordinary_order_route(api, local, source, net)?;
        let providers = crate::autocrafters(net)
            .into_iter()
            .map(|site| ordinary_order_crafter(api, source, net, site))
            .collect::<Option<Vec<_>>>()?;
        // Existing bounded same-world exact publication, not an unguarded
        // fallback that can admit extra cards after the preview.
        if providers.len() + source_guards.len()
            > moddedmc_api::abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
        {
            return None;
        }
        moddedmc_api::multi_entity_cas::require().ok()?;
        Some(WirelessOrders {
            net: net.clone(),
            link: self,
            source_guards,
            providers,
        })
    }

    fn ordinary_order_route(
        self,
        api: Runtime,
        local: World<'_>,
        source: World<'_>,
        net: &crate::Network,
    ) -> Option<[(Pos, EntitySnapshot); 2]> {
        if !self.wireless()
            || self.secured()
            || self.receiver_has_storage(api, local) != Some(false)
            || !source
                .dimension_id()
                .is_some_and(|dim| self.source.matches(dim))
            || net.controller != self.controller
            || !net.bridges.is_empty()
            || !net.external.is_empty()
        {
            return None;
        }
        let controller = source.entity_snapshot(self.controller)?;
        let sender = source.entity_snapshot(self.sender)?;
        if controller.incarnation != self.controller_incarnation
            || blocks::node(api.content, controller.state).as_ref()
                != net.nodes.get(&self.controller)
            || blocks::node(api.content, sender.state).as_ref() != net.nodes.get(&self.sender)
            || !blocks::kind(api.content, controller.state)
                .is_some_and(|(definition, _)| definition.base() == "refinedstorage:controller")
            || sender.incarnation != self.sender_incarnation
            || !live_target(api, source, self.sender).is_some_and(|target| {
                target.position == self.receiver && self.receiver_world.matches(&target.dimension)
            })
        {
            return None;
        }
        let raw = crate::raw_graph(api, source, net.controller).ok()?;
        if raw.controller != net.controller
            || raw.nodes != net.nodes
            || !raw.bridges.is_empty()
            || !raw.external.is_empty()
            || !raw
                .nodes
                .iter()
                .all(|(&position, node)| ordinary_order_role(node.role, position, self.sender))
        {
            return None;
        }
        // The current raw topology alone cannot detect a bank or provider
        // made inactive by its live redstone policy or controller budget.
        let active = crate::energy::usable(api, source, raw, self.sender).ok()?;
        (active.controller == net.controller
            && active.nodes == net.nodes
            && active.drives == net.drives
            && active.storage_blocks == net.storage_blocks
            && active.external == net.external
            && active.transmitters == net.transmitters
            && active.bridges == net.bridges)
            .then_some([(self.sender, sender), (self.controller, controller)])
    }

    /// Physical providers on the player's own side keep their exact local
    /// capabilities; the remote Controller never borrows their callbacks.
    pub(crate) fn receiver_external(
        self,
        api: Runtime,
        local: World<'_>,
        insert: bool,
    ) -> Option<Vec<(crate::transfer::Endpoint, crate::transfer::External)>> {
        if !matches!(
            self.device_role,
            Role::Grid | Role::CraftingGrid | Role::Detector
        ) {
            return None;
        }
        let nodes = self.receiver_nodes(api, local)?;
        Some(leaf_external(local, &nodes, insert))
    }

    fn outbound(self) -> Outbound {
        Outbound {
            sender: self.sender,
            controller: self.controller,
            controller_incarnation: self.controller_incarnation,
            world: self.receiver_world,
            receiver: self.receiver,
            sender_incarnation: self.sender_incarnation,
            receiver_incarnation: self.receiver_incarnation,
            storage: self.leaf_storage,
        }
    }

    pub(crate) fn receiver_targets(self, api: Runtime) -> Option<Vec<OutboundTarget>> {
        self.observe_receiver(|local| {
            collect_leaf_targets(
                api,
                local,
                self.receiver_nodes(api, local)?,
                self.outbound(),
            )
        })?
    }

    /// A pure owned fluid quote must not skip any attached External route,
    /// including one that is not currently loaded or has no capability yet.
    pub(crate) fn owned_receiver_banks(
        self,
        api: Runtime,
        local: World<'_>,
    ) -> Option<Vec<crate::storage_policy::Target>> {
        let nodes = self.receiver_nodes(api, local)?;
        if nodes.values().any(|node| node.role == Role::External) {
            return None;
        }
        Some(
            collect_leaf_targets(api, local, nodes, self.outbound())?
                .into_iter()
                .map(|entry| entry.target)
                .collect(),
        )
    }
}

pub(crate) fn route_witnesses(
    world: World<'_>,
    [a, b]: [Pos; 2],
) -> Option<[(Pos, EntitySnapshot); 2]> {
    Some([
        (a, world.entity_snapshot(a)?),
        (b, world.entity_snapshot(b)?),
    ])
}

pub(crate) fn route_participants(witnesses: &[(Pos, EntitySnapshot); 2]) -> [Participant<'_>; 2] {
    witnesses
        .each_ref()
        .map(|(position, expected)| Participant {
            position: *position,
            expected,
            replacement: &expected.nbt,
        })
}

pub(crate) fn with_route<'a>(
    banks: &'a [Participant<'_>],
    route: &'a [(Pos, EntitySnapshot); 2],
) -> Vec<Participant<'a>> {
    banks
        .iter()
        .map(|bank| Participant {
            position: bank.position,
            expected: bank.expected,
            replacement: bank.replacement,
        })
        .chain(route_participants(route))
        .collect()
}

/// Resolve a receiver-only Grid branch from its loaded, powered sender.
/// Every gesture resolves again and must still identify the same connection.
pub(crate) fn with_wired_grid<R>(
    api: Runtime,
    local: World<'_>,
    grid: Pos,
    expected: Option<WiredGrid>,
    visit: impl FnOnce(World<'_>, &crate::network::Network, WiredGrid) -> Option<R>,
) -> Option<R> {
    let role = crate::loaded_node(api, local, grid).ok()??.role;
    if !matches!(role, Role::Grid | Role::CraftingGrid) {
        return None;
    }
    with_receiver_device(api, local, grid, role, expected, visit)
}

pub(crate) fn with_receiver_device<R>(
    api: Runtime,
    local: World<'_>,
    device: Pos,
    role: Role,
    expected: Option<WiredGrid>,
    visit: impl FnOnce(World<'_>, &crate::network::Network, WiredGrid) -> Option<R>,
) -> Option<R> {
    let leaf = if let Some(link) = expected.filter(|link| link.secured()) {
        if role != Role::Wireless || !secured_wireless_available() {
            return None;
        }
        if link.secured_monitor() && !secured_monitor_available() {
            return None;
        }
        link.leaf_storage
    } else {
        LeafStorage::for_device(role)
    };
    with_receiver_device_leaf(api, local, (device, role, leaf), expected, visit)
}

/// The direct guarded ordinary disk route has one actual remote bank.
/// The same positive topology is used for the Controller's FE budget.
fn direct_disk_source(net: &crate::network::Network, sender: Pos, far: Pos) -> bool {
    let role = |at, role| net.nodes.get(&at).is_some_and(|node| node.role == role);
    let adjacent = |a, b| (0..6).any(|face| crate::network::neighbor(a, face) == Some(b));
    net.nodes.len() == 3
        && role(net.controller, Role::Controller)
        && role(sender, Role::NetworkTransmitter)
        && role(far, Role::Storage)
        && adjacent(sender, net.controller)
        && adjacent(net.controller, far)
        && net.external.is_empty()
        && net.bridges.is_empty()
        && net.drives.is_empty()
        && net.storage_blocks.as_slice() == [far]
}

fn direct_disk_controller(api: Runtime, state: u32) -> bool {
    crate::energy::required()
        && blocks::kind(api.content, state)
            .is_some_and(|(definition, _)| definition.base() == "refinedstorage:controller")
}

fn direct_disk_usage_leaf(
    api: Runtime,
    source: World<'_>,
    sender: Pos,
    remote: World<'_>,
    target: &Location,
) -> Option<HashMap<Pos, crate::network::Node>> {
    moddedmc_api::containers::require_linked_content_transfer().ok()?;
    let transmitter = settings::load::<Transmitter>(source, sender)?;
    if transmitter.redstone != Redstone::Ignore || transmitter.target().as_ref() != Some(target) {
        return None;
    }
    let root = crate::raw_graph(api, source, sender).ok()?;
    let controller = source.entity_snapshot(root.controller)?;
    if !direct_disk_controller(api, controller.state) {
        return None;
    }
    let [far] = root.storage_blocks.as_slice() else {
        return None;
    };
    if !direct_disk_source(&root, sender, *far) {
        return None;
    }
    let banks = crate::storage_policy::targets(api, source, &root, true)?;
    let [bank] = banks.as_slice() else {
        return None;
    };
    if bank.site != *far || !crate::disk_interface::receiver_ordinary_bank(bank) {
        return None;
    }
    let nodes = receiver_leaf(
        api,
        remote,
        target.position,
        LeafStorage::DirectDiskInterface,
    )?;
    let (&device, _) = nodes
        .iter()
        .find(|(_, node)| node.role == Role::DiskInterface)?;
    crate::disk_interface::receiver_ordinary_usage(remote, device).then_some(nodes)
}

/// Only the negotiated native source payer can include receiver-side banks.
/// In particular, a Destructor's separate item/pickup path must keep its
/// legacy topology rather than silently ignore those banks.
pub(crate) fn with_receiver_fluid_machine<R>(
    api: Runtime,
    local: World<'_>,
    device: Pos,
    role: Role,
    owned_banks: bool,
    visit: impl FnOnce(World<'_>, &crate::network::Network, WiredGrid) -> Option<R>,
) -> Option<R> {
    if !matches!(role, Role::Constructor | Role::Destructor) {
        return None;
    }
    let storage = if owned_banks {
        LeafStorage::Digital
    } else {
        LeafStorage::None
    };
    with_receiver_device_leaf(api, local, (device, role, storage), None, visit)
}

/// A direct disk owner uses its own stricter Receiver leaf, never the ordinary
/// device whitelist or a different bank-selection path.
pub(crate) fn with_receiver_disk_interface<R>(
    api: Runtime,
    local: World<'_>,
    device: Pos,
    visit: impl FnOnce(World<'_>, &crate::network::Network, WiredGrid) -> Option<R>,
) -> Option<R> {
    with_receiver_device_leaf(
        api,
        local,
        (
            device,
            Role::DiskInterface,
            LeafStorage::DirectDiskInterface,
        ),
        None,
        visit,
    )
}

fn with_receiver_device_leaf<R>(
    api: Runtime,
    local: World<'_>,
    (device, role, storage): (Pos, Role, LeafStorage),
    expected: Option<WiredGrid>,
    visit: impl FnOnce(World<'_>, &crate::network::Network, WiredGrid) -> Option<R>,
) -> Option<R> {
    let direct_disk = role == Role::DiskInterface && storage == LeafStorage::DirectDiskInterface;
    if (storage == LeafStorage::DirectDiskInterface && !direct_disk)
        || (!direct_disk
            && !matches!(
                role,
                Role::Grid
                    | Role::CraftingGrid
                    | Role::Importer
                    | Role::Exporter
                    | Role::Constructor
                    | Role::Detector
                    | Role::Destructor
                    | Role::Wireless
            ))
    {
        return None;
    }
    let dimension = local.dimension_id()?;
    if !SITES
        .lock()
        .ok()?
        .iter()
        .any(|(name, sites)| name != dimension && !sites.is_empty())
    {
        return None;
    }
    let (nodes, controller) =
        crate::network::component(|at| crate::loaded_node(api, local, at), device, &[]).ok()?;
    if controller.is_some() || nodes.get(&device)?.role != role {
        return None;
    }
    let mut receivers = nodes
        .iter()
        .filter_map(|(&at, node)| (node.role == Role::NetworkReceiver).then_some(at));
    let receiver = receivers.next()?;
    if receivers.next().is_some() {
        return None;
    }
    let security = if matches!(
        storage,
        LeafStorage::SecuredWireless | LeafStorage::SecuredMonitor
    ) {
        if role != Role::Wireless
            || !secured_wireless_available()
            || (storage == LeafStorage::SecuredMonitor && !secured_monitor_available())
        {
            return None;
        }
        let leaf = secured_wireless::leaf(api, local, receiver)?;
        if leaf.antenna != device {
            return None;
        }
        Some(leaf.security)
    } else {
        receiver_leaf(api, local, receiver, storage)?;
        None
    };
    let target = Location {
        dimension: dimension.into(),
        position: receiver,
    };
    let receiver_incarnation = local.entity_snapshot(receiver)?.incarnation;
    let worlds = moddedmc_api::content::loaded_worlds::require().ok()?;
    let (source, sender) = find_sender(api, &target)?;
    let source_name = source.name()?;
    if source_name == dimension {
        return None;
    }
    worlds.with_world(&source_name, |world| {
        if live_target(api, world, sender).as_ref() != Some(&target) {
            return None;
        }
        let net = crate::graph(api, world, sender).ok()?;
        let monitor_provider = if storage == LeafStorage::SecuredMonitor {
            let provider = secured_wireless::monitor_source_root(api, world, &net, sender)?;
            let raw = crate::raw_graph(api, world, net.controller).ok()?;
            if secured_wireless::monitor_source_root(api, world, &raw, sender) != Some(provider) {
                return None;
            }
            Some((provider, world.entity_snapshot(provider)?.incarnation))
        } else {
            if security.is_some() && !secured_wireless::source_root(api, world, &net, sender) {
                return None;
            }
            None
        };
        let link = WiredGrid {
            source,
            sender,
            sender_incarnation: world.entity_snapshot(sender)?.incarnation,
            receiver,
            receiver_world: WorldKey::find(dimension)?,
            receiver_incarnation,
            controller: net.controller,
            controller_incarnation: world.entity_snapshot(net.controller)?.incarnation,
            device_role: role,
            leaf_storage: storage,
            security,
            monitor_provider,
        };
        if expected.is_some_and(|bound| bound != link) {
            return None;
        }
        visit(world, &net, link)
    })?
}

#[derive(Clone, Copy)]
pub(crate) struct Outbound {
    sender: Pos,
    controller: Pos,
    controller_incarnation: u64,
    world: WorldKey,
    receiver: Pos,
    sender_incarnation: u64,
    receiver_incarnation: u64,
    storage: LeafStorage,
}

pub(crate) struct OutboundTarget {
    pub link: Outbound,
    pub target: crate::storage_policy::Target,
}

pub(crate) struct OutboundExternal {
    pub link: Outbound,
    pub endpoint: crate::transfer::Endpoint,
    pub policy: crate::transfer::External,
}

#[derive(Default)]
pub(crate) struct OutboundStock {
    pub digital: Vec<OutboundTarget>,
    pub external: Vec<OutboundExternal>,
}

impl OutboundStock {
    pub fn needs_registered_view(&self) -> bool {
        self.external.iter().any(|target| {
            target
                .link
                .observe(|world| world.entity_snapshot(target.endpoint.pos).is_some())
                == Some(true)
        })
    }
}

/// The machine may be beside the powered Controller or at its exact Receiver.
#[derive(Clone, Copy)]
pub(crate) enum MachineLink {
    Outbound(Outbound),
    Upstream {
        device: Pos,
        role: Role,
        link: WiredGrid,
    },
}

impl MachineLink {
    pub fn observe<R>(self, visit: impl FnOnce(World<'_>) -> R) -> Option<R> {
        match self {
            Self::Outbound(link) => link.observe(visit),
            Self::Upstream { link, .. } => moddedmc_api::content::loaded_worlds::require()
                .ok()?
                .with_world(&link.source.name()?, visit),
        }
    }

    pub fn with_target<R>(
        self,
        api: Runtime,
        local: World<'_>,
        target: Pos,
        visit: impl FnOnce(World<'_>) -> Option<R>,
    ) -> Option<R> {
        match self {
            Self::Outbound(link) => link.with_target(api, local, target, visit),
            Self::Upstream { device, role, link } => {
                with_receiver_device(api, local, device, role, Some(link), |world, net, _| {
                    if !net
                        .nodes
                        .get(&target)
                        .is_some_and(|node| matches!(node.role, Role::Drive | Role::Storage))
                    {
                        return None;
                    }
                    visit(world)
                })
            }
        }
    }
}

impl Outbound {
    /// Read the world of an already-discovered target; writes use with_target.
    pub fn observe<R>(self, visit: impl FnOnce(World<'_>) -> R) -> Option<R> {
        moddedmc_api::content::loaded_worlds::require()
            .ok()?
            .with_world(&self.world.name()?, visit)
    }

    /// Check the same paid card and receiver again before handing off a cell.
    pub fn with_target<R>(
        self,
        api: Runtime,
        local: World<'_>,
        target: Pos,
        visit: impl FnOnce(World<'_>) -> Option<R>,
    ) -> Option<R> {
        self.with_leaf(api, local, |world, nodes| {
            if !nodes
                .get(&target)
                .is_some_and(|node| matches!(node.role, Role::Drive | Role::Storage))
            {
                return None;
            }
            visit(world)
        })
    }

    pub(crate) fn with_external<R>(
        self,
        api: Runtime,
        local: World<'_>,
        target: crate::transfer::Endpoint,
        insert: bool,
        visit: impl FnOnce(World<'_>, &crate::transfer::External) -> Option<R>,
    ) -> Option<R> {
        if !matches!(self.storage, LeafStorage::ItemGrid) {
            return None;
        }
        self.with_leaf(api, local, |world, nodes| {
            let policy = leaf_external(world, &nodes, insert)
                .into_iter()
                .find(|(endpoint, _)| *endpoint == target)?
                .1;
            visit(world, &policy)
        })
    }

    fn with_leaf<R>(
        self,
        api: Runtime,
        local: World<'_>,
        visit: impl FnOnce(World<'_>, HashMap<Pos, crate::network::Node>) -> Option<R>,
    ) -> Option<R> {
        let name = self.world.name()?;
        let source = Location {
            dimension: local.dimension_id()?.into(),
            position: self.sender,
        };
        let destination = Location {
            dimension: name.clone(),
            position: self.receiver,
        };
        if local.entity_snapshot(self.sender)?.incarnation != self.sender_incarnation
            || live_target(api, local, self.sender).as_ref() != Some(&destination)
            || !only_sender(api, &source, &destination)
            || !local
                .entity_snapshot(self.controller)
                .is_some_and(|before| before.incarnation == self.controller_incarnation)
            || !crate::graph(api, local, self.sender)
                .is_ok_and(|net| net.controller == self.controller)
        {
            return None;
        }
        moddedmc_api::content::loaded_worlds::require()
            .ok()?
            .with_world(&name, |remote| {
                if remote.entity_snapshot(self.receiver)?.incarnation != self.receiver_incarnation {
                    return None;
                }
                let nodes = receiver_leaf(api, remote, self.receiver, self.storage)?;
                visit(remote, nodes)
            })?
    }
}

/// Only owned Drive/Storage cells on loaded, receiver-only outbound leaves.
/// Access-only Grid wiring stays separate; onward links and a second Controller are refused.
pub(crate) fn outbound_targets(
    api: Runtime,
    local: World<'_>,
    net: &crate::network::Network,
) -> Option<Vec<OutboundTarget>> {
    Some(outbound_stock(api, local, net, LeafStorage::Digital, false)?.digital)
}

pub(crate) fn outbound_grid_stock(
    api: Runtime,
    local: World<'_>,
    net: &crate::network::Network,
    insert: bool,
) -> Option<OutboundStock> {
    outbound_stock(api, local, net, LeafStorage::ItemGrid, insert)
}

fn leaf_external(
    world: World<'_>,
    nodes: &HashMap<Pos, crate::network::Node>,
    insert: bool,
) -> Vec<(crate::transfer::Endpoint, crate::transfer::External)> {
    crate::transfer::external_connections_at(
        world,
        nodes
            .iter()
            .filter(|(_, node)| node.role == Role::External)
            .map(|(&pos, node)| (pos, node.face)),
        insert,
    )
}

fn outbound_stock(
    api: Runtime,
    local: World<'_>,
    net: &crate::network::Network,
    scope: LeafStorage,
    insert: bool,
) -> Option<OutboundStock> {
    let dimension = local.dimension_id()?;
    let mut senders: Vec<_> = net
        .nodes
        .iter()
        .filter_map(|(&site, node)| (node.role == Role::NetworkTransmitter).then_some(site))
        .collect();
    if senders.is_empty() {
        return Some(OutboundStock::default());
    }
    senders.sort_by_key(|at| (at.x, at.y, at.z));
    let worlds = moddedmc_api::content::loaded_worlds::require().ok()?;
    let controller_incarnation = local.entity_snapshot(net.controller)?.incarnation;
    let mut stock = OutboundStock::default();
    for sender in senders {
        let Some(destination) =
            live_target(api, local, sender).filter(|at| at.dimension != dimension)
        else {
            continue;
        };
        let Some(world) = WorldKey::find(&destination.dimension) else {
            continue;
        };
        if !only_sender(
            api,
            &Location {
                dimension: dimension.into(),
                position: sender,
            },
            &destination,
        ) {
            continue;
        }
        let Some(sender_entity) = local.entity_snapshot(sender) else {
            continue;
        };
        let read = worlds.with_world(&destination.dimension, |remote| {
            let Some(nodes) = receiver_leaf(api, remote, destination.position, scope) else {
                return Some(());
            };
            let link = Outbound {
                sender,
                controller: net.controller,
                controller_incarnation,
                world,
                receiver: destination.position,
                sender_incarnation: sender_entity.incarnation,
                receiver_incarnation: remote.entity_snapshot(destination.position)?.incarnation,
                storage: scope,
            };
            if matches!(scope, LeafStorage::ItemGrid) {
                stock
                    .external
                    .extend(leaf_external(remote, &nodes, insert).into_iter().map(
                        |(endpoint, policy)| OutboundExternal {
                            link,
                            endpoint,
                            policy,
                        },
                    ));
            }
            stock
                .digital
                .extend(collect_leaf_targets(api, remote, nodes, link)?);
            (stock.digital.len() + stock.external.len() <= crate::network::LIMIT).then_some(())
        });
        if matches!(read, Some(None)) {
            return None;
        }
    }
    // Two isolated Receivers can face the same physical inventory. Its stock
    // appears only once, through the highest-priority live External Storage.
    stock
        .external
        .sort_by_key(|target| std::cmp::Reverse(target.policy.priority(insert)));
    let mut seen = HashSet::new();
    stock
        .external
        .retain(|target| seen.insert((target.link.world, target.endpoint.pos)));
    Some(stock)
}

fn collect_leaf_targets(
    api: Runtime,
    world: World<'_>,
    nodes: HashMap<Pos, crate::network::Node>,
    link: Outbound,
) -> Option<Vec<OutboundTarget>> {
    let mut sites = nodes
        .into_iter()
        .filter(|(_, node)| matches!(node.role, Role::Drive | Role::Storage))
        .collect::<Vec<_>>();
    sites.sort_by_key(|(at, node)| (node.role != Role::Drive, at.x, at.y, at.z));
    sites
        .into_iter()
        .map(|(site, node)| {
            let tier = match node.role {
                Role::Drive => None,
                Role::Storage => Some(crate::storage_block_tier(api, world, site)?),
                _ => return None,
            };
            Some(OutboundTarget {
                link,
                target: crate::storage_policy::Target::at(world, site, tier)?,
            })
        })
        .collect()
}

/// Follow the actual card into the named world, never the corresponding local
/// coordinate. Data mutations still belong to the validated local Controller.
pub fn local_access_network(
    api: Runtime,
    world: World<'_>,
    foreign: WorldKey,
    anchor: Pos,
) -> Option<crate::network::Network> {
    let local = world.dimension_id()?;
    let name = foreign.name()?;
    let worlds = moddedmc_api::content::loaded_worlds::require().ok()?;
    let mut root = None;
    for site in transmitters(local) {
        let Some(target) = live_target(api, world, site).filter(|t| t.dimension == name) else {
            continue;
        };
        if !worlds
            .with_world(&name, |other| {
                access_branch(api, other, target.position)
                    .is_some_and(|nodes| nodes.contains_key(&anchor))
            })
            .unwrap_or(false)
        {
            continue;
        }
        if !only_sender(
            api,
            &Location {
                dimension: local.to_owned(),
                position: site,
            },
            &target,
        ) {
            return None;
        }
        let network = crate::graph(api, world, site).ok()?;
        if root.replace(network).is_some() {
            return None;
        }
    }
    root
}

/// A paid Receiver can lend a real local Wireless Transmitter to its remote
/// Controller. Start from the item's bound anchor in the actual named world;
/// only a direct, unambiguous sender of that anchor's powered root can fund it.
pub(crate) fn receiver_wireless(
    api: Runtime,
    local: World<'_>,
    foreign: WorldKey,
    anchor: Pos,
    player: [f64; 3],
) -> Option<(Pos, WiredGrid)> {
    let local_name = local.dimension_id()?;
    let source_name = foreign.name()?;
    if local_name == source_name {
        return None;
    }
    let worlds = moddedmc_api::content::loaded_worlds::require().ok()?;
    let (controller, mut candidates) = worlds.with_world(&source_name, |source| {
        // Resolve an actual network device, not an unloaded/equal-coordinate
        // placeholder or a stale position elsewhere on the old root.
        let root = crate::graph(api, source, anchor).ok()?;
        let mut candidates = Vec::new();
        for (&sender, _) in root
            .nodes
            .iter()
            .filter(|(_, node)| node.role == Role::NetworkTransmitter)
        {
            let Some(target) =
                live_target(api, source, sender).filter(|t| t.dimension == local_name)
            else {
                continue;
            };
            let (nodes, leaf) = if let Some(nodes) =
                receiver_leaf(api, local, target.position, LeafStorage::ItemGrid)
            {
                (nodes, LeafStorage::ItemGrid)
            } else if secured_wireless_available()
                && secured_wireless::source_root(api, source, &root, sender)
                && let Some(leaf) = secured_wireless::leaf(api, local, target.position)
            {
                (leaf.nodes, LeafStorage::SecuredWireless)
            } else {
                continue;
            };
            candidates.extend(nodes.into_iter().filter_map(|(at, node)| {
                (node.role == Role::Wireless
                    && crate::wireless::load(local, at)
                        .is_some_and(|antenna| antenna.allows_player(local, at, player)))
                .then_some((at, leaf))
            }));
        }
        Some((root.controller, candidates))
    })??;
    candidates.sort_by_key(|(p, _)| (p.x, p.y, p.z));
    candidates.dedup();
    candidates.into_iter().find_map(|(site, leaf)| {
        with_receiver_device_leaf(
            api,
            local,
            (site, Role::Wireless, leaf),
            None,
            |source, root, link| {
                (foreign.matches(source.dimension_id()?) && root.controller == controller)
                    .then_some((site, link))
            },
        )
    })
}

pub(crate) fn secured_wireless_available() -> bool {
    moddedmc_api::containers::require_linked_catalogue_cohort().is_ok()
}

pub(crate) fn secured_monitor_available() -> bool {
    secured_wireless_available()
        && moddedmc_api::player_transactions::require_linked_managed_slot_edit_v2().is_ok()
}

pub(crate) enum SecuredMonitorAccess {
    Missing,
    Refused,
    Available(Pos, WiredGrid),
}

/// Recognize an actual protected branch even before reading its policy or
/// considering its energy budget. A recognized but unavailable protected
/// route must not become a charged ordinary inactive opening.
fn has_receiver_policy(api: Runtime, local: World<'_>, receiver: Pos) -> bool {
    crate::current_block(api, local, receiver, Role::NetworkReceiver)
        && ((0..6)
            .filter_map(|face| crate::network::neighbor(receiver, face))
            .any(|at| crate::current_block(api, local, at, Role::SecurityManager))
            || crate::network::component(|at| crate::loaded_node(api, local, at), receiver, &[])
                .is_ok_and(|(nodes, _)| {
                    nodes
                        .values()
                        .any(|node| node.role == Role::SecurityManager)
                }))
}

/// Narrow separate route for the charged ordinary Monitor; the existing
/// protected Grid discovery and ordinary receiver routes are untouched.
pub(crate) fn secured_monitor_wireless(
    api: Runtime,
    local: World<'_>,
    foreign: WorldKey,
    anchor: Pos,
    player: [f64; 3],
) -> SecuredMonitorAccess {
    let (Some(local_name), Some(source_name), Ok(worlds)) = (
        local.dimension_id(),
        foreign.name(),
        moddedmc_api::content::loaded_worlds::require(),
    ) else {
        return SecuredMonitorAccess::Missing;
    };
    if local_name == source_name {
        return SecuredMonitorAccess::Missing;
    }
    let candidate = worlds.with_world(&source_name, |source| {
        let raw = crate::raw_graph(api, source, anchor);
        // Even an invalid/unloaded root may still have its actual direct
        // sender and protected receiver visibly present at a bound Controller.
        let senders = raw.as_ref().map_or_else(
            |_| {
                if !crate::current_block(api, source, anchor, Role::Controller) {
                    return Vec::new();
                }
                (0..6)
                    .filter_map(|face| crate::network::neighbor(anchor, face))
                    .filter(|&at| crate::current_block(api, source, at, Role::NetworkTransmitter))
                    .collect()
            },
            |net| {
                net.nodes
                    .iter()
                    .filter_map(|(&at, node)| (node.role == Role::NetworkTransmitter).then_some(at))
                    .collect()
            },
        );
        let mut recognized = None;
        for sender in senders {
            let Some(target) = settings::load::<Transmitter>(source, sender)
                .and_then(|transmitter| transmitter.target())
                .filter(|target| target.dimension == local_name)
            else {
                continue;
            };
            if has_receiver_policy(api, local, target.position)
                && recognized.replace((sender, target)).is_some()
            {
                return Err(());
            }
        }
        let Some((sender, target)) = recognized else {
            return Ok(None);
        };
        if !secured_monitor_available()
            || live_target(api, source, sender).as_ref() != Some(&target)
            || !only_sender(
                api,
                &Location {
                    dimension: source_name.clone(),
                    position: sender,
                },
                &target,
            )
        {
            return Err(());
        }
        let raw = raw.map_err(|_| ())?;
        let provider = secured_wireless::monitor_source_root(api, source, &raw, sender).ok_or(())?;
        let active = crate::graph(api, source, anchor).map_err(|_| ())?;
        if secured_wireless::monitor_source_root(api, source, &active, sender) != Some(provider) {
            return Err(());
        }
        let leaf = secured_wireless::leaf(api, local, target.position).ok_or(())?;
        if !crate::wireless::load(local, leaf.antenna)
            .is_some_and(|antenna| antenna.allows_player(local, leaf.antenna, player))
        {
            return Err(());
        }
        Ok(Some((leaf.antenna, raw.controller)))
    });
    match candidate {
        Some(Ok(Some((site, controller)))) => with_receiver_device_leaf(
            api,
            local,
            (site, Role::Wireless, LeafStorage::SecuredMonitor),
            None,
            |source, root, link| {
                (foreign.matches(source.dimension_id()?) && root.controller == controller)
                    .then_some(SecuredMonitorAccess::Available(site, link))
            },
        )
        .unwrap_or(SecuredMonitorAccess::Refused),
        Some(Err(())) => SecuredMonitorAccess::Refused,
        _ => SecuredMonitorAccess::Missing,
    }
}

pub(crate) fn forwarded_security(
    api: Runtime,
    world: World<'_>,
    root: &crate::network::Network,
) -> Option<Vec<crate::security_manager::Manager>> {
    secured_wireless::forwarded_policies(api, world, root)
}

pub(crate) enum ReceiverSecurity {
    Unmanaged,
    Refused,
    Connected(Box<crate::security_manager::Manager>),
}

pub(crate) fn receiver_security(api: Runtime, world: World<'_>, site: Pos) -> ReceiverSecurity {
    let Ok((nodes, _)) =
        crate::network::component(|at| crate::loaded_node(api, world, at), site, &[])
    else {
        return ReceiverSecurity::Refused;
    };
    let mut receivers = nodes
        .iter()
        .filter_map(|(&at, node)| (node.role == Role::NetworkReceiver).then_some(at));
    let Some(receiver) = receivers.next() else {
        return ReceiverSecurity::Unmanaged;
    };
    if !nodes
        .values()
        .any(|node| node.role == Role::SecurityManager)
    {
        return ReceiverSecurity::Unmanaged;
    }
    if receivers.next().is_some() {
        return ReceiverSecurity::Refused;
    }
    let Some(leaf) = secured_wireless::leaf(api, world, receiver) else {
        return ReceiverSecurity::Refused;
    };
    with_receiver_device_leaf(
        api,
        world,
        (leaf.antenna, Role::Wireless, LeafStorage::SecuredWireless),
        None,
        |_, _, bound| bound.security?.policy(api, world),
    )
    .map_or(ReceiverSecurity::Refused, |manager| {
        ReceiverSecurity::Connected(Box::new(manager))
    })
}

/// Budget the attached devices on the paying Controller, not on an
/// imaginary Controller at the same coordinate in the other dimension.
pub fn remote_usage(api: Runtime, world: World<'_>, site: Pos, target: &Location) -> Option<i64> {
    let local = world.dimension_id()?;
    if target.dimension == local
        || !only_sender(
            api,
            &Location {
                dimension: local.to_owned(),
                position: site,
            },
            target,
        )
    {
        return None;
    }
    let direct = moddedmc_api::content::loaded_worlds::require()
        .ok()?
        .with_world(&target.dimension, |other| {
            let nodes = receiver_leaf(api, other, target.position, LeafStorage::ItemGrid)
                .or_else(|| direct_disk_usage_leaf(api, world, site, other, target))
                .or_else(|| {
                    if !secured_wireless_available() {
                        return None;
                    }
                    let root = crate::raw_graph(api, world, site).ok()?;
                    (secured_wireless::source_root(api, world, &root, site)
                        || (secured_monitor_available()
                            && secured_wireless::monitor_source_root(api, world, &root, site)
                                .is_some()))
                    .then(|| {
                        secured_wireless::leaf(api, other, target.position).map(|leaf| leaf.nodes)
                    })
                    .flatten()
                })?;
            // Physical storage and the other Receiver devices draw from the
            // powered Controller too; a disabled provider does not erase
            // the rest of the branch's demand.
            Some(
                nodes
                    .into_iter()
                    .filter_map(|(pos, node)| {
                        crate::energy::device_usage(api, other, pos, node.role)
                    })
                    .fold(0i64, i64::saturating_add),
            )
        })?;
    direct.or_else(|| relayed::forward_usage(api, world, site, target))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub dimension: String,
    pub position: Pos,
}

impl Location {
    fn decode(item: &Stack) -> Option<Self> {
        if item.id != CARD || item.count != 1 {
            return None;
        }
        let Value::Compound(components) = item.key.get("components")? else {
            return None;
        };
        let Value::Compound(data) = components.get("minecraft:custom_data")? else {
            return None;
        };
        let Value::Compound(location) = data.get(LOCATION)? else {
            return None;
        };
        let (
            Some(Value::String(dimension)),
            Some(Value::Int(x)),
            Some(Value::Int(y)),
            Some(Value::Int(z)),
        ) = (
            location.get("dimension"),
            location.get("x"),
            location.get("y"),
            location.get("z"),
        )
        else {
            return None;
        };
        if !dimension.contains(':') || dimension.len() > 256 {
            return None;
        }
        Some(Self {
            dimension: dimension.clone(),
            position: Pos {
                x: *x,
                y: *y,
                z: *z,
            },
        })
    }

    fn bind(&self, item: &Stack) -> Option<Vec<u8>> {
        if item.id != CARD || item.count != 1 {
            return None;
        }
        let mut root = item.key.clone();
        root.insert("count".into(), Value::Int(1));
        let Value::Compound(components) = root
            .entry("components".into())
            .or_insert_with(|| Value::Compound(Compound::new()))
        else {
            return None;
        };
        let Value::Compound(data) = components
            .entry("minecraft:custom_data".into())
            .or_insert_with(|| Value::Compound(Compound::new()))
        else {
            return None;
        };
        data.insert(
            LOCATION.into(),
            Value::Compound(Compound::from([
                ("dimension".into(), Value::String(self.dimension.clone())),
                ("x".into(), Value::Int(self.position.x)),
                ("y".into(), Value::Int(self.position.y)),
                ("z".into(), Value::Int(self.position.z)),
            ])),
        );
        let bytes = fastnbt::to_bytes(&root).ok()?;
        (bytes.len() <= moddedmc_api::abi::MAX_STACK_BYTES).then_some(bytes)
    }
}

#[derive(Default)]
pub struct Transmitter {
    card: Option<Stack>,
    pub redstone: Redstone,
}

impl Settings for Transmitter {
    fn decode(root: &Compound) -> Option<Self> {
        let Some(raw) = root.get(KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(raw) = raw else {
            return None;
        };
        let redstone = match raw.get("redstone") {
            None => Redstone::Ignore,
            Some(Value::Byte(id)) => Redstone::from_id(*id)?,
            _ => return None,
        };
        let card = match raw.get("card") {
            None => None,
            Some(Value::Compound(data)) => {
                let item = Stack::parse(&fastnbt::to_bytes(data).ok()?)?;
                Location::decode(&item)?;
                Some(item)
            }
            _ => return None,
        };
        Some(Self { card, redstone })
    }

    fn encode(&self, root: &mut Compound) -> Option<()> {
        let mut raw = Compound::from([("redstone".into(), Value::Byte(self.redstone.id()))]);
        if let Some(card) = &self.card {
            Location::decode(card)?;
            raw.insert(
                "card".into(),
                Value::Compound(fastnbt::from_bytes(&card.raw).ok()?),
            );
        }
        root.insert(KEY.into(), Value::Compound(raw));
        Some(())
    }
}

impl Transmitter {
    /// Configuration cards copy the redstone setting, never the paid network card.
    pub(crate) fn copy_configuration(root: &Compound, destination: &mut Compound) -> Option<()> {
        Self {
            redstone: Self::decode(root)?.redstone,
            ..Self::default()
        }
        .encode(destination)
    }

    pub fn target(&self) -> Option<Location> {
        Location::decode(self.card.as_ref()?)
    }
}

/// The released block's status depends on its own activeness and membership
/// of the bound receiver in the usable network, not simply its existence.
fn status(api: Runtime, world: World<'_>, site: Pos, config: &Transmitter) -> Status {
    if !config.redstone.active(world.has_neighbor_signal(site)) {
        return Status::Inactive;
    }
    let network = match crate::graph(api, world, site) {
        Ok(network) => network,
        Err(crate::network::Error::MissingController)
            if relayed::transmitter_active(api, world, site) =>
        {
            return Status::Active;
        }
        Err(_) => return Status::Inactive,
    };
    if config.target().is_some_and(|location| {
        if world.dimension_id() == Some(location.dimension.as_str()) {
            network
                .nodes
                .get(&location.position)
                .is_some_and(|node| node.role == Role::NetworkReceiver)
        } else {
            remote_usage(api, world, site, &location).is_some()
        }
    }) {
        Status::Active
    } else {
        Status::Error
    }
}

pub fn refresh(api: Runtime, world: World<'_>, site: Pos, current: u32, id: &str) {
    let config = settings::load::<Transmitter>(world, site);
    let status = config
        .as_ref()
        .map_or(Status::Inactive, |config| status(api, world, site, config));
    if let Some(next) = blocks::transmitter_state(api.content, id, status)
        && next != current
    {
        world.compare_state(site, current, next);
    }
    if HAS_VIEWS.load(Ordering::Acquire)
        && let Some(config) = config
    {
        publish(api, world, site, &config, status);
    }
}

pub fn use_on(ctx: &mut UseOnBlock<'_>) -> UseResult {
    let Some(api) = crate::RUNTIME.get().copied() else {
        return UseResult::Consume;
    };
    let Some(snapshot) = ctx.world.entity_snapshot(ctx.position) else {
        return UseResult::Consume;
    };
    let Some(node) = blocks::node(api.content, snapshot.state) else {
        return UseResult::Consume;
    };
    if node.role == Role::NetworkTransmitter {
        return UseResult::Pass;
    }
    if node.role != Role::NetworkReceiver {
        return UseResult::Consume;
    }
    let Some(player) = ctx.player.and_then(|entity| entity.as_player()) else {
        return UseResult::Consume;
    };
    if !crate::security_manager::can_open(api, ctx.world, ctx.position, node.role, &player) {
        return UseResult::Consume;
    }
    let Some(dimension) = ctx.world.dimension_id() else {
        return UseResult::Consume;
    };
    let location = Location {
        dimension: dimension.to_owned(),
        position: ctx.position,
    };
    let bytes = ctx
        .stack
        .read()
        .as_deref()
        .and_then(Stack::parse)
        .and_then(|item| location.bind(&item));
    if bytes.is_some_and(|bytes| ctx.stack.write(&bytes)) {
        ctx.action_bar(&format!(
            "Network Card bound to {}, {}, {} ({dimension})",
            ctx.position.x, ctx.position.y, ctx.position.z
        ));
    }
    UseResult::Consume
}

pub fn use_item(ctx: &mut UseItem<'_>) -> UseResult {
    if !ctx.sneaking() {
        return UseResult::Pass;
    }
    if Stack::of(CARD).is_some_and(|item| ctx.stack.write(&item.raw)) {
        if let Some(player) = ctx.player.and_then(|entity| entity.as_player()) {
            player.action_bar("Network Card unbound");
        }
        UseResult::Consume
    } else {
        UseResult::Fail
    }
}

pub fn use_block(
    api: Runtime,
    ctx: &mut UseBlock<'_>,
    player: &Player<'_>,
    held: Option<&Stack>,
) -> BlockUseResult {
    if let Some(item) = held {
        if item.id != CARD {
            return BlockUseResult::TryEmptyHand;
        }
        let prepared = settings::prepare::<Transmitter, _>(ctx.world, ctx.position, |state| {
            Location::decode(item)?;
            if state.card.is_some() {
                return None;
            }
            state.card = Some(item.clone());
            Some(())
        });
        if prepared.is_some_and(|(before, replacement, ())| {
            player_storage::debit_held(api, ctx, item, 1, ctx.position, &before, &replacement)
        }) {
            ctx.action_bar("Network Card installed");
        } else {
            ctx.action_bar("Network Card unbound, transmitter full or inventory changed");
        }
        return BlockUseResult::Success;
    }
    let _ = crate::show(player, ctx.world, ctx.position, 0, crate::Opened::AtBlock);
    BlockUseResult::Success
}

pub fn render(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
) -> Option<String> {
    let state = settings::load::<Transmitter>(world, site)?;
    let activeness = status(api, world, site, &state);
    let message = status_text(world, site, &state, activeness)?;
    fill_slots(&state, activeness, &message, slots, controls)?;
    Some(message)
}

fn status_text(world: World<'_>, site: Pos, state: &Transmitter, active: Status) -> Option<String> {
    if active == Status::Inactive {
        return Some("Inactive".into());
    }
    let Some(card) = &state.card else {
        return Some("Missing Network Card".into());
    };
    if active == Status::Error {
        return Some("Unreachable".into());
    }
    let location = Location::decode(card)?;
    let pos = location.position;
    if world.dimension_id() == Some(location.dimension.as_str()) {
        // NetworkReceiverKey.getDistance truncates the Euclidean distance.
        let distance = ((f64::from(pos.x) - f64::from(site.x)).powi(2)
            + (f64::from(pos.y) - f64::from(site.y)).powi(2)
            + (f64::from(pos.z) - f64::from(site.z)).powi(2))
        .sqrt() as i32;
        Some(format!("{distance} block(s)"))
    } else {
        let name = match location.dimension.as_str() {
            "minecraft:overworld" => "Overworld".to_owned(),
            "minecraft:the_nether" => "The Nether".to_owned(),
            "minecraft:the_end" => "The End".to_owned(),
            other => format!("dimension.{}", other.replace(':', ".")),
        };
        Some(name)
    }
}

fn fill_slots(
    state: &Transmitter,
    active: Status,
    message: &str,
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
) -> Option<()> {
    if let Some(card) = &state.card {
        let location = Location::decode(card)?;
        let pos = location.position;
        let label = format!("{}, {}, {} ({})", pos.x, pos.y, pos.z, location.dimension);
        slots[0] = decorated(card, Some(&label), &[], false);
        controls.push(Control {
            slot: 0,
            tag: EJECT,
        });
    }
    let icon = match active {
        Status::Active => "minecraft:lime_stained_glass_pane",
        Status::Error => "minecraft:red_stained_glass_pane",
        Status::Inactive => "minecraft:gray_stained_glass_pane",
    };
    slots[STATUS_SLOT] =
        Stack::of(icon).and_then(|icon| decorated(&icon, Some(message), &[], false));
    slots[49] = Stack::of(state.redstone.icon())
        .and_then(|icon| decorated(&icon, Some(state.redstone.name()), &[], false));
    controls.push(Control {
        slot: 49,
        tag: REDSTONE,
    });
    Some(())
}

pub(crate) fn present(
    player: &Player<'_>,
    kind: MenuKind,
    id: u64,
    message: &str,
    controls: &[Control],
) {
    let Ok(screens) = native_screen::require() else {
        return;
    };
    if !screens.available(player) {
        return;
    }
    let slot = |index, x, y| Slot {
        index,
        role: if controls.iter().any(|control| control.slot == index) {
            ScreenRole::Control
        } else {
            ScreenRole::Display
        },
        x,
        y,
    };
    let slots = [
        slot(0, 80, 53),
        slot(STATUS_SLOT as u8, 102, 53),
        slot(49, 8, 53),
    ];
    screens.show(
        player,
        kind,
        id,
        Layout {
            width: 176,
            height: 172,
            inventory: [8, 90, 148],
            slots: &slots,
        },
        State {
            text: message,
            ..State::default()
        },
    );
}

fn publish(api: Runtime, world: World<'_>, site: Pos, config: &Transmitter, active: Status) {
    let (Some(dim), Some(message)) = (
        world.dimension_id(),
        status_text(world, site, config, active),
    ) else {
        return;
    };
    let views = {
        let Ok(all) = crate::SESSIONS.lock() else {
            return;
        };
        all.iter()
            .filter(|(_, view)| {
                view.site == site
                    && view.dimension == dim
                    && view
                        .bridge_status
                        .as_ref()
                        .is_some_and(|old| old != &message)
            })
            .map(|(id, view)| (*id, view.clone()))
            .collect::<Vec<_>>()
    };
    if views.is_empty() {
        return;
    }
    let (Some(snapshot), mut slots) = (world.entity_snapshot(site), vec![None; crate::MENU_SLOTS])
    else {
        return;
    };
    if fill_slots(config, active, &message, &mut slots, &mut Vec::new()).is_none() {
        return;
    }
    for (id, view) in views {
        let Some(actor) = view.text_player else {
            continue;
        };
        if snapshot.incarnation != view.incarnation
            || !blocks::same_view_state(api.content, view.state, snapshot.state)
            || !crate::same_view(view.block, &view.snapshot, &snapshot.nbt)
        {
            continue;
        }
        let sent = api.entities.with_entity(world, actor, |entity| {
            let Some(player) = entity.as_player() else {
                return false;
            };
            if !view.can_interact(api, world, &player)
                || !crate::security_manager::can_open(api, world, site, view.block, &player)
            {
                return false;
            }
            if !api.managed.mutate(
                world,
                api.matrix_kind,
                id,
                &crate::monitor::access(),
                &slots,
                || {
                    world.entity_snapshot(site).is_some_and(|live| {
                        live.incarnation == snapshot.incarnation
                            && live.state == snapshot.state
                            && crate::same_view(view.block, &snapshot.nbt, &live.nbt)
                    })
                },
            ) {
                return false;
            }
            if let Ok(screens) = native_screen::require()
                && let Some((panel, context)) = screens.context(&player, api.matrix_kind, id)
                && context == id.to_le_bytes()
            {
                screens.update(
                    &player,
                    panel,
                    State {
                        text: &message,
                        ..State::default()
                    },
                );
            }
            true
        }) == Some(true);
        if sent
            && let Ok(mut all) = crate::SESSIONS.lock()
            && let Some(current) = all.get_mut(&id)
        {
            current.bridge_status = Some(message.clone());
        }
    }
}

pub fn menu_action(api: Runtime, ctx: &Action<'_>, site: Pos) -> bool {
    if ctx.tag == REDSTONE {
        return settings::update::<Transmitter>(ctx.world, site, |state| {
            state.redstone = state.redstone.next();
            true
        });
    }
    if ctx.tag != EJECT {
        return false;
    }
    let Some((before, replacement, card)) =
        settings::prepare::<Transmitter, _>(ctx.world, site, |state| state.card.take())
    else {
        return false;
    };
    player_storage::receive(
        api,
        &ctx.player,
        ctx.world,
        site,
        &before,
        &replacement,
        &card.raw,
    )
}

pub fn drop_card(api: Runtime, ctx: &PlayerWillDestroy<'_>) {
    let Some((before, replacement, card)) =
        settings::prepare::<Transmitter, _>(ctx.world, ctx.position, |state| state.card.take())
    else {
        return;
    };
    if !ctx
        .world
        .compare_entity(ctx.position, &before, &replacement)
    {
        return;
    }
    if api
        .stacks
        .spawn(
            ctx.world,
            [
                f64::from(ctx.position.x) + 0.5,
                f64::from(ctx.position.y) + 0.5,
                f64::from(ctx.position.z) + 0.5,
            ],
            [0.0, 0.05, 0.0],
            &card.raw,
        )
        .is_none()
    {
        moddedmc_api::error("refinedstorage: Network Card could not be dropped");
        let _ = settings::update::<Transmitter>(ctx.world, ctx.position, |state| {
            if state.card.is_some() {
                return false;
            }
            state.card = Some(card);
            true
        });
    }
}

#[cfg(test)]
mod ordinary_wireless_order_tests {
    use super::*;
    use crate::processing::{DROPLETS_PER_MB, Sample};

    #[test]
    fn only_direct_owned_source_roles_are_admitted() {
        let sender = Pos { x: 1, y: 2, z: 3 };
        let other = Pos { x: 2, ..sender };
        assert!(ordinary_order_role(Role::Controller, other, sender));
        assert!(ordinary_order_role(Role::Storage, other, sender));
        assert!(ordinary_order_role(Role::Autocrafter, other, sender));
        assert!(ordinary_order_role(
            Role::NetworkTransmitter,
            sender,
            sender
        ));
        assert!(!ordinary_order_role(
            Role::NetworkTransmitter,
            other,
            sender
        ));
        for denied in [
            Role::NetworkReceiver,
            Role::Relay,
            Role::SecurityManager,
            Role::External,
            Role::Interface,
        ] {
            assert!(!ordinary_order_role(denied, other, sender));
        }
    }

    #[test]
    fn ordinary_wireless_processing_requires_one_plain_whole_bucket_sample() {
        let sample = |id, amount| {
            Some(Sample::Fluid {
                resource: crate::fluid_storage::Resource::vanilla(id),
                droplets: amount * DROPLETS_PER_MB,
            })
        };
        let water = sample("minecraft:water", 1000);
        assert!(ordinary_bucket_sample(&[None, water.clone(), None]));
        assert!(ordinary_bucket_sample(&[sample("minecraft:lava", 1000)]));
        assert!(!ordinary_bucket_sample(&[water.clone(), water]));
        assert!(!ordinary_bucket_sample(&[sample("minecraft:water", 999)]));
        assert!(!ordinary_bucket_sample(&[sample("create:honey", 1000)]));
        assert!(!ordinary_bucket_sample(&[None]));
    }
}
