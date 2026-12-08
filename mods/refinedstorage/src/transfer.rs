//! External Storage inventories are physical IItemHandlers. Importers and
//! exporters transfer between them using the host's exact-full-source-NBT
//! slot transaction. Virtual disks never participate in these host transfers.

use crate::{
    constructor::Scheduling,
    fluid_storage::{self, Resource},
    network::{self, Network},
    stack::Stack,
    storage_policy::Redstone,
};
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    containers::{Containers, Transfers},
    content::{EntitySnapshot, World},
};
use std::collections::HashMap;

type Compound = HashMap<String, Value>;
const POLICY: &str = "refinedstorage_port";
const EXTERNAL_POLICY: &str = "refinedstorage_external";
pub const FILTER_SLOTS: usize = 9;

/// ResourceSlot indices are persistent, even when preceding slots are empty.
#[derive(Clone, Debug, Default)]
pub struct Filters([Option<Stack>; FILTER_SLOTS]);

impl Filters {
    pub fn iter(&self) -> impl Iterator<Item = &Option<Stack>> {
        self.0.iter()
    }

    pub fn set(&mut self, index: usize, item: Option<&Stack>) -> bool {
        let Some(slot) = self.0.get_mut(index) else {
            return false;
        };
        let Some(item) = item else {
            return slot.take().is_some();
        };
        if slot.as_ref().is_some_and(|old| old.same_item(item)) {
            return false;
        }
        let Some(item) = item.with_count(1).and_then(|raw| Stack::parse(&raw)) else {
            return false;
        };
        *slot = Some(item);
        true
    }

    pub(crate) fn add(&mut self, item: &Stack, fluids: &[Option<Resource>; FILTER_SLOTS]) -> bool {
        if self.iter().flatten().any(|entry| entry.same_item(item)) {
            return false;
        }
        let empty = self
            .0
            .iter()
            .zip(fluids)
            .position(|(item, fluid)| item.is_none() && fluid.is_none());
        empty.is_some_and(|index| self.set(index, Some(item)))
    }

    pub fn remove(&mut self, item: &Stack) -> bool {
        let Some(index) = self
            .0
            .iter()
            .position(|slot| slot.as_ref().is_some_and(|entry| entry.same_item(item)))
        else {
            return false;
        };
        self.set(index, None)
    }

    pub fn clear(&mut self) -> bool {
        std::mem::take(self).iter().any(Option::is_some)
    }

    pub fn decode(items: &[Value]) -> Option<Self> {
        if items.len() > FILTER_SLOTS {
            return None;
        }
        let mut filters = Self::default();
        for (index, entry) in items.iter().enumerate() {
            let Value::Compound(raw) = entry else {
                return None;
            };
            if raw.is_empty() {
                continue;
            }
            let item = Stack::parse(&fastnbt::to_bytes(raw).ok()?)?;
            if item.count != 1 || !filters.set(index, Some(&item)) {
                return None;
            }
        }
        Some(filters)
    }

    pub fn encode(&self) -> Vec<Value> {
        self.iter()
            .map(|slot| {
                let Some(item) = slot else {
                    return Value::Compound(Compound::new());
                };
                let mut fields = item.key.clone();
                fields.insert("count".into(), Value::Int(1));
                Value::Compound(fields)
            })
            .collect()
    }
}

#[derive(Clone, Debug)]
pub struct External {
    pub priority: i32,
    pub allowlist: bool,
    pub fuzzy: bool,
    pub filters: Filters,
    pub fluid_filters: [Option<Resource>; FILTER_SLOTS],
    pub fluid_edit: bool,
    pub can_insert: bool,
    pub can_extract: bool,
    pub redstone: Redstone,
}
impl Default for External {
    fn default() -> Self {
        Self {
            priority: 0,
            allowlist: false,
            fuzzy: false,
            filters: Filters::default(),
            fluid_filters: Default::default(),
            fluid_edit: false,
            can_insert: true,
            can_extract: true,
            redstone: Redstone::Ignore,
        }
    }
}
impl External {
    pub fn allows(&self, item: &Stack) -> bool {
        let found = self
            .filters
            .iter()
            .flatten()
            .any(|pattern| matches_filter(pattern, item, self.fuzzy));
        if self.allowlist { found } else { !found }
    }
    pub fn allows_fluid(&self, fluid: &Resource) -> bool {
        allows_fluid(&self.fluid_filters, fluid, self.allowlist, self.fuzzy)
    }
    pub fn add(&mut self, item: &Stack) -> bool {
        self.filters.add(item, &self.fluid_filters)
    }
    pub fn set_filter(&mut self, index: usize, item: Option<&Stack>) -> bool {
        set_resource_filter(
            &mut self.filters,
            &mut self.fluid_filters,
            self.fluid_edit,
            index,
            item,
        )
    }
    pub fn clear_filters(&mut self) -> bool {
        clear_resource_filters(&mut self.filters, &mut self.fluid_filters)
    }
    pub fn enabled(&self, signal: bool) -> bool {
        self.redstone.active(signal)
    }
    pub fn decode(root: &Compound) -> Option<Self> {
        let Some(raw) = root.get(EXTERNAL_POLICY) else {
            return Some(Self::default());
        };
        let Value::Compound(raw) = raw else {
            return None;
        };
        let (
            Some(Value::Int(priority)),
            Some(Value::Byte(allow)),
            Some(Value::Byte(insert)),
            Some(Value::Byte(extract)),
            Some(Value::Byte(signal)),
            Some(Value::List(patterns)),
        ) = (
            raw.get("priority"),
            raw.get("allow"),
            raw.get("insert"),
            raw.get("extract"),
            raw.get("signal"),
            raw.get("filters"),
        )
        else {
            return None;
        };
        if !(-1000..=1000).contains(priority) || patterns.len() > 9 {
            return None;
        }
        let filters = Filters::decode(patterns)?;
        let fluid_filters = decode_fluid_filters(raw, &filters)?;
        Some(Self {
            priority: *priority,
            allowlist: *allow != 0,
            fuzzy: fuzzy_flag(raw)?,
            filters,
            fluid_filters,
            fluid_edit: fluid_edit(raw)?,
            can_insert: *insert != 0,
            can_extract: *extract != 0,
            redstone: Redstone::from_id(*signal)?,
        })
    }
    pub fn encode(&self, root: &mut Compound) -> Option<()> {
        if !(-1000..=1000).contains(&self.priority) {
            return None;
        }
        let filters = self.filters.encode();
        root.insert(
            EXTERNAL_POLICY.into(),
            Value::Compound(Compound::from([
                ("priority".into(), Value::Int(self.priority)),
                ("allow".into(), Value::Byte(i8::from(self.allowlist))),
                ("fuzzy".into(), Value::Byte(i8::from(self.fuzzy))),
                ("insert".into(), Value::Byte(i8::from(self.can_insert))),
                ("extract".into(), Value::Byte(i8::from(self.can_extract))),
                ("signal".into(), Value::Byte(self.redstone.id())),
                ("filters".into(), Value::List(filters)),
                (
                    "fluid_filters".into(),
                    encode_fluid_filters(&self.fluid_filters)?,
                ),
                ("fluid_edit".into(), Value::Byte(i8::from(self.fluid_edit))),
            ])),
        );
        Some(())
    }
}
pub fn load_external(world: World<'_>, site: Pos) -> Option<External> {
    let snapshot = world.entity_snapshot(site)?;
    let fields: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    External::decode(&fields)
}
pub fn update_external(
    world: World<'_>,
    site: Pos,
    mutate: impl FnOnce(&mut External) -> bool,
) -> bool {
    let Some(snapshot) = world.entity_snapshot(site) else {
        return false;
    };
    let Ok(mut fields) = fastnbt::from_bytes::<Compound>(&snapshot.nbt) else {
        return false;
    };
    let Some(mut policy) = External::decode(&fields) else {
        return false;
    };
    if !mutate(&mut policy) || policy.encode(&mut fields).is_none() {
        return false;
    }
    let Ok(bytes) = fastnbt::to_bytes(&fields) else {
        return false;
    };
    world.compare_entity(site, &snapshot, &bytes)
}

