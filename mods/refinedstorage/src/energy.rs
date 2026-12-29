//! Released Fabric Controller's receive-only external FE storage. The network
//! consumption policy is separate from the external capability.
use crate::release_saved_fields::SavedFields as Charge;
use crate::{
    RUNTIME, Runtime, autocrafting, blocks, destructor, disk,
    network::{Network, Role},
    settings::{self, Compound, Settings},
    stack::Stack,
    storage_policy, transfer, wireless,
};
use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{Content, NativeBlockDrop, NativeBlockLootResult, World},
    interaction::{BlockItemPlaced, Interaction},
    items,
    services::stationary_energy::{self, RECEIVE, StoreQuote, settlement},
};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

const DEFAULT_CAPACITY: i64 = 1000;
const CONTROLLER: &str = "refinedstorage:controller";
const CREATIVE: &str = "refinedstorage:creative_controller";
static CAPACITY: OnceLock<i64> = OnceLock::new();
static USAGE: OnceLock<Usage> = OnceLock::new();
static CONTROLLERS: LazyLock<Mutex<HashMap<String, HashSet<Pos>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_CONTROLLERS: AtomicBool = AtomicBool::new(false);

const MAX_NODE_USAGE_CACHE: usize = 4096;

#[derive(Clone)]
enum CachedUsageKind {
    Invalid,
    Fixed {
        redstone: storage_policy::Redstone,
        cost: i64,
    },
    Transmitter {
        redstone: storage_policy::Redstone,
        target: Option<crate::bridge::Location>,
    },
}

struct CachedNodeUsage {
    role: Role,
    state: u32,
    incarnation: u64,
    nbt: Vec<u8>,
    kind: CachedUsageKind,
}

static NODE_USAGE_CACHE: LazyLock<Mutex<HashMap<(usize, Pos), CachedNodeUsage>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) use crate::release_models::EnergyType as DisplayState;

impl DisplayState {
    /// ControllerNetworkNode.getState(double), from the released 3.2.1 jar.
    fn from_charge(active: bool, stored: i64, capacity: i64) -> Self {
        if !active || capacity <= 0 {
            return Self::Off;
        }
        let fraction = stored as f64 / capacity as f64;
        if fraction >= 0.4 {
            Self::On
        } else if fraction >= 0.3 {
            Self::NearlyOn
        } else if fraction >= 0.01 {
            Self::NearlyOff
        } else {
            Self::Off
        }
    }
}

/// Keys and defaults from the released Fabric ConfigImpl and DefaultEnergyUsage.
const COSTS: [(&str, &str, i64); 47] = [
    ("cable", "energyUsage", 0),
    ("importer", "energyUsage", 2),
    ("exporter", "energyUsage", 2),
    ("externalStorage", "energyUsage", 6),
    ("detector", "energyUsage", 2),
    ("grid", "energyUsage", 10),
    ("patternGrid", "energyUsage", 14),
    ("craftingGrid", "energyUsage", 14),
    ("diskDrive", "energyUsage", 10),
    ("diskDrive", "energyUsagePerDisk", 4),
    ("destructor", "energyUsage", 3),
    ("storageBlock", "oneKEnergyUsage", 2),
    ("storageBlock", "fourKEnergyUsage", 4),
    ("storageBlock", "sixteenKEnergyUsage", 6),
    ("storageBlock", "sixtyFourKEnergyUsage", 8),
    ("autocrafter", "energyUsage", 4),
    ("autocrafter", "energyUsagePerPattern", 2),
    ("autocraftingMonitor", "energyUsage", 16),
    ("wirelessTransmitter", "energyUsage", 16),
    ("upgrade", "speedUpgradeEnergyUsage", 4),
    ("upgrade", "stackUpgradeEnergyUsage", 16),
    ("upgrade", "fortune1UpgradeEnergyUsage", 10),
    ("upgrade", "fortune2UpgradeEnergyUsage", 12),
    ("upgrade", "fortune3UpgradeEnergyUsage", 14),
    ("upgrade", "silkTouchUpgradeEnergyUsage", 16),
    ("upgrade", "rangeUpgradeEnergyUsage", 8),
    ("upgrade", "creativeRangeUpgradeEnergyUsage", 0),
    ("storageBlock", "creativeEnergyUsage", 16),
    ("securityManager", "energyUsage", 16),
    ("securityCard", "energyUsage", 2),
    ("fallbackSecurityCard", "energyUsage", 4),
    ("fluidStorageBlock", "sixtyFourBEnergyUsage", 2),
    ("fluidStorageBlock", "twoHundredFiftySixBEnergyUsage", 4),
    ("fluidStorageBlock", "thousandTwentyFourBEnergyUsage", 6),
    ("fluidStorageBlock", "fourThousandNinetySixBEnergyUsage", 8),
    ("fluidStorageBlock", "creativeEnergyUsage", 16),
    ("networkReceiver", "energyUsage", 8),
    ("networkTransmitter", "energyUsage", 32),
    ("storageMonitor", "energyUsage", 4),
    ("diskInterface", "energyUsage", 6),
    ("diskInterface", "energyUsagePerDisk", 4),
    ("constructor", "energyUsage", 3),
    ("upgrade", "autocraftingUpgradeRange", 8),
    ("upgrade", "regulatorUpgradeEnergyUsage", 16),
    ("autocrafterManager", "energyUsage", 16),
    ("relay", "inputNetworkEnergyUsage", 8),
    ("iface", "energyUsage", 4),
];

