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
use std::{cmp::Reverse, collections::HashMap};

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
    pub insert_priority: i32,
    pub extract_priority: i32,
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
            insert_priority: 0,
            extract_priority: 0,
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
    pub fn priority(&self, insert: bool) -> i32 {
        if insert {
            self.insert_priority
        } else {
            self.extract_priority
        }
    }

    pub fn permits_item(&self, item: &Stack, insert: bool) -> bool {
        if insert {
            self.can_insert && self.allows(item)
        } else {
            self.can_extract
        }
    }

    /// Original External Storage filters apply only to new fluid insertion.
    /// Extraction still requires the enabled access mode and real sided quote.
    pub fn permits_fluid(&self, fluid: &Resource, insert: bool) -> bool {
        if insert {
            self.can_insert && self.allows_fluid(fluid)
        } else {
            self.can_extract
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
    fn allows_fluid(&self, fluid: &Resource) -> bool {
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
        let (insert_priority, extract_priority) = match (
            raw.get("priority"),
            raw.get("insert_priority"),
            raw.get("extract_priority"),
        ) {
            (Some(Value::Int(priority)), None, None) => (*priority, *priority),
            (None | Some(Value::Int(_)), Some(Value::Int(insert)), Some(Value::Int(extract))) => {
                (*insert, *extract)
            }
            _ => return None,
        };
        let (
            Some(Value::Byte(allow)),
            Some(Value::Byte(insert)),
            Some(Value::Byte(extract)),
            Some(Value::Byte(signal)),
            Some(Value::List(patterns)),
        ) = (
            raw.get("allow"),
            raw.get("insert"),
            raw.get("extract"),
            raw.get("signal"),
            raw.get("filters"),
        )
        else {
            return None;
        };
        if patterns.len() > 9 {
            return None;
        }
        let filters = Filters::decode(patterns)?;
        let fluid_filters = decode_fluid_filters(raw, &filters)?;
        Some(Self {
            insert_priority,
            extract_priority,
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
        let mut raw = Compound::from([
            ("allow".into(), Value::Byte(i8::from(self.allowlist))),
            ("fuzzy".into(), Value::Byte(i8::from(self.fuzzy))),
            ("insert".into(), Value::Byte(i8::from(self.can_insert))),
            ("extract".into(), Value::Byte(i8::from(self.can_extract))),
            ("signal".into(), Value::Byte(self.redstone.id())),
            ("filters".into(), Value::List(self.filters.encode())),
            (
                "fluid_filters".into(),
                encode_fluid_filters(&self.fluid_filters)?,
            ),
            ("fluid_edit".into(), Value::Byte(i8::from(self.fluid_edit))),
        ]);
        if self.insert_priority == self.extract_priority {
            raw.insert("priority".into(), Value::Int(self.insert_priority));
        } else {
            raw.insert("insert_priority".into(), Value::Int(self.insert_priority));
            raw.insert("extract_priority".into(), Value::Int(self.extract_priority));
        }
        root.insert(EXTERNAL_POLICY.into(), Value::Compound(raw));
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
        set_resource_filter_with(
            &mut self.filters,
            &mut self.fluid_filters,
            self.fluid_edit,
            index,
            item,
            fluid_storage::filter_sample,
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

pub(crate) fn set_resource_filter(
    items: &mut Filters,
    fluids: &mut [Option<Resource>; FILTER_SLOTS],
    fluid_edit: bool,
    index: usize,
    item: Option<&Stack>,
) -> bool {
    set_resource_filter_with(
        items,
        fluids,
        fluid_edit,
        index,
        item,
        fluid_storage::from_bucket,
    )
}

fn set_resource_filter_with(
    items: &mut Filters,
    fluids: &mut [Option<Resource>; FILTER_SLOTS],
    fluid_edit: bool,
    index: usize,
    item: Option<&Stack>,
    sample_fluid: fn(&Stack) -> Option<Resource>,
) -> bool {
    let Some(slot) = fluids.get_mut(index) else {
        return false;
    };
    if let Some(fluid) = item.filter(|_| fluid_edit).and_then(sample_fluid) {
        let changed = slot.as_ref() != Some(&fluid);
        *slot = Some(fluid);
        return items.set(index, None) || changed;
    }
    let removed = slot.take().is_some();
    items.set(index, item) || removed
}

pub(crate) fn clear_resource_filters(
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

pub(crate) fn fluid_edit(saved: &Compound) -> Option<bool> {
    match saved.get("fluid_edit") {
        None | Some(Value::Byte(0)) => Some(false),
        Some(Value::Byte(1)) => Some(true),
        _ => None,
    }
}

pub(crate) fn decode_fluid_filters(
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

pub(crate) fn encode_fluid_filters(fluids: &[Option<Resource>; FILTER_SLOTS]) -> Option<Value> {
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

pub(crate) enum Provider<'a> {
    Physical(Endpoint, &'a External),
    Digital(&'a crate::storage_policy::Target),
}

impl Provider<'_> {
    pub fn order(&self, insert: bool) -> (Reverse<i32>, bool) {
        match self {
            Self::Physical(_, policy) => (Reverse(policy.priority(insert)), insert),
            Self::Digital(target) => (
                Reverse(if insert {
                    target.policy.insert_priority
                } else {
                    target.policy.extract_priority
                }),
                !insert,
            ),
        }
    }
}

/// Share the cable order with player transfers. Ties fill disks first on
/// insertion and drain external slots first on extraction.
pub(crate) fn providers<'a>(
    external: &'a [(Endpoint, External)],
    digital: &'a [crate::storage_policy::Target],
    insert: bool,
) -> Vec<Provider<'a>> {
    let mut providers: Vec<_> = external
        .iter()
        .map(|(at, policy)| Provider::Physical(*at, policy))
        .chain(digital.iter().map(Provider::Digital))
        .collect();
    providers.sort_by_key(|provider| provider.order(insert));
    providers
}

/// Paid local and outbound providers share their normal priority order.
pub(crate) struct MachineProvider<'a> {
    pub provider: Provider<'a>,
    pub link: Option<crate::bridge::MachineLink>,
}

pub(crate) fn machine_providers<'a>(
    external: &'a [(Endpoint, External)],
    digital: &'a [crate::storage_policy::Target],
    outbound: &'a [crate::bridge::OutboundTarget],
    insert: bool,
) -> Vec<MachineProvider<'a>> {
    let mut sources = providers(external, digital, insert)
        .into_iter()
        .map(|provider| MachineProvider {
            provider,
            link: None,
        })
        .chain(outbound.iter().map(|target| MachineProvider {
            provider: Provider::Digital(&target.target),
            link: Some(crate::bridge::MachineLink::Outbound(target.link)),
        }))
        .collect::<Vec<_>>();
    if !outbound.is_empty() {
        // Stable ties preserve the normal same-kind order.
        sources.sort_by_key(|source| source.provider.order(insert));
    }
    sources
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
            || source_policy.is_some_and(|source| !source.permits_item(&item, false))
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
            if !policy.permits_item(&item, true) {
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

/// A failed settlement is not necessarily a destination refusal. Observe a
/// complete, simulated sided insertion before assigning the refusal icon.
pub(crate) fn accepts_item(io: &Live<'_>, target: Endpoint, item: &Stack) -> Option<bool> {
    let container = io.containers.at(io.world, target.pos, target.face)?;
    let slots = container.slots().filter(|size| *size <= 256)?;
    let offered = crate::mixed_export::native_stack(item, 1)?;
    let mut complete = true;
    for slot in 0..slots {
        match container.insert(slot, &offered, true) {
            Some(rest) if rest.is_empty() => return Some(true),
            Some(rest) => {
                complete &=
                    Stack::parse(&rest).is_some_and(|left| left.count == 1 && left.same_item(item));
            }
            None => complete = false,
        }
    }
    complete.then_some(false)
}

pub fn export_with_missing(
    io: &mut Live<'_>,
    sources: &[(Endpoint, External)],
    target: Endpoint,
    port: &mut Port,
    seed: u64,
    mut missing: impl FnMut(&Stack, u64) -> crate::export_status::Status,
    changes: &mut crate::export_status::Changes,
) -> bool {
    use crate::export_status::Status;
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
                changes[index] = Some(Status::Neutral);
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
                    if !matches_filter(filter, &item, port.fuzzy) {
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
                        changes[index] = Some(Status::Exported);
                        return true;
                    }
                }
            }
            changes[index] = if moved > 0 {
                Some(Status::Exported)
            } else if let Some(item) = selected {
                (accepts_item(io, target, &item) == Some(false)).then_some(Status::Refused)
            } else if complete {
                Some(if autocraft {
                    missing(filter, needed)
                } else {
                    Status::Missing
                })
            } else {
                None
            };
            moved > 0
        })
}

pub fn external_connections(
    world: World<'_>,
    net: &Network,
    insert: bool,
) -> Vec<(Endpoint, External)> {
    external_connections_at(world, net.external.iter().copied(), insert)
}

pub(crate) fn external_connections_at(
    world: World<'_>,
    sites: impl IntoIterator<Item = (Pos, u8)>,
    insert: bool,
) -> Vec<(Endpoint, External)> {
    connections(world, sites, false, insert)
}

/// Unloaded or unknown providers cannot participate in a saved-cell operation.
pub(crate) fn has_unplanned_external(world: World<'_>, net: &Network) -> bool {
    net.external.iter().any(|&(pos, face)| {
        let mut state = [moddedmc_api::content::UNLOADED_STATE];
        !endpoint(pos, face).is_some_and(|target| {
            world.read(&[target.pos], &mut state) && crate::blocks::is_interface(state[0])
        })
    })
}

/// Same-mod Interfaces use the storage cell path, including for Grid clicks.
pub(crate) fn interface_connections(
    world: World<'_>,
    net: &Network,
    insert: bool,
) -> Vec<(Endpoint, External)> {
    connections(world, net.external.iter().copied(), true, insert)
}

fn connections(
    world: World<'_>,
    sites: impl IntoIterator<Item = (Pos, u8)>,
    interfaces: bool,
    insert: bool,
) -> Vec<(Endpoint, External)> {
    let connected: Vec<_> = sites
        .into_iter()
        .filter_map(|(site, face)| {
            let target = endpoint(site, face)?;
            let mut state = [moddedmc_api::content::UNLOADED_STATE];
            if !world.read(&[target.pos], &mut state)
                || crate::blocks::is_interface(state[0]) != interfaces
            {
                return None;
            }
            let policy = load_external(world, site)?;
            if !policy.enabled(world.has_neighbor_signal(site)) {
                return None;
            }
            Some((target, policy, site))
        })
        .collect();
    prioritize_external(connected, insert)
}

fn prioritize_external(
    mut connected: Vec<(Endpoint, External, Pos)>,
    insert: bool,
) -> Vec<(Endpoint, External)> {
    connected.sort_by(|left, right| {
        right
            .1
            .priority(insert)
            .cmp(&left.1.priority(insert))
            .then_with(|| (left.2.x, left.2.y, left.2.z).cmp(&(right.2.x, right.2.y, right.2.z)))
    });
    let mut seen = std::collections::HashSet::new();
    connected
        .into_iter()
        .filter_map(|(target, policy, _)| seen.insert(target.pos).then_some((target, policy)))
        .collect()
}

#[cfg(test)]
mod external_policy_tests {
    use super::*;

    #[test]
    fn external_priorities_migrate_legacy_and_preserve_signed_pair() {
        let mut root = Compound::new();
        External {
            insert_priority: i32::MIN,
            extract_priority: i32::MIN,
            ..External::default()
        }
        .encode(&mut root)
        .unwrap();
        let Value::Compound(saved) = &root[EXTERNAL_POLICY] else {
            panic!("expected External policy");
        };
        assert_eq!(saved.get("priority"), Some(&Value::Int(i32::MIN)));
        assert!(!saved.contains_key("insert_priority"));
        let mut policy = External::decode(&root).unwrap();
        assert_eq!(policy.priority(true), i32::MIN);
        assert_eq!(policy.priority(false), i32::MIN);

        policy.extract_priority = i32::MAX;
        policy.encode(&mut root).unwrap();
        let policy = External::decode(&root).unwrap();
        assert_eq!(policy.priority(true), i32::MIN);
        assert_eq!(policy.priority(false), i32::MAX);
        let Some(Value::Compound(saved)) = root.get_mut(EXTERNAL_POLICY) else {
            panic!("expected External policy");
        };
        assert!(!saved.contains_key("priority"));
        saved.remove("extract_priority");
        assert!(External::decode(&root).is_none());
    }

    #[test]
    fn fluid_filter_is_input_only_and_preserves_exact_variants() {
        let water = Resource {
            id: "minecraft:water".into(),
            components: Compound::new(),
        };
        let lava = Resource {
            id: "minecraft:lava".into(),
            components: Compound::new(),
        };
        let mut marked = water.clone();
        marked.components.insert(
            "minecraft:custom_data".into(),
            Value::Compound(Compound::from([("Marker".into(), Value::Int(12))])),
        );
        let mut policy = External {
            allowlist: true,
            ..External::default()
        };
        policy.fluid_filters[0] = Some(water.clone());
        assert!(policy.permits_fluid(&water, true));
        assert!(!policy.permits_fluid(&marked, true));
        assert!(!policy.permits_fluid(&lava, true));
        assert!(policy.permits_fluid(&marked, false));
        assert!(policy.permits_fluid(&lava, false));
        policy.fuzzy = true;
        assert!(policy.permits_fluid(&marked, true));
        policy.can_extract = false;
        assert!(!policy.permits_fluid(&water, false));
        assert!(policy.permits_fluid(&water, true));
        policy.can_insert = false;
        assert!(!policy.permits_fluid(&water, true));
    }

    #[test]
    fn external_filter_is_input_only_but_access_still_gates_both_directions() {
        let stone = Stack::of("minecraft:stone").unwrap();
        let dirt = Stack::of("minecraft:dirt").unwrap();
        let mut policy = External {
            allowlist: true,
            ..External::default()
        };
        assert!(policy.filters.set(0, Some(&stone)));
        assert!(policy.permits_item(&stone, true));
        assert!(!policy.permits_item(&dirt, true));
        assert!(policy.permits_item(&dirt, false));
        policy.can_extract = false;
        assert!(!policy.permits_item(&dirt, false));
        assert!(policy.permits_item(&stone, true));
        policy.can_insert = false;
        assert!(!policy.permits_item(&stone, true));
    }

    #[test]
    fn external_canonical_bank_resolves_priority_for_actual_direction() {
        let bank = Pos { x: 4, y: 100, z: 8 };
        let left = Endpoint { pos: bank, face: 4 };
        let right = Endpoint { pos: bank, face: 5 };
        let left_policy = External {
            insert_priority: i32::MAX,
            extract_priority: i32::MIN,
            ..External::default()
        };
        let right_policy = External {
            insert_priority: i32::MIN,
            extract_priority: i32::MAX,
            ..External::default()
        };
        let paths = vec![
            (left, left_policy, Pos { x: 3, ..bank }),
            (right, right_policy, Pos { x: 5, ..bank }),
        ];
        let insert = prioritize_external(paths.clone(), true);
        let extract = prioritize_external(paths, false);
        assert_eq!(insert.len(), 1);
        assert_eq!(extract.len(), 1);
        assert_eq!(insert[0].0, left);
        assert_eq!(extract[0].0, right);
    }
}