#[derive(Clone, Debug)]
pub struct Port {
    pub allowlist: bool,
    pub fuzzy: bool,
    pub filters: Filters,
    pub fluid_filters: [Option<Resource>; FILTER_SLOTS],
    pub fluid_edit: bool,
    pub redstone: Redstone,
    pub upgrades: Vec<Stack>,
    pub scheduling: Scheduling,
    pub index: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Upgrade {
    Speed,
    Stack,
    Regulator,
    Autocrafting,
}

impl Upgrade {
    pub fn from_item(id: &str) -> Option<Self> {
        match id {
            "refinedstorage:speed_upgrade" => Some(Self::Speed),
            "refinedstorage:stack_upgrade" => Some(Self::Stack),
            crate::regulator::ID => Some(Self::Regulator),
            crate::constructor::AUTOCRAFTING_UPGRADE => Some(Self::Autocrafting),
            _ => None,
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::Speed => "refinedstorage:speed_upgrade",
            Self::Stack => "refinedstorage:stack_upgrade",
            Self::Regulator => crate::regulator::ID,
            Self::Autocrafting => crate::constructor::AUTOCRAFTING_UPGRADE,
        }
    }
}
impl Port {
    pub fn defaults(exporter: bool) -> Self {
        Self {
            allowlist: exporter,
            fuzzy: false,
            filters: Filters::default(),
            fluid_filters: Default::default(),
            fluid_edit: false,
            redstone: Redstone::Ignore,
            upgrades: Vec::new(),
            scheduling: Scheduling::Default,
            index: 0,
        }
    }
    #[cfg(test)]
    fn install(&mut self, upgrade: Upgrade) -> bool {
        Stack::of(upgrade.id()).is_some_and(|item| self.install_item(&item))
    }
    pub fn install_item(&mut self, item: &Stack) -> bool {
        let Some(upgrade) = Upgrade::from_item(&item.id) else {
            return false;
        };
        if self.upgrades.len() >= 4
            || (matches!(upgrade, Upgrade::Stack | Upgrade::Autocrafting)
                && self.upgrades.iter().any(|u| u.id == upgrade.id()))
            || (upgrade == Upgrade::Regulator && crate::regulator::State::decode(item).is_none())
        {
            return false;
        }
        let Some(one) = item.with_count(1).and_then(|raw| Stack::parse(&raw)) else {
            return false;
        };
        self.upgrades.push(one);
        true
    }
    fn speed_count(&self) -> u32 {
        self.upgrades
            .iter()
            .filter(|u| u.id == Upgrade::Speed.id())
            .count() as u32
    }
    /// UpgradeContainer's default work interval in v3.2.1 is nine ticks.
    pub fn work_tick_rate(&self) -> u64 {
        9 - 2 * u64::from(self.speed_count())
    }
    /// The item transfer quota is independent of speed upgrades.
    pub fn rate(&self) -> u32 {
        if self.upgrades.iter().any(|u| u.id == Upgrade::Stack.id()) {
            64
        } else {
            1
        }
    }
    pub fn allows(&self, item: &Stack) -> bool {
        let found = self
            .filters
            .iter()
            .flatten()
            .any(|pattern| matches_filter(pattern, item, self.fuzzy));
        if self.allowlist { found } else { !found }
    }
    pub fn add(&mut self, item: &Stack) -> bool {
        self.filters.add(item, &self.fluid_filters)
    }
    pub fn set_filter(&mut self, index: usize, item: Option<&Stack>) -> bool {
        set_resource_filter(
            &mut self.filters,
            &mut self.fluid_filters,
            self.fluid_edit,
            index,
            item,
        )
    }
    pub fn clear_filters(&mut self) -> bool {
        clear_resource_filters(&mut self.filters, &mut self.fluid_filters)
    }
    pub fn allows_fluid(&self, fluid: &Resource) -> bool {
        allows_fluid(&self.fluid_filters, fluid, self.allowlist, self.fuzzy)
    }
    pub fn enabled(&self, signal: bool) -> bool {
        self.redstone.active(signal)
    }
    pub fn decode(root: &Compound, exporter: bool) -> Option<Self> {
        let Some(saved) = root.get(POLICY) else {
            return Some(Self::defaults(exporter));
        };
        let Value::Compound(saved) = saved else {
            return None;
        };
        let (
            Some(Value::Byte(allow)),
            Some(Value::Byte(signal)),
            Some(Value::Int(rate)),
            Some(Value::List(items)),
        ) = (
            saved.get("allow"),
            saved.get("signal"),
            saved.get("rate"),
            saved.get("filters"),
        )
        else {
            return None;
        };
        let rate = u32::try_from(*rate).ok()?;
        if !(1..=64).contains(&rate) || items.len() > 9 {
            return None;
        }
        let mut upgrades = Vec::new();
        if let Some(upgrade_list) = saved.get("upgrades") {
            let Value::List(entries) = upgrade_list else {
                return None;
            };
            if entries.len() > 4 {
                return None;
            }
            for entry in entries {
                let item = crate::upgrade::decode_installed(entry)?;
                let upgrade = Upgrade::from_item(&item.id)?;
                if upgrade == Upgrade::Regulator {
                    crate::regulator::State::decode(&item)?;
                }
                if upgrade == Upgrade::Autocrafting && !exporter {
                    return None;
                }
                if matches!(upgrade, Upgrade::Stack | Upgrade::Autocrafting)
                    && upgrades.iter().any(|u: &Stack| u.id == upgrade.id())
                {
                    return None;
                }
                upgrades.push(item);
            }
        }
        // Migrate valid prototype rates, but derive the actual quota solely
        // from paid upgrades. Never accept an unexplained saved rate.
        let scheduling = match saved.get("schedule") {
            None => Scheduling::Default,
            Some(Value::Byte(id)) => Scheduling::from_id(*id)?,
            _ => return None,
        };
        let index = match saved.get("index") {
            None => 0,
            Some(Value::Int(index)) => usize::try_from(*index).ok()?,
            _ => return None,
        };
        if !exporter && (scheduling != Scheduling::Default || index != 0) {
            return None;
        }
        let filters = Filters::decode(items)?;
        let port = Self {
            allowlist: *allow != 0,
            fuzzy: fuzzy_flag(saved)?,
            fluid_filters: decode_fluid_filters(saved, &filters)?,
            filters,
            fluid_edit: fluid_edit(saved)?,
            redstone: Redstone::from_id(*signal)?,
            upgrades,
            scheduling,
            index,
        };
        let legacy_rate = if port.rate() == 64 {
            64
        } else {
            4 * (1 + port.speed_count())
        };
        if rate != port.rate() && rate != legacy_rate {
            return None;
        }
        Some(port)
    }
    pub fn encode(&self, root: &mut Compound) -> Option<()> {
        if self.upgrades.len() > 4 {
            return None;
        }
        let filters = self.filters.encode();
        root.insert(
            POLICY.into(),
            Value::Compound(Compound::from([
                ("allow".into(), Value::Byte(i8::from(self.allowlist))),
                ("fuzzy".into(), Value::Byte(i8::from(self.fuzzy))),
                ("signal".into(), Value::Byte(self.redstone.id())),
                ("rate".into(), Value::Int(i32::try_from(self.rate()).ok()?)),
                ("schedule".into(), Value::Byte(self.scheduling as i8)),
                ("index".into(), Value::Int(i32::try_from(self.index).ok()?)),
                (
                    "upgrades".into(),
                    Value::List(
                        self.upgrades
                            .iter()
                            .map(crate::upgrade::encode_installed)
                            .collect(),
                    ),
                ),
                ("filters".into(), Value::List(filters)),
                (
                    "fluid_filters".into(),
                    encode_fluid_filters(&self.fluid_filters)?,
                ),
                ("fluid_edit".into(), Value::Byte(i8::from(self.fluid_edit))),
            ])),
        );
        Some(())
    }
}

fn set_resource_filter(
    items: &mut Filters,
    fluids: &mut [Option<Resource>; FILTER_SLOTS],
    fluid_edit: bool,
    index: usize,
    item: Option<&Stack>,
) -> bool {
    let Some(slot) = fluids.get_mut(index) else {
        return false;
    };
    if let Some(fluid) = item
        .filter(|_| fluid_edit)
        .and_then(fluid_storage::from_bucket)
    {
        let changed = slot.as_ref() != Some(&fluid);
        *slot = Some(fluid);
        return items.set(index, None) || changed;
    }
    let removed = slot.take().is_some();
    items.set(index, item) || removed
}

fn clear_resource_filters(
    items: &mut Filters,
    fluids: &mut [Option<Resource>; FILTER_SLOTS],
) -> bool {
    let fluid = std::mem::take(fluids).iter().any(Option::is_some);
    items.clear() || fluid
}

fn allows_fluid(
    filters: &[Option<Resource>; FILTER_SLOTS],
    fluid: &Resource,
    allowlist: bool,
    fuzzy: bool,
) -> bool {
    filters.iter().flatten().any(|filter| {
        if fuzzy {
            filter.id == fluid.id
        } else {
            filter == fluid
        }
    }) == allowlist
}

fn fluid_edit(saved: &Compound) -> Option<bool> {
    match saved.get("fluid_edit") {
        None | Some(Value::Byte(0)) => Some(false),
        Some(Value::Byte(1)) => Some(true),
        _ => None,
    }
}

fn decode_fluid_filters(
    saved: &Compound,
    items: &Filters,
) -> Option<[Option<Resource>; FILTER_SLOTS]> {
    let mut fluids = <[Option<Resource>; FILTER_SLOTS]>::default();
    let Some(value) = saved.get("fluid_filters") else {
        return Some(fluids);
    };
    let Value::List(entries) = value else {
        return None;
    };
    if entries.len() != FILTER_SLOTS {
        return None;
    }
    for (index, entry) in entries.iter().enumerate() {
        let Value::Compound(fields) = entry else {
            return None;
        };
        if fields.is_empty() {
            continue;
        }
        if items.0[index].is_some() {
            return None;
        }
        let record = fluid_storage::decode_records(&Value::List(vec![entry.clone()]))?.pop()?;
        if record.amount != fluid_storage::BUCKET {
            return None;
        }
        fluids[index] = Some(record.resource);
    }
    Some(fluids)
}

fn encode_fluid_filters(fluids: &[Option<Resource>; FILTER_SLOTS]) -> Option<Value> {
    fluids
        .iter()
        .map(|resource| {
            let Some(resource) = resource else {
                return Some(Value::Compound(Compound::new()));
            };
            let Value::List(mut records) =
                fluid_storage::encode_records(&[fluid_storage::Record {
                    resource: resource.clone(),
                    amount: fluid_storage::BUCKET,
                }])
            else {
                return None;
            };
            records.pop()
        })
        .collect::<Option<Vec<_>>>()
        .map(Value::List)
}

/// ItemResource.normalize in the released mod strips the component patch.
/// This changes only filter matching, never the transferred stack identity.
pub(crate) fn matches_filter(pattern: &Stack, item: &Stack, fuzzy: bool) -> bool {
    if fuzzy {
        pattern.id == item.id
    } else {
        pattern.same_item(item)
    }
}

fn fuzzy_flag(fields: &Compound) -> Option<bool> {
    match fields.get("fuzzy") {
        None | Some(Value::Byte(0)) => Some(false),
        Some(Value::Byte(1)) => Some(true),
        _ => None,
    }
}

pub fn load(world: World<'_>, pos: Pos, exporter: bool) -> Option<Port> {
    let snapshot = world.entity_snapshot(pos)?;
    let nbt: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    Port::decode(&nbt, exporter)
}
pub fn update(
    world: World<'_>,
    pos: Pos,
    exporter: bool,
    apply: impl FnOnce(&mut Port) -> bool,
) -> bool {
    prepare(world, pos, exporter, |port| apply(port).then_some(()))
        .is_some_and(|(snapshot, bytes, ())| world.compare_entity(pos, &snapshot, &bytes))
}

pub fn prepare<R>(
    world: World<'_>,
    pos: Pos,
    exporter: bool,
    apply: impl FnOnce(&mut Port) -> Option<R>,
) -> Option<(EntitySnapshot, Vec<u8>, R)> {
    let snapshot = world.entity_snapshot(pos)?;
    let mut nbt = fastnbt::from_bytes::<Compound>(&snapshot.nbt).ok()?;
    let mut port = Port::decode(&nbt, exporter)?;
    let result = apply(&mut port)?;
    port.encode(&mut nbt)?;
    Port::decode(&nbt, exporter)?;
    Some((snapshot, fastnbt::to_bytes(&nbt).ok()?, result))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub pos: Pos,
    pub face: u8,
}
pub fn endpoint(site: Pos, direction: u8) -> Option<Endpoint> {
    Some(Endpoint {
        pos: network::neighbor(site, direction)?,
        face: direction ^ 1,
    })
}

pub trait Slots {
    fn size(&mut self, endpoint: Endpoint) -> Option<u32>;
    fn stack(&mut self, endpoint: Endpoint, slot: u32) -> Option<Vec<u8>>;
    fn transfer(
        &mut self,
        source: Endpoint,
        slot: u32,
        expected: &[u8],
        target: Endpoint,
        target_slot: u32,
        amount: u32,
    ) -> u32;
}
pub struct Live<'a> {
    pub containers: Containers,
    pub transactions: Transfers,
    pub world: World<'a>,
}
impl Slots for Live<'_> {
    fn size(&mut self, endpoint: Endpoint) -> Option<u32> {
        self.containers
            .at(self.world, endpoint.pos, endpoint.face)?
            .slots()
    }
    fn stack(&mut self, endpoint: Endpoint, slot: u32) -> Option<Vec<u8>> {
        self.containers
            .at(self.world, endpoint.pos, endpoint.face)?
            .stack(slot)
    }
    fn transfer(
        &mut self,
        source: Endpoint,
        slot: u32,
        expected: &[u8],
        target: Endpoint,
        target_slot: u32,
        amount: u32,
    ) -> u32 {
        self.transactions.transfer(
            self.world,
            (source.pos, source.face, slot),
            expected,
            (target.pos, target.face, target_slot),
            amount,
        )
    }
}