struct Usage {
    required: bool,
    costs: [i64; COSTS.len()],
}

impl Default for Usage {
    fn default() -> Self {
        Self {
            required: true,
            costs: COSTS.map(|(_, _, default)| default),
        }
    }
}

impl Usage {
    fn parse(text: &str) -> Result<Self, String> {
        let root: toml::Value = toml::from_str(text).map_err(|err| err.to_string())?;
        let mut out = Self::default();
        if let Some(required) = root.get("requireEnergy") {
            out.required = required.as_bool().ok_or("requireEnergy must be boolean")?;
        }
        for (index, (section, key, _)) in COSTS.iter().enumerate() {
            if let Some(table) = root.get(section) {
                let table = table
                    .as_table()
                    .ok_or_else(|| format!("{section} must be a table"))?;
                if let Some(value) = table.get(*key) {
                    out.costs[index] = value
                        .as_integer()
                        .filter(|value| *value >= 0)
                        .ok_or_else(|| format!("{section}.{key} must be a nonnegative long"))?;
                }
            }
        }
        Ok(out)
    }

    fn upgrade_cost(&self, upgrades: &[Stack]) -> i64 {
        upgrades.iter().fold(0i64, |sum, stack| {
            let index = match stack.id.as_str() {
                "refinedstorage:speed_upgrade" => 19,
                "refinedstorage:stack_upgrade" => 20,
                "refinedstorage:fortune_1_upgrade" => 21,
                "refinedstorage:fortune_2_upgrade" => 22,
                "refinedstorage:fortune_3_upgrade" => 23,
                "refinedstorage:silk_touch_upgrade" => 24,
                wireless::RANGE => 25,
                wireless::CREATIVE_RANGE => 26,
                crate::constructor::AUTOCRAFTING_UPGRADE => 42,
                crate::regulator::ID => 43,
                _ => return sum,
            };
            sum.saturating_add(self.costs[index])
        })
    }

    fn disk_interface_cost(&self, disks: i64, upgrades: &[Stack]) -> i64 {
        self.costs[39]
            .saturating_add(self.costs[40].saturating_mul(disks))
            .saturating_add(self.upgrade_cost(upgrades))
    }

