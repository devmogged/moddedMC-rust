//! Released Fabric Controller's receive-only external FE storage. The network
//! consumption policy is separate from the external capability.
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
    services::stationary_energy::{self, RECEIVE, StoreQuote},
};
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, OnceLock},
};

const DEFAULT_CAPACITY: i64 = 1000;
const CONTROLLER: &str = "refinedstorage:controller";
const CREATIVE: &str = "refinedstorage:creative_controller";
static CAPACITY: OnceLock<i64> = OnceLock::new();
static USAGE: OnceLock<Usage> = OnceLock::new();
static CONTROLLERS: LazyLock<Mutex<HashMap<String, HashSet<Pos>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// ControllerNetworkNode.getState(double), from the released 3.2.1 jar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayState {
    Off,
    NearlyOff,
    NearlyOn,
    On,
}

impl DisplayState {
    pub const ALL: [Self; 4] = [Self::Off, Self::NearlyOff, Self::NearlyOn, Self::On];

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::NearlyOff => "nearly_off",
            Self::NearlyOn => "nearly_on",
            Self::On => "on",
        }
    }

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
const COSTS: [(&str, &str, i64); 46] = [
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

    /// None means disabled by redstone or invalid persisted settings.
    fn node(&self, api: Runtime, world: World<'_>, pos: Pos, role: Role) -> Option<i64> {
        let c = &self.costs;
        Some(match role {
            Role::Controller => 0,
            Role::Cable => c[0],
            Role::Relay => c[45],
            Role::Importer | Role::Exporter => {
                let port = transfer::load(world, pos, role == Role::Exporter)?;
                if !port.enabled(world.has_neighbor_signal(pos)) {
                    return None;
                }
                c[if role == Role::Importer { 1 } else { 2 }]
                    .saturating_add(self.upgrade_cost(&port.upgrades))
            }
            Role::External => {
                if !transfer::load_external(world, pos)?.enabled(world.has_neighbor_signal(pos)) {
                    return None;
                }
                c[3]
            }
            Role::Detector => c[4],
            Role::Grid => c[5],
            Role::PatternGrid => c[6],
            Role::CraftingGrid => c[7],
            Role::Drive => {
                if !storage_policy::load(world, pos)?
                    .redstone
                    .active(world.has_neighbor_signal(pos))
                {
                    return None;
                }
                let disks = disk::load(world, pos)?.disks.iter().flatten().count() as i64;
                c[8].saturating_add(c[9].saturating_mul(disks))
            }
            Role::DiskInterface => {
                let interface = settings::load::<crate::disk_interface::Interface>(world, pos)?;
                if !interface.policy.enabled(world.has_neighbor_signal(pos)) {
                    return None;
                }
                let disks = interface.disks.iter().flatten().count() as i64;
                self.disk_interface_cost(disks, &interface.policy.upgrades)
            }
            Role::Constructor => {
                let config = settings::load::<crate::constructor::Constructor>(world, pos)?;
                if !config.redstone.active(world.has_neighbor_signal(pos)) {
                    return None;
                }
                c[41].saturating_add(self.upgrade_cost(&config.upgrades))
            }
            Role::Destructor => {
                let config = destructor::load(world, pos)?;
                if !config.redstone.active(world.has_neighbor_signal(pos)) {
                    return None;
                }
                c[10].saturating_add(self.upgrade_cost(&config.upgrades))
            }
            Role::Storage => {
                if !storage_policy::load(world, pos)?
                    .redstone
                    .active(world.has_neighbor_signal(pos))
                {
                    return None;
                }
                c[match crate::storage_block_tier(api, world, pos)? {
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
                }]
            }
            Role::Autocrafter => {
                let state = autocrafting::load(world, pos)?;
                if !state.enabled(world.has_neighbor_signal(pos)) {
                    return None;
                }
                c[15]
                    .saturating_add(c[16].saturating_mul(state.patterns.len() as i64))
                    .saturating_add(c[19].saturating_mul(i64::from(state.speed_upgrades())))
            }
            Role::Monitor => c[17],
            Role::AutocrafterManager => {
                let settings = crate::settings::load::<crate::manager::Settings>(world, pos)?;
                if !settings.redstone.active(world.has_neighbor_signal(pos)) {
                    return None;
                }
                c[44]
            }
            Role::StorageMonitor => {
                if !crate::storage_monitor::load(world, pos)?
                    .redstone
                    .active(world.has_neighbor_signal(pos))
                {
                    return None;
                }
                c[38]
            }
            Role::NetworkReceiver => c[36],
            Role::NetworkTransmitter => {
                let state = settings::load::<crate::bridge::Transmitter>(world, pos)?;
                if !state.redstone.active(world.has_neighbor_signal(pos)) {
                    return None;
                }
                c[37]
            }
            Role::SecurityManager => {
                let manager = settings::load::<crate::security_manager::Manager>(world, pos)?;
                if !manager.redstone.active(world.has_neighbor_signal(pos)) {
                    return None;
                }
                let (cards, fallback) = manager.installed();
                c[28]
                    .saturating_add(c[29].saturating_mul(cards))
                    .saturating_add(if fallback { c[30] } else { 0 })
            }
            Role::Wireless => {
                c[18].saturating_add(self.upgrade_cost(&wireless::load(world, pos)?.upgrades))
            }
        })
    }
}