pub(crate) fn move_to(
    io: &mut impl Slots,
    source: Endpoint,
    source_slot: u32,
    target: Endpoint,
    original: &Stack,
    amount: u32,
) -> u32 {
    if amount == 0 || source.pos == target.pos {
        return 0;
    }
    let Some(slots) = io.size(target) else {
        return 0;
    };
    if slots > 256 {
        return 0;
    }
    let mut moved = 0;
    for target_slot in 0..slots {
        let left = amount - moved;
        if left == 0 {
            break;
        }
        let Some(full_nbt) = io.stack(source, source_slot) else {
            break;
        };
        let Some(now) = Stack::parse(&full_nbt) else {
            break;
        };
        if !now.same_item(original) || now.count > original.count.saturating_sub(moved) {
            break;
        }
        let count = io.transfer(
            source,
            source_slot,
            &full_nbt,
            target,
            target_slot,
            left.min(now.count),
        );
        if count > left.min(now.count) {
            break;
        }
        moved += count;
    }
    moved
}

pub(crate) fn exact_amount(
    io: &mut impl Slots,
    endpoint: Endpoint,
    resource: &Stack,
) -> Option<u64> {
    let slots = io.size(endpoint)?;
    if slots > 256 {
        return None;
    }
    let mut amount = 0u64;
    for slot in 0..slots {
        if let Some(raw) = io.stack(endpoint, slot) {
            let item = Stack::parse(&raw)?;
            if item.same_item(resource) {
                amount = amount.saturating_add(u64::from(item.count));
            }
        }
    }
    Some(amount)
}