    /// Decode static energy metadata and redstone mode from a single NBT root.
    fn decode_node_usage(
        &self,
        api: Runtime,
        role: Role,
        state: u32,
        nbt: &[u8],
    ) -> CachedUsageKind {
        let Ok(root) = fastnbt::from_bytes::<Compound>(nbt) else {
            return CachedUsageKind::Invalid;
        };
        let c = &self.costs;
        let fixed = |redstone, cost| CachedUsageKind::Fixed { redstone, cost };
        match role {
            Role::Interface => crate::interface::Interface::decode(&root).map_or(
                CachedUsageKind::Invalid,
                |state| {
                    fixed(
                        state.redstone,
                        c[46].saturating_add(self.upgrade_cost(state.upgrade.as_slice())),
                    )
                },
            ),
            Role::Importer | Role::Exporter => transfer::Port::decode(
                &root,
                role == Role::Exporter,
            )
            .map_or(CachedUsageKind::Invalid, |port| {
                fixed(
                    port.redstone,
                    c[if role == Role::Importer { 1 } else { 2 }]
                        .saturating_add(self.upgrade_cost(&port.upgrades)),
                )
            }),
            Role::External => transfer::External::decode(&root)
                .map_or(CachedUsageKind::Invalid, |ext| fixed(ext.redstone, c[3])),
            Role::Drive => {
                let Some(policy) = storage_policy::Policy::decode(&root) else {
                    return CachedUsageKind::Invalid;
                };
                let Some(drive) = disk::Drive::decode(&root) else {
                    return CachedUsageKind::Invalid;
                };
                let disks = drive.disks.iter().flatten().count() as i64;
                fixed(
                    policy.redstone,
                    c[8].saturating_add(c[9].saturating_mul(disks)),
                )
            }
            Role::DiskInterface => crate::disk_interface::Interface::decode(&root).map_or(
                CachedUsageKind::Invalid,
                |interface| {
                    let disks = interface.disks.iter().flatten().count() as i64;
                    fixed(
                        interface.policy.redstone,
                        self.disk_interface_cost(disks, &interface.policy.upgrades),
                    )
                },
            ),
            Role::Constructor => crate::constructor::Constructor::decode(&root).map_or(
                CachedUsageKind::Invalid,
                |config| {
                    fixed(
                        config.redstone,
                        c[41].saturating_add(self.upgrade_cost(&config.upgrades)),
                    )
                },
            ),
            Role::Destructor => {
                destructor::Destructor::decode(&root).map_or(CachedUsageKind::Invalid, |config| {
                    fixed(
                        config.redstone,
                        c[10].saturating_add(self.upgrade_cost(&config.upgrades)),
                    )
                })
            }
            Role::Storage => {
                let Some(policy) = storage_policy::Policy::decode(&root) else {
                    return CachedUsageKind::Invalid;
                };
                let Some(tier) = blocks::kind(api.content, state)
                    .and_then(|(def, _)| disk::Tier::from_block(def.id))
                else {
                    return CachedUsageKind::Invalid;
                };
                let cost = c[match tier {
                    disk::Tier::OneK => 11,
                    disk::Tier::FourK => 12,
                    disk::Tier::SixteenK => 13,
                    disk::Tier::SixtyFourK => 14,
                    disk::Tier::Creative => 27,
                    disk::Tier::Fluid64 => 31,
                    disk::Tier::Fluid256 => 32,
                    disk::Tier::Fluid1024 => 33,
                    disk::Tier::Fluid4096 => 34,
                    disk::Tier::FluidCreative => 35,
                }];
                fixed(policy.redstone, cost)
            }
            Role::Autocrafter => {
                autocrafting::Autocrafter::decode(&root).map_or(CachedUsageKind::Invalid, |state| {
                    let cost = c[15]
                        .saturating_add(c[16].saturating_mul(state.patterns.len() as i64))
                        .saturating_add(c[19].saturating_mul(i64::from(state.speed_upgrades())));
                    fixed(state.redstone, cost)
                })
            }
            Role::AutocrafterManager => crate::manager::Settings::decode(&root)
                .map_or(CachedUsageKind::Invalid, |settings| {
                    fixed(settings.redstone, c[44])
                }),
            Role::StorageMonitor => crate::storage_monitor::Monitor::decode(&root)
                .map_or(CachedUsageKind::Invalid, |monitor| {
                    fixed(monitor.redstone, c[38])
                }),
            Role::NetworkTransmitter => crate::bridge::Transmitter::decode(&root).map_or(
                CachedUsageKind::Invalid,
                |state| CachedUsageKind::Transmitter {
                    redstone: state.redstone,
                    target: state.target(),
                },
            ),
            Role::SecurityManager => crate::security_manager::Manager::decode(&root).map_or(
                CachedUsageKind::Invalid,
                |manager| {
                    let (cards, fallback) = manager.installed();
                    let cost = c[28]
                        .saturating_add(c[29].saturating_mul(cards))
                        .saturating_add(if fallback { c[30] } else { 0 });
                    fixed(manager.redstone, cost)
                },
            ),
            Role::Wireless => wireless::Transmitter::decode(&root).map_or(
                CachedUsageKind::Invalid,
                |transmitter| {
                    fixed(
                        transmitter.redstone,
                        c[18].saturating_add(self.upgrade_cost(&transmitter.upgrades)),
                    )
                },
            ),
            _ => CachedUsageKind::Invalid,
        }
    }