fn usage() -> &'static Usage {
    USAGE.get_or_init(Usage::default)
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

pub fn tick(
    api: Runtime,
    world: World<'_>,
    dimension: &str,
    now: u64,
    events: &[moddedmc_api::content::ContentEvent],
) {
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
        if current.is_empty() {
            return;
        }
        current.iter().copied().collect::<Vec<_>>()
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

fn capacity() -> i64 {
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

impl Settings for Buffer {
    fn decode(root: &Compound) -> Option<Self> {
        let capacity = capacity();
        let stored = match root.get("stored") {
            None => 0,
            Some(Value::Long(value)) if *value >= 0 => (*value).min(capacity),
            _ => return None,
        };
        Some(Self { stored, capacity })
    }
    fn encode(&self, root: &mut Compound) -> Option<()> {
        if self.capacity <= 0 || !(0..=self.capacity).contains(&self.stored) {
            return None;
        }
        root.insert("stored".into(), Value::Long(self.stored));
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

fn item_charge(stack: &Stack, limit: i64) -> Option<i64> {
    if crate::colors::base_name(&stack.id) != Some("controller") || limit <= 0 {
        return None;
    }
    let Some(Value::Compound(components)) = stack.key.get("components") else {
        return Some(0);
    };
    let Some(data) = components.get(BLOCK_ENTITY_DATA) else {
        return Some(0);
    };
    let Value::Compound(data) = data else {
        return None;
    };
    if data.get("id") != Some(&Value::String(CONTROLLER.into())) {
        return None;
    }
    match data.get("stored") {
        None => Some(0),
        Some(Value::Long(stored)) if *stored >= 0 => Some((*stored).min(limit)),
        _ => None,
    }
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
    parts.insert(
        BLOCK_ENTITY_DATA.into(),
        fastnbt::nbt!({"id": CONTROLLER, "stored": stored}),
    );
    fastnbt::to_bytes(&root).ok()
}

fn controller_drop(context: NativeBlockDrop<'_>) -> NativeBlockLootResult {
    let Some(api) = RUNTIME.get().copied() else {
        return NativeBlockLootResult::Keep;
    };
    if let Some(portable) = crate::portable_grid::drop_item(api, &context) {
        return portable;
    }
    if !ordinary_state(api, context.state) {
        return NativeBlockLootResult::Keep;
    }
    let replacement = (|| {
        let root = fastnbt::from_bytes::<Compound>(context.block_entity?).ok()?;
        let buffer = Buffer::decode(&root)?;
        let stack = Stack::parse(context.stack)?;
        charged_drop(&stack, buffer.stored)
    })();
    replacement.map_or(NativeBlockLootResult::Keep, NativeBlockLootResult::Replace)
}

fn controller_placed(context: &mut BlockItemPlaced<'_>) {
    let Some(api) = RUNTIME.get().copied() else {
        return;
    };
    if !ordinary_state(api, context.state) {
        let _ = crate::portable_grid::placed(api, context);
        return;
    }
    let Some(charge) =
        Stack::parse(context.original).and_then(|stack| item_charge(&stack, capacity()))
    else {
        return;
    };
    let Some((before, replacement, ())) =
        settings::prepare::<Buffer, _>(context.world, context.position, |buffer| {
            buffer.stored = charge;
            Some(())
        })
    else {
        return;
    };
    if ordinary_state(api, before.state) {
        context
            .world
            .compare_entity(context.position, &before, &replacement);
    }
}

pub fn register_controller_items(
    content: Content,
    interaction: Interaction,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let defaults = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper",
        "count": 1i32,
        "components": {"minecraft:max_stack_size": 1i32}
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    let item_defaults =
        items::require_block_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for def in blocks::definitions().filter(|definition| definition.base() == CONTROLLER) {
        item_defaults.set(reg, def.id, &defaults)?;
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
    let mut state = [moddedmc_api::content::UNLOADED_STATE];
    if !world.read(&[site], &mut state) {
        return 0;
    }
    if !RUNTIME
        .get()
        .copied()
        .is_some_and(|api| ordinary_state(api, state[0]))
    {
        return crate::portable_grid::charged(world, site, face, requested, receive, simulate);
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
        && world.compare_entity(site, &before, &replacement)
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
            if !service.declare_identified(id, access, transfer, quote) {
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
    fn charged_controller_item_round_trip_and_capacity_clamp() {
        let raw = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": CONTROLLER, "count": 1i32,
            "components": {"minecraft:custom_name": "Charged"}
        }))
        .unwrap();
        let plain = Stack::parse(&raw).unwrap();
        assert_eq!(item_charge(&plain, 1000), Some(0));
        let charged = Stack::parse(&charged_drop(&plain, 731).unwrap()).unwrap();
        assert_eq!(item_charge(&charged, 1000), Some(731));
        assert_eq!(item_charge(&charged, 500), Some(500));
        let Value::Compound(parts) = &charged.key["components"] else {
            panic!("missing components")
        };
        assert_eq!(
            parts["minecraft:custom_name"],
            Value::String("Charged".into())
        );
        assert_eq!(item_charge(&Stack::of(CREATIVE).unwrap(), 1000), None);
        assert!(charged_drop(&plain, -1).is_none());
    }

    #[test]
    fn released_charge_display_thresholds_and_inactive_override() {
        for (stored, state) in [
            (0, DisplayState::Off),
            (9, DisplayState::Off),
            (10, DisplayState::NearlyOff),
            (299, DisplayState::NearlyOff),
            (300, DisplayState::NearlyOn),
            (399, DisplayState::NearlyOn),
            (400, DisplayState::On),
            (1000, DisplayState::On),
        ] {
            assert_eq!(DisplayState::from_charge(true, stored, 1000), state);
            assert_eq!(
                DisplayState::from_charge(false, stored, 1000),
                DisplayState::Off
            );
        }
        assert_eq!(
            DisplayState::from_charge(true, i64::MAX, i64::MAX),
            DisplayState::On
        );
        assert_eq!(DisplayState::from_charge(true, 1, 0), DisplayState::Off);
    }

    #[test]
    fn released_usage_defaults_overrides_and_nonnegative_costs() {
        let usage = Usage::parse("").unwrap();
        assert!(usage.required);
        assert_eq!(usage.costs, COSTS.map(|(_, _, default)| default));
        let usage = Usage::parse("requireEnergy = false\n[grid]\nenergyUsage = 21\n[diskDrive]\nenergyUsagePerDisk = 7\n[upgrade]\nrangeUpgradeEnergyUsage = 12").unwrap();
        assert!(!usage.required);
        assert_eq!(usage.costs[5], 21);
        assert_eq!(usage.costs[9], 7);
        assert_eq!(usage.costs[25], 12);
        assert!(Usage::parse("[grid]\nenergyUsage = -1").is_err());
        assert!(Usage::parse("requireEnergy = 0").is_err());
    }

    #[test]
    fn disk_interface_cost_is_independent_of_network_bridge() {
        let upgrade = Stack::of("refinedstorage:speed_upgrade").unwrap();
        assert_eq!(
            Usage::default().disk_interface_cost(2, std::slice::from_ref(&upgrade)),
            18
        );
        let usage = Usage::parse("[networkReceiver]\nenergyUsage = 100\n[networkTransmitter]\nenergyUsage = 200\n[diskInterface]\nenergyUsage = 9\nenergyUsagePerDisk = 7").unwrap();
        assert_eq!(usage.disk_interface_cost(2, &[upgrade]), 27);
    }

    #[test]
    fn budget_never_overspends_or_charges_disabled_nodes() {
        let a = Pos { x: 0, y: 80, z: 0 };
        let b = Pos { x: 1, ..a };
        let c = Pos { x: 2, ..a };
        let (active, debit) = allocate(12, [(a, 0), (b, 10), (c, 4)]);
        assert_eq!(active, HashSet::from([a, b]));
        assert_eq!(debit, 10);
        let (active, debit) = allocate(0, [(a, 0), (b, 10), (c, 4)]);
        assert_eq!(active, HashSet::from([a]));
        assert_eq!(debit, 0);
    }

    #[test]
    fn buffer_simulation_capacity_and_reload_preserve_other_fields() {
        let mut buffer = Buffer::decode(&Compound::new()).unwrap();
        assert_eq!(buffer.receive(1200, true), 1000);
        assert_eq!(buffer.stored, 0);
        assert_eq!(buffer.receive(450, false), 450);
        assert_eq!(buffer.receive(i64::MAX, false), 550);
        assert_eq!(buffer.receive(1, false), 0);
        assert_eq!(buffer.receive(-1, false), 0);
        let mut root = Compound::from([("foreign".into(), Value::Int(7))]);
        buffer.encode(&mut root).unwrap();
        let copy: Compound = fastnbt::from_bytes(&fastnbt::to_bytes(&root).unwrap()).unwrap();
        assert_eq!(Buffer::decode(&copy), Some(buffer));
        assert_eq!(copy.get("foreign"), Some(&Value::Int(7)));
        assert_eq!(copy.get("stored"), Some(&Value::Long(1000)));
        root.insert("stored".into(), Value::Long(-1));
        assert!(Buffer::decode(&root).is_none());
    }

    #[test]
    fn fabric_capacity_config_and_lower_capacity_reload() {
        assert_eq!(parse_capacity("").unwrap(), 1000);
        assert_eq!(
            parse_capacity("[controller]\nenergyCapacity = 2000").unwrap(),
            2000
        );
        assert!(parse_capacity("[controller]\nenergyCapacity = 0").is_err());
        assert_eq!(
            Buffer::decode(&Compound::from([("stored".into(), Value::Long(2000))]))
                .unwrap()
                .stored,
            1000
        );
    }
}