/// `route_configured` with unrestricted destinations.
#[cfg(test)]
pub fn route(io: &mut impl Slots, source: Endpoint, destinations: &[Endpoint], port: &Port) -> u32 {
    let unrestricted: Vec<_> = destinations
        .iter()
        .copied()
        .map(|endpoint| (endpoint, External::default()))
        .collect();
    route_configured(io, source, &unrestricted, port, None)
}

/// A configured External Storage interface can refuse input or extraction,
/// filter exact item components and set destination priority. Each actual
/// source/destination change still goes exclusively through host transfers.
pub fn route_configured(
    io: &mut impl Slots,
    source: Endpoint,
    destinations: &[(Endpoint, External)],
    port: &Port,
    source_policy: Option<&External>,
) -> u32 {
    let Some(source_slots) = io.size(source) else {
        return 0;
    };
    if source_slots > 256 {
        return 0;
    }
    for slot in 0..source_slots {
        let Some(raw) = io.stack(source, slot) else {
            continue;
        };
        let Some(item) = Stack::parse(&raw) else {
            continue;
        };
        if !port.allows(&item)
            || source_policy.is_some_and(|source| !source.can_extract || !source.allows(&item))
        {
            continue;
        }
        let desired = crate::regulator::desired(&port.upgrades, &item);
        let mut quota = port.rate().min(item.count);
        if desired > 0 && source_policy.is_none() {
            let Some(current) = exact_amount(io, source, &item) else {
                continue;
            };
            quota = quota.min(u32::try_from(current.saturating_sub(desired)).unwrap_or(u32::MAX));
        }
        let mut moved = 0u32;
        for (target, policy) in destinations {
            if moved >= quota {
                break;
            }
            if !policy.can_insert || !policy.allows(&item) {
                continue;
            }
            let mut limit = quota - moved;
            if desired > 0 && source_policy.is_some() {
                let Some(current) = exact_amount(io, *target, &item) else {
                    continue;
                };
                limit =
                    limit.min(u32::try_from(desired.saturating_sub(current)).unwrap_or(u32::MAX));
            }
            moved += move_to(io, source, slot, *target, &item, limit);
        }
        if moved > 0 {
            return moved;
        }
    }
    0
}

/// Export tasks follow the configured resource order, independent of the
/// order of external providers or their inventory slots. A fuzzy task selects
/// one exact variant; all subsequent debits retain that variant's components.
#[cfg(test)]
pub fn export_configured(
    io: &mut impl Slots,
    sources: &[(Endpoint, External)],
    target: Endpoint,
    port: &mut Port,
    seed: u64,
) -> bool {
    export_with_missing(io, sources, target, port, seed, |_, _| {})
}

pub fn export_with_missing(
    io: &mut impl Slots,
    sources: &[(Endpoint, External)],
    target: Endpoint,
    port: &mut Port,
    seed: u64,
    mut missing: impl FnMut(&Stack, u64),
) -> bool {
    if !port.allowlist {
        // Existing native saves support an explicit deny list. Preserve that
        // legacy extension without treating it as a released filter task.
        return sources.iter().any(|(source, policy)| {
            route_configured(
                io,
                *source,
                &[(target, External::default())],
                port,
                Some(policy),
            ) > 0
        });
    }
    let tasks: Vec<_> = port.filters.iter().flatten().collect();
    let base_quota = port.rate();
    let autocraft = port
        .upgrades
        .iter()
        .any(|item| item.id == Upgrade::Autocrafting.id());
    if !io.size(target).is_some_and(|size| size > 0 && size <= 256) {
        return false;
    }
    port.scheduling
        .execute(&mut port.index, tasks.len(), seed, |index| {
            let filter = tasks[index];
            let desired = crate::regulator::desired(&port.upgrades, filter);
            let needed = if desired > 0 {
                let Some(current) = exact_amount(io, target, filter) else {
                    return false;
                };
                desired.saturating_sub(current)
            } else {
                u64::from(base_quota)
            };
            let quota = base_quota.min(u32::try_from(needed).unwrap_or(u32::MAX));
            if quota == 0 {
                return false;
            }
            let mut selected: Option<Stack> = None;
            let mut moved = 0u32;
            let mut complete = true;
            for (source, policy) in sources {
                if !policy.can_extract || source.pos == target.pos {
                    continue;
                }
                let Some(size) = io.size(*source).filter(|size| *size <= 256) else {
                    complete = false;
                    continue;
                };
                for slot in 0..size {
                    let Some(raw) = io.stack(*source, slot) else {
                        continue;
                    };
                    let Some(item) = Stack::parse(&raw) else {
                        complete = false;
                        continue;
                    };
                    if !policy.allows(&item) || !matches_filter(filter, &item, port.fuzzy) {
                        continue;
                    }
                    if selected
                        .as_ref()
                        .is_some_and(|selected| !selected.same_item(&item))
                    {
                        continue;
                    }
                    if selected.is_none() {
                        selected = Some(item.clone());
                    }
                    moved += move_to(
                        io,
                        *source,
                        slot,
                        target,
                        &item,
                        (quota - moved).min(item.count),
                    );
                    if moved == quota {
                        return true;
                    }
                }
            }
            if autocraft && complete && selected.is_none() {
                missing(filter, needed);
            }
            moved > 0
        })
}