    /// None means disabled by redstone or invalid persisted settings.
    fn node(&self, api: Runtime, world: World<'_>, pos: Pos, role: Role) -> Option<i64> {
        let c = &self.costs;
        let constant = match role {
            Role::Controller => Some(0),
            Role::Cable => Some(c[0]),
            Role::Relay => Some(c[45]),
            Role::Detector => Some(c[4]),
            Role::Grid => Some(c[5]),
            Role::PatternGrid => Some(c[6]),
            Role::CraftingGrid => Some(c[7]),
            Role::Monitor => Some(c[17]),
            Role::NetworkReceiver => Some(c[36]),
            _ => None,
        };
        if let Some(cost) = constant {
            return Some(cost);
        }
        let snapshot = world.entity_snapshot(pos)?;
        let key = (world.id(), pos);
        let cached = NODE_USAGE_CACHE.lock().ok().and_then(|cache| {
            let entry = cache.get(&key)?;
            (entry.role == role
                && entry.state == snapshot.state
                && entry.incarnation == snapshot.incarnation
                && entry.nbt == snapshot.nbt)
                .then(|| entry.kind.clone())
        });
        let kind = match cached {
            Some(kind) => kind,
            None => {
                let kind = self.decode_node_usage(api, role, snapshot.state, &snapshot.nbt);
                if let Ok(mut cache) = NODE_USAGE_CACHE.lock() {
                    if cache.len() >= MAX_NODE_USAGE_CACHE && !cache.contains_key(&key) {
                        cache.clear();
                    }
                    cache.insert(
                        key,
                        CachedNodeUsage {
                            role,
                            state: snapshot.state,
                            incarnation: snapshot.incarnation,
                            nbt: snapshot.nbt,
                            kind: kind.clone(),
                        },
                    );
                }
                kind
            }
        };
        let active = |redstone: storage_policy::Redstone| {
            redstone == storage_policy::Redstone::Ignore
                || redstone.active(world.has_neighbor_signal(pos))
        };
        match kind {
            CachedUsageKind::Invalid => None,
            CachedUsageKind::Fixed { redstone, cost } => active(redstone).then_some(cost),
            CachedUsageKind::Transmitter { redstone, target } => active(redstone).then(|| {
                c[37].saturating_add(
                    target
                        .as_ref()
                        .and_then(|target| crate::bridge::remote_usage(api, world, pos, target))
                        .unwrap_or(0),
                )
            }),
        }
    }
}

fn usage() -> &'static Usage {
    USAGE.get_or_init(Usage::default)
}

pub(crate) fn transmitter_base_usage() -> i64 {
    usage().costs[37]
}

pub(crate) fn device_usage(api: Runtime, world: World<'_>, pos: Pos, role: Role) -> Option<i64> {
    usage().node(api, world, pos, role)
}

pub fn required() -> bool {
    usage().required
}

/// Deterministic, conservative budget allocation. When a finite buffer is
/// nearly empty, never authorize more work than its current balance covers.
fn allocate(
    mut remaining: i64,
    costs: impl IntoIterator<Item = (Pos, i64)>,
) -> (HashSet<Pos>, i64) {
    let initial = remaining;
    let mut active = HashSet::new();
    for (site, cost) in costs {
        if cost <= remaining {
            remaining -= cost;
            active.insert(site);
        }
    }
    (active, initial - remaining)
}

fn budget(api: Runtime, world: World<'_>, net: &Network, stored: i64) -> (HashSet<Pos>, i64) {
    let mut positions: Vec<_> = net.nodes.keys().copied().collect();
    positions.sort_by_key(|site| (site.x, site.y, site.z));
    allocate(
        stored,
        positions.into_iter().filter_map(|site| {
            Some((site, usage().node(api, world, site, net.nodes[&site].role)?))
        }),
    )
}

/// Preserve topology for discovery, but omit inactive resources and providers
/// from the usable view of that topology. Creative controllers need no debit.
pub fn usable(
    api: Runtime,
    world: World<'_>,
    mut net: Network,
    start: Pos,
) -> Result<Network, crate::network::Error> {
    if !usage().required {
        return Ok(net);
    }
    if world
        .entity_snapshot(net.controller)
        .and_then(|snapshot| blocks::kind(api.content, snapshot.state))
        .is_some_and(|(definition, _)| definition.base() == CREATIVE)
    {
        return Ok(net);
    }
    let (stored, _) = status(api, world, net.controller).ok_or(crate::network::Error::Unpowered)?;
    let (mut active, _) = budget(api, world, &net, stored);
    if !net.bridges.is_empty() || net.nodes.values().any(|node| node.role == Role::Relay) {
        let reachable = crate::network::reachable_with_active_bridges(&net, &active);
        active.retain(|site| reachable.contains(site));
    }
    if !active.contains(&start) {
        return Err(crate::network::Error::Unpowered);
    }
    net.nodes.retain(|site, _| active.contains(site));
    net.drives.retain(|site| active.contains(site));
    net.storage_blocks.retain(|site| active.contains(site));
    net.external.retain(|(site, _)| active.contains(site));
    net.transmitters.retain(|site| active.contains(site));
    Ok(net)
}

#[inline]
pub(crate) fn has_controllers() -> bool {
    HAS_CONTROLLERS.load(Ordering::Acquire)
}