pub fn external_connections(world: World<'_>, net: &Network) -> Vec<(Endpoint, External)> {
    let connected: Vec<_> = net
        .external
        .iter()
        .filter_map(|&(site, face)| {
            let policy = load_external(world, site)?;
            if !policy.enabled(world.has_neighbor_signal(site)) {
                return None;
            }
            Some((endpoint(site, face)?, policy, site))
        })
        .collect();
    prioritize_external(connected)
}

fn prioritize_external(mut connected: Vec<(Endpoint, External, Pos)>) -> Vec<(Endpoint, External)> {
    connected.sort_by(|left, right| {
        right
            .1
            .priority
            .cmp(&left.1.priority)
            .then_with(|| (left.2.x, left.2.y, left.2.z).cmp(&(right.2.x, right.2.y, right.2.z)))
    });
    let mut seen = std::collections::HashSet::new();
    connected
        .into_iter()
        .filter_map(|(target, policy, _)| seen.insert(target.pos).then_some((target, policy)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Fake {
        bins: HashMap<Pos, Vec<Option<Vec<u8>>>>,
        tamper: bool,
    }
    impl Slots for Fake {
        fn size(&mut self, e: Endpoint) -> Option<u32> {
            Some(self.bins.get(&e.pos)?.len() as u32)
        }
        fn stack(&mut self, e: Endpoint, slot: u32) -> Option<Vec<u8>> {
            self.bins.get(&e.pos)?.get(slot as usize)?.clone()
        }
        fn transfer(
            &mut self,
            source: Endpoint,
            slot: u32,
            expected: &[u8],
            target: Endpoint,
            target_slot: u32,
            amount: u32,
        ) -> u32 {
            if self.tamper {
                self.tamper = false;
                self.bins.get_mut(&source.pos).unwrap()[slot as usize] =
                    Some(item("minecraft:gold_ingot", 9));
            }
            let Some(before) = self.stack(source, slot) else {
                return 0;
            };
            if before != expected {
                return 0;
            }
            let Some(stack) = Stack::parse(&before) else {
                return 0;
            };
            let Some(dest) = self
                .bins
                .get(&target.pos)
                .and_then(|b| b.get(target_slot as usize))
            else {
                return 0;
            };
            let available = match dest {
                Some(existing) => {
                    let Some(existing) = Stack::parse(existing) else {
                        return 0;
                    };
                    if !existing.same_item(&stack) {
                        return 0;
                    }
                    64u32.saturating_sub(existing.count)
                }
                None => 64,
            };
            let moved = amount.min(stack.count).min(available);
            if moved == 0 {
                return 0;
            }
            self.bins.get_mut(&source.pos).unwrap()[slot as usize] = (stack.count > moved)
                .then(|| stack.with_count(stack.count - moved))
                .flatten();
            let bin = self.bins.get_mut(&target.pos).unwrap();
            let previous = bin[target_slot as usize]
                .as_ref()
                .and_then(|b| Stack::parse(b))
                .map_or(0, |s| s.count);
            bin[target_slot as usize] = stack.with_count(previous + moved);
            moved
        }
    }
    fn p(x: i32) -> Pos {
        Pos { x, y: 80, z: 0 }
    }
    fn item(id: &str, count: i32) -> Vec<u8> {
        fastnbt::to_bytes(&Compound::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(count)),
        ]))
        .unwrap()
    }
    #[test]
    fn item_regulators_cap_import_and_export_across_slots() {
        let diamond = Stack::of("minecraft:diamond").unwrap();
        let make = |amount| {
            Stack::parse(
                &fastnbt::to_bytes(&Compound::from([
                    ("id".into(), Value::String(crate::regulator::ID.into())),
                    ("count".into(), Value::Int(1)),
                    (
                        "components".into(),
                        Value::Compound(Compound::from([(
                            "minecraft:custom_data".into(),
                            Value::Compound(Compound::from([(
                                crate::regulator::ID.into(),
                                Value::Compound(Compound::from([
                                    ("amount".into(), Value::Long(amount)),
                                    (
                                        "resource".into(),
                                        fastnbt::from_bytes::<Value>(&diamond.raw).unwrap(),
                                    ),
                                ])),
                            )])),
                        )])),
                    ),
                ]))
                .unwrap(),
            )
            .unwrap()
        };
        let a = Endpoint { pos: p(1), face: 0 };
        let b = Endpoint { pos: p(2), face: 0 };
        let c = Endpoint { pos: p(3), face: 0 };
        let mut f = Fake::default();
        f.bins.insert(
            a.pos,
            vec![
                Some(item("minecraft:diamond", 20)),
                Some(item("minecraft:diamond", 6)),
            ],
        );
        f.bins.insert(b.pos, vec![None, None]);
        f.bins
            .insert(c.pos, vec![Some(item("minecraft:diamond", 2)), None]);
        let mut importer = Port::defaults(false);
        assert!(importer.install_item(&make(11)));
        assert!(importer.install(Upgrade::Stack));
        assert_eq!(route(&mut f, a, &[b], &importer), 15);
        assert_eq!(route(&mut f, a, &[b], &importer), 0);
        assert_eq!(exact_amount(&mut f, a, &diamond), Some(11));
        let mut exporter = Port::defaults(true);
        assert!(exporter.install_item(&make(5)));
        assert!(exporter.install(Upgrade::Stack));
        assert!(exporter.add(&diamond));
        let sources = [(b, External::default())];
        assert!(export_configured(&mut f, &sources, c, &mut exporter, 0));
        assert!(!export_configured(&mut f, &sources, c, &mut exporter, 1));
        assert_eq!(exact_amount(&mut f, c, &diamond), Some(5));
        assert_eq!(exact_amount(&mut f, b, &diamond), Some(12));
    }
    #[test]
    fn exporter_only_requests_missing_resource_not_rejected_transfer() {
        let resource = Stack::of("minecraft:diamond").unwrap();
        let source = Endpoint { pos: p(1), face: 0 };
        let target = Endpoint { pos: p(2), face: 0 };
        let mut fake = Fake::default();
        fake.bins.insert(source.pos, vec![None]);
        fake.bins
            .insert(target.pos, vec![Some(item("minecraft:emerald", 64))]);
        let sources = [(source, External::default())];
        let mut port = Port::defaults(true);
        assert!(port.install(Upgrade::Autocrafting));
        assert!(!port.install(Upgrade::Autocrafting));
        assert!(port.add(&resource));
        let mut root = Compound::new();
        port.encode(&mut root).unwrap();
        assert!(Port::decode(&root, false).is_none());
        let mut port = Port::decode(&root, true).unwrap();
        let mut requests = Vec::new();
        assert!(!export_with_missing(
            &mut fake,
            &sources,
            target,
            &mut port,
            0,
            |item, amount| {
                requests.push((item.id.clone(), amount));
            }
        ));
        assert_eq!(requests, vec![(resource.id.clone(), 1)]);
        fake.bins
            .insert(source.pos, vec![Some(item("minecraft:diamond", 1))]);
        assert!(!export_with_missing(
            &mut fake,
            &sources,
            target,
            &mut port,
            1,
            |_, _| panic!("destination rejection is not a missing resource")
        ));
        fake.bins.remove(&target.pos);
        assert!(!export_with_missing(
            &mut fake,
            &sources,
            target,
            &mut port,
            2,
            |_, _| panic!("unavailable destination")
        ));
    }
    #[test]
    fn exporter_schedules_filter_order_and_accumulates_one_resource_across_providers() {
        let mut f = Fake::default();
        let a = Endpoint { pos: p(1), face: 0 };
        let b = Endpoint { pos: p(2), face: 0 };
        let destination = Endpoint { pos: p(3), face: 0 };
        f.bins.insert(
            a.pos,
            vec![
                Some(item("minecraft:diamond", 64)),
                Some(item("minecraft:emerald", 20)),
                Some(item("minecraft:emerald", 10)),
            ],
        );
        f.bins
            .insert(b.pos, vec![Some(item("minecraft:emerald", 64))]);
        f.bins.insert(destination.pos, vec![None, None, None]);
        let sources = [(a, External::default()), (b, External::default())];
        let mut port = Port::defaults(true);
        port.scheduling = Scheduling::RoundRobin;
        assert!(
            port.filters
                .set(0, Some(&Stack::of("minecraft:emerald").unwrap()))
        );
        assert!(
            port.filters
                .set(7, Some(&Stack::of("minecraft:diamond").unwrap()))
        );
        assert!(port.install(Upgrade::Stack));
        assert!(export_configured(
            &mut f,
            &sources,
            destination,
            &mut port,
            0
        ));
        assert_eq!(port.index, 1);
        assert!(f.bins[&a.pos][1].is_none());
        assert!(f.bins[&a.pos][2].is_none());
        assert_eq!(
            Stack::parse(f.bins[&b.pos][0].as_ref().unwrap())
                .unwrap()
                .count,
            30
        );
        let mut root = Compound::new();
        port.encode(&mut root).unwrap();
        assert!(Port::decode(&root, false).is_none());
        let mut port = Port::decode(&root, true).unwrap();
        assert_eq!(port.index, 1);
        assert!(export_configured(
            &mut f,
            &sources,
            destination,
            &mut port,
            1
        ));
        assert!(f.bins[&a.pos][0].is_none());
        assert_eq!(port.index, 0);
        let items: Vec<_> = f.bins[&destination.pos]
            .iter()
            .flatten()
            .map(|raw| Stack::parse(raw).unwrap())
            .collect();
        assert_eq!(items[0].id, "minecraft:emerald");
        assert_eq!(items[0].count, 64);
        assert_eq!(items[1].id, "minecraft:diamond");
        assert_eq!(items[1].count, 64);
    }

    #[test]
    fn exporter_round_robin_failed_suffix_resets_without_trying_prefix() {
        let mut f = Fake::default();
        let source = Endpoint { pos: p(1), face: 0 };
        let destination = Endpoint { pos: p(2), face: 0 };
        f.bins
            .insert(source.pos, vec![Some(item("minecraft:diamond", 2))]);
        f.bins.insert(destination.pos, vec![None]);
        let mut port = Port::defaults(true);
        port.scheduling = Scheduling::RoundRobin;
        port.index = 1;
        port.add(&Stack::of("minecraft:diamond").unwrap());
        port.add(&Stack::of("minecraft:emerald").unwrap());
        let sources = [(source, External::default())];
        assert!(!export_configured(
            &mut f,
            &sources,
            destination,
            &mut port,
            0
        ));
        assert_eq!(port.index, 0);
        assert!(f.bins[&destination.pos][0].is_none());
        assert!(export_configured(
            &mut f,
            &sources,
            destination,
            &mut port,
            0
        ));
        assert_eq!(port.index, 1);
    }
    #[test]
    fn atomic_move_across_full_and_partial_slots_conserves_every_item() {
        let mut f = Fake::default();
        f.bins
            .insert(p(1), vec![Some(item("minecraft:iron_ingot", 10))]);
        f.bins.insert(
            p(2),
            vec![
                Some(item("minecraft:iron_ingot", 64)),
                Some(item("minecraft:iron_ingot", 63)),
                None,
            ],
        );
        let source = Endpoint { pos: p(1), face: 5 };
        let target = Endpoint { pos: p(2), face: 4 };
        let mut port = Port::defaults(false);
        assert!(port.install(Upgrade::Stack));
        assert_eq!(route(&mut f, source, &[target], &port), 10);
        assert!(f.bins[&p(1)][0].is_none());
        assert_eq!(
            Stack::parse(f.bins[&p(2)][1].as_deref().unwrap())
                .unwrap()
                .count,
            64
        );
        assert_eq!(
            Stack::parse(f.bins[&p(2)][2].as_deref().unwrap())
                .unwrap()
                .count,
            9
        );
    }
    #[test]
    fn changed_full_source_preimage_fails_without_touching_destination() {
        let mut f = Fake {
            tamper: true,
            ..Default::default()
        };
        f.bins
            .insert(p(1), vec![Some(item("minecraft:iron_ingot", 10))]);
        f.bins.insert(p(2), vec![None]);
        let source = Endpoint { pos: p(1), face: 5 };
        let target = Endpoint { pos: p(2), face: 4 };
        assert_eq!(route(&mut f, source, &[target], &Port::defaults(false)), 0);
        assert!(f.bins[&p(2)][0].is_none());
        assert_eq!(
            Stack::parse(f.bins[&p(1)][0].as_deref().unwrap())
                .unwrap()
                .id,
            "minecraft:gold_ingot"
        );
    }
    #[test]
    fn ghost_slots_keep_exact_positions_and_migrate_compact_saves() {
        let plain = Stack::of("minecraft:iron_ingot").unwrap();
        let gold = Stack::of("minecraft:gold_ingot").unwrap();
        let mut filters = Filters::default();
        assert!(filters.set(7, Some(&plain)));
        assert!(filters.add(&gold, &Default::default()));
        assert!(!filters.add(&gold, &Default::default()));
        assert!(filters.remove(&gold));
        assert!(filters.set(5, Some(&plain)));
        let restored = Filters::decode(&filters.encode()).unwrap();
        assert!(restored.0[0].is_none());
        assert!(restored.0[5].as_ref().unwrap().same_item(&plain));
        assert!(restored.0[7].as_ref().unwrap().same_item(&plain));
        assert!(restored.0[8].is_none());
        let legacy = Filters::decode(&[filters.encode()[7].clone()]).unwrap();
        assert!(legacy.0[0].as_ref().unwrap().same_item(&plain));
        assert!(legacy.0[7].is_none());
        assert!(Filters::decode(&[Value::Int(1)]).is_none());
        let mut restored = restored;
        assert!(restored.clear());
        assert!(!restored.clear());
    }

    #[test]
    fn port_filter_requires_configuration_for_export() {
        let diamond = Stack::parse(&item("minecraft:diamond", 1)).unwrap();
        let iron = Stack::parse(&item("minecraft:iron_ingot", 1)).unwrap();
        let mut export = Port::defaults(true);
        assert!(!export.allows(&diamond));
        assert!(export.add(&diamond));
        assert!(export.allows(&diamond));
        assert!(!export.allows(&iron));
        let mut nbt = Compound::new();
        export.encode(&mut nbt).unwrap();
        let restored = Port::decode(&nbt, true).unwrap();
        assert_eq!(restored.filters.iter().flatten().count(), 1);
        assert!(restored.allows(&diamond));
    }
    #[test]
    fn fuzzy_filter_normalizes_only_matching_not_transferred_components() {
        let plain = Stack::of("minecraft:iron_ingot").unwrap();
        let mut fields = plain.key.clone();
        fields.insert("count".into(), Value::Int(3));
        fields.insert(
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:custom_data".into(),
                Value::Compound(Compound::from([("Marker".into(), Value::Int(17))])),
            )])),
        );
        let marked = Stack::parse(&fastnbt::to_bytes(&fields).unwrap()).unwrap();
        let other = Stack::of("minecraft:gold_ingot").unwrap();
        let mut port = Port::defaults(true);
        let mut external = External {
            allowlist: true,
            ..External::default()
        };
        assert!(port.add(&plain));
        assert!(external.add(&plain));
        assert!(!port.allows(&marked));
        assert!(!external.allows(&marked));
        port.fuzzy = true;
        external.fuzzy = true;
        assert!(port.allows(&marked));
        assert!(external.allows(&marked));
        assert!(!port.allows(&other));
        assert!(!external.allows(&other));
        let mut nbt = Compound::new();
        port.encode(&mut nbt).unwrap();
        external.encode(&mut nbt).unwrap();
        let loaded_port = Port::decode(&nbt, true).unwrap();
        let loaded_external = External::decode(&nbt).unwrap();
        assert!(loaded_port.fuzzy && loaded_external.fuzzy);
        let mut io = Fake::default();
        let source = Endpoint { pos: p(1), face: 5 };
        let target = Endpoint { pos: p(2), face: 4 };
        io.bins.insert(source.pos, vec![Some(marked.raw.clone())]);
        io.bins.insert(target.pos, vec![None]);
        assert_eq!(
            route_configured(
                &mut io,
                source,
                &[(target, loaded_external)],
                &loaded_port,
                None
            ),
            1
        );
        let received = Stack::parse(&io.stack(target, 0).unwrap()).unwrap();
        assert_eq!(received.count, 1);
        assert!(received.same_item(&marked));
        let Value::Compound(saved) = nbt.get_mut(POLICY).unwrap() else {
            unreachable!()
        };
        saved.remove("fuzzy");
        assert!(!Port::decode(&nbt, true).unwrap().fuzzy);
        let Value::Compound(saved) = nbt.get_mut(EXTERNAL_POLICY).unwrap() else {
            unreachable!()
        };
        saved.insert("fuzzy".into(), Value::Byte(2));
        assert!(External::decode(&nbt).is_none());
    }
    #[test]
    fn upgrades_are_real_paid_items_with_persisted_rate() {
        let mut port = Port::defaults(false);
        assert_eq!((port.rate(), port.work_tick_rate()), (1, 9));
        assert!(port.install(Upgrade::Speed));
        assert_eq!((port.rate(), port.work_tick_rate()), (1, 7));
        assert!(port.install(Upgrade::Speed));
        assert_eq!((port.rate(), port.work_tick_rate()), (1, 5));
        assert!(port.install(Upgrade::Stack));
        assert_eq!((port.rate(), port.work_tick_rate()), (64, 5));
        assert!(!port.install(Upgrade::Stack));
        let mut root = Compound::new();
        port.encode(&mut root).unwrap();
        let restored = Port::decode(&root, false).unwrap();
        assert_eq!((restored.rate(), restored.work_tick_rate()), (64, 5));
        assert_eq!(
            restored
                .upgrades
                .iter()
                .map(|u| u.id.as_str())
                .collect::<Vec<_>>(),
            vec![
                Upgrade::Speed.id(),
                Upgrade::Speed.id(),
                Upgrade::Stack.id()
            ]
        );
        if let Some(Value::Compound(saved)) = root.get_mut(POLICY) {
            saved.insert("rate".into(), Value::Int(4));
        }
        assert!(Port::decode(&root, false).is_none());
    }

    #[test]
    fn upgrade_slots_round_trip_components_and_migrate_plain_ids() {
        let mut fields = Stack::of(Upgrade::Speed.id()).unwrap().key;
        fields.insert("count".into(), Value::Int(2));
        fields.insert(
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:custom_name".into(),
                Value::String("Paid upgrade".into()),
            )])),
        );
        let paid = Stack::parse(&fastnbt::to_bytes(&fields).unwrap()).unwrap();
        let mut port = Port::defaults(false);
        assert!(port.install_item(&paid));
        assert_eq!(port.upgrades[0].count, 1);
        let mut root = Compound::new();
        port.encode(&mut root).unwrap();
        let mut loaded = Port::decode(&root, false).unwrap();
        assert!(loaded.upgrades.remove(0).same_item(&paid));
        let Value::Compound(saved) = root.get_mut(POLICY).unwrap() else {
            unreachable!()
        };
        saved.insert(
            "upgrades".into(),
            Value::List(vec![Value::String(Upgrade::Speed.id().into())]),
        );
        let legacy = Port::decode(&root, false).unwrap();
        assert_eq!(legacy.work_tick_rate(), 7);
        assert!(legacy.upgrades[0].same_item(&Stack::of(Upgrade::Speed.id()).unwrap()));
    }

    #[test]
    fn legacy_speed_rate_migrates_and_four_speed_upgrades_tick_every_tick() {
        let mut port = Port::defaults(false);
        let mut root = Compound::new();
        for interval in [7, 5, 3, 1] {
            assert!(port.install(Upgrade::Speed));
            assert_eq!((port.rate(), port.work_tick_rate()), (1, interval));
        }
        assert!(!port.install(Upgrade::Stack));
        port.encode(&mut root).unwrap();
        if let Some(Value::Compound(saved)) = root.get_mut(POLICY) {
            saved.insert("rate".into(), Value::Int(20));
        }
        let restored = Port::decode(&root, false).unwrap();
        assert_eq!((restored.rate(), restored.work_tick_rate()), (1, 1));
        restored.encode(&mut root).unwrap();
        let Value::Compound(saved) = &root[POLICY] else {
            panic!("missing policy")
        };
        assert_eq!(saved["rate"], Value::Int(1));
    }

    #[test]
    fn redstone_modes_roundtrip_for_both_port_roles_and_external_storage() {
        for mode in [Redstone::Ignore, Redstone::High, Redstone::Low] {
            for exporter in [false, true] {
                let mut port = Port::defaults(exporter);
                port.redstone = mode;
                let mut root = Compound::new();
                port.encode(&mut root).unwrap();
                let restored = Port::decode(&root, exporter).unwrap();
                assert_eq!(restored.redstone, mode);
                for powered in [false, true] {
                    assert_eq!(restored.enabled(powered), mode.active(powered));
                }
            }
            let policy = External {
                redstone: mode,
                ..External::default()
            };
            let mut root = Compound::new();
            policy.encode(&mut root).unwrap();
            let restored = External::decode(&root).unwrap();
            assert_eq!(restored.redstone, mode);
            for powered in [false, true] {
                assert_eq!(restored.enabled(powered), mode.active(powered));
            }
        }
    }

    #[test]
    fn external_policy_saved_access_filters_and_bounds_fail_closed() {
        let diamond = Stack::parse(&item("minecraft:diamond", 1)).unwrap();
        let iron = Stack::parse(&item("minecraft:iron_ingot", 1)).unwrap();
        let mut policy = External::default();
        assert!(policy.can_insert && policy.can_extract);
        assert!(policy.allows(&diamond));
        policy.allowlist = true;
        assert!(!policy.allows(&diamond));
        policy.allowlist = false;
        assert!(policy.allows(&diamond));
        let empty_allowlist = External {
            allowlist: true,
            ..External::default()
        };
        let mut empty_nbt = Compound::new();
        empty_allowlist.encode(&mut empty_nbt).unwrap();
        let restored_empty_allowlist = External::decode(&empty_nbt).unwrap();
        assert!(!restored_empty_allowlist.allows(&diamond));
        assert!(policy.add(&diamond));
        policy.allowlist = true;
        policy.priority = -17;
        policy.can_extract = false;
        policy.redstone = Redstone::High;
        assert!(policy.allows(&diamond));
        assert!(!policy.allows(&iron));
        assert!(!policy.enabled(false));
        assert!(policy.enabled(true));
        let mut nbt = Compound::from([("foreign".into(), Value::Int(37))]);
        policy.encode(&mut nbt).unwrap();
        let roundtrip: Compound = fastnbt::from_bytes(&fastnbt::to_bytes(&nbt).unwrap()).unwrap();
        let restored = External::decode(&roundtrip).unwrap();
        assert_eq!(restored.priority, -17);
        assert!(!restored.can_extract);
        assert!(restored.can_insert);
        assert_eq!(restored.redstone, Redstone::High);
        assert_eq!(restored.filters.iter().flatten().count(), 1);
        assert_eq!(roundtrip.get("foreign"), Some(&Value::Int(37)));

        let mut malformed = roundtrip.clone();
        if let Some(Value::Compound(saved)) = malformed.get_mut(EXTERNAL_POLICY) {
            saved.insert("priority".into(), Value::Int(1001));
        }
        assert!(External::decode(&malformed).is_none());
        if let Some(Value::Compound(saved)) = malformed.get_mut(EXTERNAL_POLICY) {
            saved.insert("priority".into(), Value::Int(0));
            saved.insert("filters".into(), Value::String("wrong type".into()));
        }
        assert!(External::decode(&malformed).is_none());
    }

    #[test]
    fn external_insert_and_extract_permissions_enforced_before_host_transfer() {
        let source = Endpoint { pos: p(1), face: 5 };
        let sink = Endpoint { pos: p(2), face: 4 };
        let mut storage = Fake::default();
        storage
            .bins
            .insert(p(1), vec![Some(item("minecraft:diamond", 8))]);
        storage.bins.insert(p(2), vec![None]);
        let importer = Port::defaults(false);
        let mut source_policy = External {
            can_extract: false,
            ..External::default()
        };
        assert_eq!(
            route_configured(
                &mut storage,
                source,
                &[(sink, External::default())],
                &importer,
                Some(&source_policy),
            ),
            0
        );
        assert!(storage.bins[&p(2)][0].is_none());
        source_policy.can_extract = true;
        let mut sink_policy = External {
            can_insert: false,
            ..External::default()
        };
        assert_eq!(
            route_configured(
                &mut storage,
                source,
                &[(sink, sink_policy.clone())],
                &importer,
                Some(&source_policy),
            ),
            0
        );
        sink_policy.can_insert = true;
        sink_policy.allowlist = true;
        assert_eq!(
            route_configured(
                &mut storage,
                source,
                &[(sink, sink_policy.clone())],
                &importer,
                Some(&source_policy),
            ),
            0
        );
        assert!(sink_policy.add(&Stack::parse(&item("minecraft:diamond", 1)).unwrap()));
        sink_policy.allowlist = false;
        assert_eq!(
            route_configured(
                &mut storage,
                source,
                &[(sink, sink_policy.clone())],
                &importer,
                Some(&source_policy),
            ),
            0
        );
        sink_policy.allowlist = true;
        assert_eq!(
            route_configured(
                &mut storage,
                source,
                &[(sink, sink_policy)],
                &importer,
                Some(&source_policy),
            ),
            1
        );
        assert_eq!(
            Stack::parse(storage.bins[&p(1)][0].as_deref().unwrap())
                .unwrap()
                .count,
            7,
        );
        assert_eq!(
            Stack::parse(storage.bins[&p(2)][0].as_deref().unwrap())
                .unwrap()
                .count,
            1,
        );
    }

    #[test]
    fn priority_order_and_shared_inventory_dedup_stable_across_discovery_orders() {
        let a = Endpoint { pos: p(1), face: 4 };
        let duplicate = Endpoint { pos: p(1), face: 5 };
        let b = Endpoint { pos: p(2), face: 4 };
        let c = Endpoint { pos: p(3), face: 4 };
        let high = External {
            priority: 10,
            ..External::default()
        };
        let low = External {
            priority: -2,
            ..External::default()
        };
        let tie = External {
            priority: 10,
            ..External::default()
        };
        let originals = vec![
            (b, low, p(9)),
            (c, tie, p(6)),
            (a, high.clone(), p(5)),
            (duplicate, high, p(4)),
        ];
        let output = prioritize_external(originals.clone());
        let reverse = prioritize_external(originals.into_iter().rev().collect());
        let expected = vec![a.pos, c.pos, b.pos];
        assert_eq!(
            output.iter().map(|entry| entry.0.pos).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(
            reverse.iter().map(|entry| entry.0.pos).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(output[0].0.face, duplicate.face);
        assert_eq!(output[0].1.priority, 10);
        assert_eq!(output[2].1.priority, -2);
    }
}