pub fn tick(
    api: Runtime,
    world: World<'_>,
    dimension: &str,
    now: u64,
    events: &[moddedmc_api::content::ContentEvent],
) {
    if events.is_empty() && !HAS_CONTROLLERS.load(Ordering::Acquire) {
        return;
    }
    let sites = {
        let Ok(mut index) = CONTROLLERS.lock() else {
            return;
        };
        let current = if let Some(existing) = index.get_mut(dimension) {
            existing
        } else if events.is_empty() {
            return;
        } else {
            index.entry(dimension.to_owned()).or_default()
        };
        for event in events {
            current.remove(&event.position);
            if event.reason != moddedmc_api::content::UNLOADED
                && event.reason != moddedmc_api::content::MOVED_STATE_CHANGED
                && blocks::kind(api.content, event.state)
                    .is_some_and(|(definition, _)| definition.role == Role::Controller)
            {
                current.insert(event.position);
            }
        }
        let collected: Vec<_> = current.iter().copied().collect();
        if !events.is_empty() {
            HAS_CONTROLLERS.store(
                index.values().any(|positions| !positions.is_empty()),
                Ordering::Release,
            );
        }
        if collected.is_empty() {
            return;
        }
        collected
    };
    let Ok(_guard) = crate::OPERATIONS.try_lock() else {
        return;
    };
    for site in sites {
        if now.is_multiple_of(20) {
            refresh_display(api, world, site);
        }
        let mut current = [moddedmc_api::content::UNLOADED_STATE];
        if !world.read(&[site], &mut current) || !ordinary_state(api, current[0]) {
            continue;
        }
        let Some((stored, _)) = status(api, world, site) else {
            continue;
        };
        if stored == 0 {
            continue;
        }
        let Ok(net) = crate::raw_graph(api, world, site) else {
            continue;
        };
        let debit = if usage().required {
            budget(api, world, &net, stored).1
        } else {
            net.nodes
                .iter()
                .filter_map(|(&pos, node)| usage().node(api, world, pos, node.role))
                .fold(0i64, i64::saturating_add)
                .min(stored)
        };
        if debit == 0 {
            continue;
        }
        let Some((before, replacement, ())) =
            settings::prepare::<Buffer, _>(world, site, |buffer| {
                if buffer.stored != stored {
                    return None;
                }
                buffer.stored -= debit;
                Some(())
            })
        else {
            continue;
        };
        if ordinary_state(api, before.state) {
            world.compare_entity(site, &before, &replacement);
        }
    }
}

fn refresh_display(api: Runtime, world: World<'_>, site: Pos) {
    let Some(snapshot) = world.entity_snapshot(site) else {
        return;
    };
    let Some((definition, _)) = blocks::kind(api.content, snapshot.state) else {
        return;
    };
    if definition.role != Role::Controller {
        return;
    }
    let display = status(api, world, site).map_or(DisplayState::Off, |(stored, capacity)| {
        DisplayState::from_charge(crate::raw_graph(api, world, site).is_ok(), stored, capacity)
    });
    if let Some(next) = blocks::controller_state(api.content, definition.id, display)
        && next != snapshot.state
    {
        world.compare_state(site, snapshot.state, next);
    }
}

fn parse_capacity(text: &str) -> Result<i64, String> {
    let root: toml::Value = toml::from_str(text).map_err(|err| err.to_string())?;
    let Some(controller) = root.get("controller") else {
        return Ok(DEFAULT_CAPACITY);
    };
    let controller = controller.as_table().ok_or("controller must be a table")?;
    let Some(capacity) = controller.get("energyCapacity") else {
        return Ok(DEFAULT_CAPACITY);
    };
    capacity
        .as_integer()
        .filter(|&value| value > 0)
        .ok_or_else(|| "controller.energyCapacity must be a positive long".into())
}

pub fn load_config() {
    USAGE.get_or_init(|| {
        let path = moddedmc_api::data_dir().join("refinedstorage.toml");
        match std::fs::read_to_string(path) {
            Ok(text) => Usage::parse(&text).unwrap_or_else(|err| {
                moddedmc_api::warn(&format!("refinedstorage: invalid energy usage: {err}"));
                Usage::default()
            }),
            Err(_) => Usage::default(),
        }
    });
    CAPACITY.get_or_init(|| {
        let path = moddedmc_api::data_dir().join("refinedstorage.toml");
        match std::fs::read_to_string(path) {
            Ok(text) => parse_capacity(&text).unwrap_or_else(|err| {
                moddedmc_api::warn(&format!(
                    "refinedstorage: invalid controller capacity: {err}"
                ));
                DEFAULT_CAPACITY
            }),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => DEFAULT_CAPACITY,
            Err(err) => {
                moddedmc_api::warn(&format!(
                    "refinedstorage: cannot read controller capacity: {err}"
                ));
                DEFAULT_CAPACITY
            }
        }
    });
}

pub(super) fn capacity() -> i64 {
    *CAPACITY.get().unwrap_or(&DEFAULT_CAPACITY)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Buffer {
    stored: i64,
    capacity: i64,
}
impl Buffer {
    fn receive(&mut self, requested: i64, simulate: bool) -> i64 {
        let accepted = requested.max(0).min(self.capacity - self.stored);
        if !simulate {
            self.stored += accepted;
        }
        accepted
    }
}

// The released ItemBlockEnergyStorage codec is shared by the Controller
// and Portable Grid, both on disk and in their carried block-item data.
pub(super) fn stored_energy(root: &Compound, capacity: i64) -> Option<i64> {
    match Charge::read_optional(root)? {
        None => Some(0),
        Some(charge) if charge.charge >= 0 => Some(charge.charge.min(capacity)),
        Some(_) => None,
    }
}

pub(super) fn write_stored_energy(root: &mut Compound, stored: i64) {
    Charge { charge: stored }.write_to(root);
}

impl Settings for Buffer {
    fn decode(root: &Compound) -> Option<Self> {
        let capacity = capacity();
        let stored = stored_energy(root, capacity)?;
        Some(Self { stored, capacity })
    }
    fn encode(&self, root: &mut Compound) -> Option<()> {
        if self.capacity <= 0 || !(0..=self.capacity).contains(&self.stored) {
            return None;
        }
        write_stored_energy(root, self.stored);
        root.insert("capacity".into(), Value::Long(self.capacity));
        Some(())
    }
}

fn ordinary_state(api: Runtime, state: u32) -> bool {
    blocks::kind(api.content, state).is_some_and(|(definition, _)| definition.base() == CONTROLLER)
}

// v3.2.1 ItemBlockEnergyStorage persists charge in BLOCK_ENTITY_DATA, not
// the custom_data component used by wireless energy items.
const BLOCK_ENTITY_DATA: &str = "minecraft:block_entity_data";

pub(super) fn block_item_data<'a>(item: &'a Compound, id: &str) -> Option<Option<&'a Compound>> {
    match item.get("components") {
        None => Some(None),
        Some(Value::Compound(components))
            if !components.contains_key("!minecraft:block_entity_data") =>
        {
            match components.get(BLOCK_ENTITY_DATA) {
                None => Some(None),
                Some(Value::Compound(data)) if matches!(data.get("id"), Some(Value::String(known)) if known == id) => {
                    Some(Some(data))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

pub(super) fn block_item_charge(root: &Compound, block_type: &str, limit: i64) -> Option<i64> {
    let Some(data) = block_item_data(root, block_type)? else {
        return Some(0);
    };
    stored_energy(data, limit)
}

fn item_charge(stack: &Stack, limit: i64) -> Option<i64> {
    (crate::colors::base_name(&stack.id) == Some("controller") && limit > 0).then_some(())?;
    block_item_charge(&stack.key, CONTROLLER, limit)
}

pub(super) fn set_block_item_charge(
    item: &mut Compound,
    block_type: &str,
    stored: i64,
) -> Option<()> {
    if stored < 0 {
        return None;
    }
    block_item_data(item, block_type)?;
    let Value::Compound(components) = item
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let Value::Compound(data) = components
        .entry(BLOCK_ENTITY_DATA.into())
        .or_insert_with(|| {
            Value::Compound(Compound::from([(
                "id".into(),
                Value::String(block_type.into()),
            )]))
        })
    else {
        return None;
    };
    // Energy-only adapters never reserialize the contained disk or rewrite
    // unrelated portable flags. The existing item payload owns its contents.
    write_stored_energy(data, stored);
    Some(())
}

fn charged_drop(stack: &Stack, stored: i64) -> Option<Vec<u8>> {
    if crate::colors::base_name(&stack.id) != Some("controller") || stack.count != 1 || stored < 0 {
        return None;
    }
    let mut root = stack.key.clone();
    root.insert("count".into(), Value::Int(1));
    let Value::Compound(parts) = root
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let mut data = Compound::from([("id".into(), Value::String(CONTROLLER.into()))]);
    write_stored_energy(&mut data, stored);
    parts.insert(BLOCK_ENTITY_DATA.into(), Value::Compound(data));
    fastnbt::to_bytes(&root).ok()
}

fn controller_drop(context: NativeBlockDrop<'_>) -> NativeBlockLootResult {
    let Some(api) = RUNTIME.get().copied() else {
        return NativeBlockLootResult::Keep;
    };
    if let Some(portable) = crate::portable_grid::drop_item(api, &context) {
        return portable;
    }
    let Some((def, _)) = blocks::kind(api.content, context.state) else {
        return NativeBlockLootResult::Keep;
    };
    let Some(saved) = context.block_entity else {
        return NativeBlockLootResult::Keep;
    };
    let charge = (|| {
        if def.base() != CONTROLLER {
            return None;
        }
        let buffer = Buffer::decode(&fastnbt::from_bytes::<Compound>(saved).ok()?)?;
        charged_drop(&Stack::parse(context.stack)?, buffer.stored)
    })();
    // The original's energy loot function runs first. Decorate only the same released
    // block's item, never a cost refund, portable inventory, or unrelated byproduct.
    let named = crate::release_block_components::PLAN.rolled(
        def.id,
        charge.as_deref().unwrap_or(context.stack),
        saved,
        moddedmc_api::stacks::MAX_STACK_BYTES,
    );
    named
        .or(charge)
        .map_or(NativeBlockLootResult::Keep, NativeBlockLootResult::Replace)
}

fn controller_placed(context: &mut BlockItemPlaced<'_>) {
    let Some(api) = RUNTIME.get().copied() else {
        return;
    };
    let Some((def, _)) = blocks::kind(api.content, context.state) else {
        return;
    };
    if !crate::release_block_components::PLAN.contains(def.id) {
        let _ = crate::portable_grid::placed(api, context);
        return;
    }
    let Ok(stack) = fastnbt::from_bytes::<Compound>(context.original) else {
        return;
    };
    let charge = (def.base() == CONTROLLER)
        .then(|| Stack::parse(context.original).and_then(|stack| item_charge(&stack, capacity())))
        .flatten();
    if charge.is_none() && !crate::release_block_components::PLAN.has_item_data(def.id, &stack) {
        return;
    }
    let Some(before) = context
        .world
        .entity_snapshot(context.position)
        .filter(|b| b.state == context.state)
    else {
        return;
    };
    let Ok(mut saved) = fastnbt::from_bytes::<Compound>(&before.nbt) else {
        return;
    };
    let charged = charge.is_some_and(|charge| {
        settings::edit_image::<Buffer, _>(&mut saved, |buffer| {
            buffer.stored = charge;
            Some(())
        })
        .is_some()
    });
    let named = crate::release_block_components::PLAN.place(def.id, &stack, &mut saved);
    if (charged || named)
        && let Ok(bytes) = fastnbt::to_bytes(&saved)
    {
        context
            .world
            .compare_entity(context.position, &before, &bytes);
    }
}

pub fn register_controller_items(
    content: Content,
    interaction: Interaction,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    // The release property divides two floats. Keep charge in the original long component.
    let capacity = capacity() as f32;
    let ordinary = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper",
        "count": 1i32,
        "components": {
            "minecraft:max_stack_size": 1i32,
            "minecraft:block_entity_data": {"id": CONTROLLER},
            "minecraft:custom_model_data": {"floats": [capacity]}
        }
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    let creative = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper",
        "count": 1i32,
        "components": {"minecraft:max_stack_size": 1i32}
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    let item_defaults =
        items::require_block_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for def in blocks::definitions() {
        match def.base() {
            CONTROLLER => item_defaults.set(reg, def.id, &ordinary)?,
            CREATIVE => item_defaults.set(reg, def.id, &creative)?,
            _ => {}
        }
    }
    content.on_native_block_loot(reg, controller_drop)?;
    interaction.on_block_item_placed(reg, controller_placed)
}

/// Source CreativeEnergyStorage is infinite and does not expose an external
/// capability. Keep its energy independent of any ordinary-controller NBT.
pub fn status(api: Runtime, world: World<'_>, site: Pos) -> Option<(i64, i64)> {
    let before = world.entity_snapshot(site)?;
    let (definition, _) = blocks::kind(api.content, before.state)?;
    match definition.base() {
        CREATIVE => Some((i64::MAX, i64::MAX)),
        CONTROLLER => {
            let buffer = Buffer::decode(&fastnbt::from_bytes(&before.nbt).ok()?)?;
            Some((buffer.stored, buffer.capacity))
        }
        _ => None,
    }
}

fn access(world: World<'_>, site: Pos, face: u8) -> u8 {
    if face < 6
        && RUNTIME.get().copied().is_some_and(|api| {
            let mut state = [moddedmc_api::content::UNLOADED_STATE];
            world.read(&[site], &mut state) && ordinary_state(api, state[0])
        })
    {
        RECEIVE
    } else {
        crate::portable_grid::charge_access(world, site, face)
    }
}

fn quote(world: World<'_>, site: Pos, face: u8, receive: bool) -> Option<StoreQuote> {
    if !receive || face >= 6 {
        return None;
    }
    let api = RUNTIME.get().copied()?;
    let snapshot = world.entity_snapshot(site)?;
    if !ordinary_state(api, snapshot.state) {
        return crate::portable_grid::charge_quote(world, site, face, receive);
    }
    let buffer = Buffer::decode(&fastnbt::from_bytes(&snapshot.nbt).ok()?)?;
    Some(StoreQuote {
        pos: site,
        slot: 0,
        available: buffer.capacity - buffer.stored,
    })
}

fn transfer(
    world: World<'_>,
    site: Pos,
    face: u8,
    requested: i64,
    receive: bool,
    simulate: bool,
) -> i64 {
    if !receive || requested <= 0 || face >= 6 {
        return 0;
    }
    charge(world, site, face, requested, simulate, None)
}

struct Receiver;
impl settlement::Provider for Receiver {
    fn plan(world: World<'_>, request: settlement::Request, decision: settlement::Decision<'_>) {
        if request.receive && request.store.pos == request.port && request.store.slot == 0 {
            charge(
                world,
                request.port,
                request.face,
                request.amount,
                false,
                Some(decision),
            );
        }
    }
}

fn charge(
    world: World<'_>,
    site: Pos,
    face: u8,
    requested: i64,
    simulate: bool,
    decision: Option<settlement::Decision<'_>>,
) -> i64 {
    let mut state = [moddedmc_api::content::UNLOADED_STATE];
    if !world.read(&[site], &mut state) {
        return 0;
    }
    if !RUNTIME
        .get()
        .copied()
        .is_some_and(|api| ordinary_state(api, state[0]))
    {
        return crate::portable_grid::charged(world, site, face, requested, simulate, decision);
    }
    if simulate {
        return settings::load::<Buffer>(world, site)
            .map_or(0, |mut buffer| buffer.receive(requested, true));
    }
    let Some((before, replacement, accepted)) =
        settings::prepare::<Buffer, _>(world, site, |buffer| {
            let accepted = buffer.receive(requested, false);
            (accepted > 0).then_some(accepted)
        })
    else {
        return 0;
    };
    if RUNTIME
        .get()
        .copied()
        .is_some_and(|api| ordinary_state(api, before.state))
        && match decision {
            Some(decision) => accepted == requested && decision.commit_port(&before, &replacement),
            None => world.compare_entity(site, &before, &replacement),
        }
    {
        accepted
    } else {
        0
    }
}

/// Standalone Refined Storage does not depend on Create. In the combined
/// pack Create is registered eagerly as a dependency of its add-ons.
pub fn register() -> Result<(), RegistrationError> {
    if let Ok(service) = stationary_energy::require() {
        for id in [CONTROLLER, crate::portable_grid::NORMAL] {
            if !service.declare_identified(id, access, transfer, quote)
                || !settlement::declare::<Receiver>(id)
            {
                return Err(RegistrationError::InvalidDefinition);
            }
        }
        moddedmc_api::info("refinedstorage: stationary controller FE endpoint registered");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_charge_keeps_absent_invalid_and_clamped_native_states() {
        let mut root = Compound::from([("marker".into(), Value::Int(59))]);
        assert_eq!(stored_energy(&root, 10), Some(0));
        assert_eq!(stored_energy(&root, -1), Some(0));
        for invalid in [Value::Int(7), Value::Long(-1), Value::String("7".into())] {
            root.insert("stored".into(), invalid);
            assert_eq!(stored_energy(&root, 10), None);
            assert_eq!(Buffer::decode(&root), None);
        }
        write_stored_energy(&mut root, 17);
        assert_eq!(stored_energy(&root, 10), Some(10));
        assert_eq!(stored_energy(&root, 20), Some(17));
        assert_eq!(root.get("stored"), Some(&Value::Long(17)));
        assert_eq!(root.get("marker"), Some(&Value::Int(59)));

        let buffer = Buffer {
            stored: 7,
            capacity: 100,
        };
        assert_eq!(buffer.encode(&mut root), Some(()));
        assert_eq!(root.get("stored"), Some(&Value::Long(7)));
        assert_eq!(root.get("capacity"), Some(&Value::Long(100)));
        assert_eq!(root.get("marker"), Some(&Value::Int(59)));
        assert_eq!(
            Buffer::decode(&root),
            Some(Buffer {
                stored: 7.min(capacity()),
                capacity: capacity(),
            })
        );
    }
}
