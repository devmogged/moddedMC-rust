//! Refined Storage 3.2.1 Interface. Filters are samples, exported resources have real owners.

pub(crate) mod automation;
mod fluids;
pub(crate) mod menu;
mod routing;

use crate::{
    Runtime, Stack, blocks,
    constructor::AUTOCRAFTING_UPGRADE,
    fluid_storage::{self, BUCKET, Record},
    release_layouts::INTERFACE_SLOTS as FILTER_SLOTS,
    settings::{Compound, Settings},
    storage_policy::Redstone,
    transfer::matches_filter,
};
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{NativeBlockDrop, World},
};

pub(crate) const ID: &str = crate::release_machine_owners::INTERFACE[0];
const KEY: &str = "refinedstorage_interface";
pub(crate) const FLUID_LIMIT: u64 = BUCKET * 16;

#[derive(Clone, Debug)]
pub(crate) enum Entry {
    Item(Stack),
    Fluid(Record),
}

impl Entry {
    fn amount(&self) -> u64 {
        match self {
            Self::Item(s) => u64::from(s.count),
            Self::Fluid(r) => r.amount,
        }
    }

    fn with_amount(&self, amount: u64) -> Option<Self> {
        match self {
            Self::Item(s) => Some(Self::Item(Stack::parse(
                &s.with_count(u32::try_from(amount).ok()?)?,
            )?)),
            Self::Fluid(r) => (1..=FLUID_LIMIT).contains(&amount).then(|| {
                Self::Fluid(Record {
                    resource: r.resource.clone(),
                    amount,
                })
            }),
        }
    }

    fn matches(&self, other: &Self, fuzzy: bool) -> bool {
        match (self, other) {
            (Self::Item(a), Self::Item(b)) => matches_filter(a, b, fuzzy),
            (Self::Fluid(a), Self::Fluid(b)) => {
                a.resource == b.resource || (fuzzy && a.resource.id == b.resource.id)
            }
            _ => false,
        }
    }

    fn read(value: &Value) -> Option<Self> {
        match value {
            Value::List(_) => {
                let mut records = fluid_storage::decode_records(value)?;
                if records.len() != 1 {
                    return None;
                }
                let record = records.pop()?;
                (record.amount <= FLUID_LIMIT).then_some(Self::Fluid(record))
            }
            Value::Compound(_) => {
                let stack = Stack::parse(&fastnbt::to_bytes(value).ok()?)?;
                (stack.count <= 99).then_some(Self::Item(stack))
            }
            _ => None,
        }
    }

    fn value(&self) -> Option<Value> {
        match self {
            Self::Item(s) => fastnbt::from_bytes(&s.raw).ok(),
            Self::Fluid(r) => Some(fluid_storage::encode_records(std::slice::from_ref(r))),
        }
    }
}

pub(crate) type Slots = [Option<Entry>; FILTER_SLOTS];

#[derive(Default)]
pub(crate) struct Interface {
    pub(crate) requested: Slots,
    pub(crate) stock: Slots,
    pub(crate) upgrade: Option<Stack>,
    pub(crate) redstone: Redstone,
    pub(crate) fuzzy: bool,
    pub(crate) fluid_edit: bool,
}

impl Interface {
    pub(crate) fn install(&mut self, stack: &Stack) -> bool {
        if stack.id != AUTOCRAFTING_UPGRADE || self.upgrade.is_some() {
            return false;
        }
        self.upgrade = stack.with_count(1).and_then(|raw| Stack::parse(&raw));
        self.upgrade.is_some()
    }

    fn from_nbt(bytes: &[u8]) -> Option<Self> {
        Self::decode(&fastnbt::from_bytes(bytes).ok()?)
    }

    fn replacement(&self, before: &[u8]) -> Option<Vec<u8>> {
        let mut root = fastnbt::from_bytes(before).ok()?;
        self.encode(&mut root)?;
        fastnbt::to_bytes(&root).ok()
    }

    fn work(&self, slot: usize) -> Option<Move> {
        let want = self.requested[slot].as_ref();
        let got = self.stock[slot].as_ref();
        let (resource, amount, insert) = match (want, got) {
            (None, None) => return None,
            (Some(want), None) => (want, want.amount(), false),
            (Some(want), Some(got)) if got.matches(want, self.fuzzy) => {
                // Once a fuzzy slot has a variant, only that exact variant may top it up.
                (
                    got,
                    want.amount().abs_diff(got.amount()),
                    got.amount() > want.amount(),
                )
            }
            (_, Some(got)) => (got, got.amount(), true),
        };
        (amount > 0).then(|| Move {
            slot,
            resource: resource.clone(),
            amount,
            insert,
            fuzzy: self.fuzzy && got.is_none(),
        })
    }
}

struct Move {
    slot: usize,
    resource: Entry,
    amount: u64,
    insert: bool,
    fuzzy: bool,
}

impl Move {
    fn apply(&self, state: &mut Interface, actual: &Entry, amount: u64) -> Option<()> {
        if amount == 0 || amount > self.amount || !self.resource.matches(actual, self.fuzzy) {
            return None;
        }
        let cell = &mut state.stock[self.slot];
        if cell.as_ref().is_some_and(|s| !s.matches(actual, false)) {
            return None;
        }
        let current = cell.as_ref().map_or(0, Entry::amount);
        let left = if self.insert {
            current.checked_sub(amount)?
        } else {
            current.checked_add(amount)?
        };
        *cell = if left == 0 {
            None
        } else {
            Some(actual.with_amount(left)?)
        };
        Some(())
    }
}

impl Settings for Interface {
    fn decode(root: &Compound) -> Option<Self> {
        let Some(saved) = root.get(KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(saved) = saved else {
            return None;
        };
        let flag = |name| match saved.get(name) {
            None | Some(Value::Byte(0)) => Some(false),
            Some(Value::Byte(1)) => Some(true),
            _ => None,
        };
        let mut state = Self {
            fuzzy: flag("fuzzy")?,
            fluid_edit: flag("fluid_edit")?,
            redstone: match saved.get("redstone") {
                None => Redstone::Ignore,
                Some(Value::Byte(mode)) => Redstone::from_id(*mode)?,
                _ => return None,
            },
            ..Default::default()
        };
        for (key, slots) in [
            ("requested", &mut state.requested),
            ("stock", &mut state.stock),
        ] {
            let Some(raw) = saved.get(key) else { continue };
            let Value::Compound(entries) = raw else {
                return None;
            };
            if entries.len() > FILTER_SLOTS {
                return None;
            }
            for (index, value) in entries {
                let slot = index.parse::<usize>().ok()?;
                if index != &slot.to_string() {
                    return None;
                }
                *slots.get_mut(slot)? = Some(Entry::read(value)?);
            }
        }
        if let Some(item) = saved.get("upgrade") {
            let Entry::Item(stack) = Entry::read(item)? else {
                return None;
            };
            if stack.id != AUTOCRAFTING_UPGRADE || stack.count != 1 {
                return None;
            }
            state.upgrade = Some(stack);
        }
        Some(state)
    }

    fn encode(&self, root: &mut Compound) -> Option<()> {
        let mut saved = Compound::from([
            ("fuzzy".into(), Value::Byte(i8::from(self.fuzzy))),
            ("fluid_edit".into(), Value::Byte(i8::from(self.fluid_edit))),
            ("redstone".into(), Value::Byte(self.redstone.id())),
        ]);
        for (key, slots) in [("requested", &self.requested), ("stock", &self.stock)] {
            let mut entries = Compound::new();
            for (index, entry) in slots.iter().enumerate() {
                if let Some(entry) = entry {
                    entries.insert(index.to_string(), entry.value()?);
                }
            }
            saved.insert(key.into(), Value::Compound(entries));
        }
        if let Some(stack) = &self.upgrade {
            saved.insert("upgrade".into(), fastnbt::from_bytes(&stack.raw).ok()?);
        }
        root.insert(KEY.into(), Value::Compound(saved));
        Some(())
    }
}

pub(crate) fn tick_cached(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    state: u32,
    networks: &mut Vec<crate::network::Network>,
) {
    let Some(mut before) = world.entity_snapshot(site).filter(|s| s.state == state) else {
        return;
    };
    let Some(config) = Interface::from_nbt(&before.nbt) else {
        return;
    };
    menu::observe(world, site, &before);
    let enabled = config.redstone == Redstone::Ignore
        || config.redstone.active(world.has_neighbor_signal(site));
    let net_index = if enabled {
        if let Some(index) = networks
            .iter()
            .position(|net| net.nodes.contains_key(&site))
        {
            Some(index)
        } else {
            crate::graph(api, world, site).ok().map(|net| {
                networks.push(net);
                networks.len() - 1
            })
        }
    } else {
        None
    };
    if blocks::powered(api.content, state) != net_index.is_some()
        && let Some((definition, _)) = blocks::kind(api.content, state)
        && let Some(next) = blocks::state(api.content, &definition, 0, net_index.is_some())
    {
        if !world.compare_state(site, state, next) {
            return;
        }
        let Some(active) = world.entity_snapshot(site).filter(|s| {
            s.state == next && s.nbt == before.nbt && s.incarnation == before.incarnation
        }) else {
            return;
        };
        before = active;
    }
    if let Some(index) = net_index {
        let _ = routing::work(api, world, site, &networks[index], before, config);
    }
}

pub(crate) fn drops(ctx: NativeBlockDrop<'_>) -> Option<Vec<Vec<u8>>> {
    if blocks::node(crate::RUNTIME.get()?.content, ctx.state)?.role != crate::Role::Interface
        || Stack::parse(ctx.stack)?.id != ID
    {
        return None;
    }
    let state = Interface::from_nbt(ctx.block_entity?)?;
    let mut drops = vec![ctx.stack.to_vec()];
    for entry in state.stock.into_iter().flatten() {
        if let Entry::Item(item) = entry {
            drops.push(item.raw);
        }
    }
    drops.extend(state.upgrade.map(|stack| stack.raw));
    Some(drops)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fluid_storage::Resource;

    #[test]
    fn fuzzy_stock_pins_the_first_variant_until_emptied() {
        let plain = Entry::Item(Stack::of("minecraft:emerald").unwrap());
        let tagged = Entry::read(&fastnbt::nbt!({
            "id":"minecraft:emerald", "count":1,
            "components":{"minecraft:custom_data":{"mark":9}}
        }))
        .unwrap();
        let mut state = Interface {
            fuzzy: true,
            ..Default::default()
        };
        state.requested[5] = plain.with_amount(8);
        let first = state.work(5).unwrap();
        first.apply(&mut state, &tagged, 3).unwrap();
        let fill = state.work(5).unwrap();
        assert!(fill.apply(&mut state, &plain, 5).is_none());
        assert!(fill.apply(&mut state, &tagged, 6).is_none());
        fill.apply(&mut state, &tagged, 5).unwrap();
        assert!(state.work(5).is_none());
        state.fuzzy = false;
        let clear = state.work(5).unwrap();
        assert!(clear.insert);
        clear.apply(&mut state, &tagged, 8).unwrap();
        assert!(state.stock[5].is_none());
        assert!(!state.work(5).unwrap().insert);
    }

    #[test]
    fn fluid_plans_preserve_mixed_slots_and_component_boundaries() {
        let plain = Resource::vanilla("minecraft:water");
        let mut marked = plain.clone();
        marked
            .components
            .insert("test:temperature".into(), Value::Int(41));
        let mut state = Interface::default();
        state.stock[1] = Some(Entry::Item(Stack::of("minecraft:bucket").unwrap()));
        assert_eq!(state.move_fluid(&marked, 16_250, true), 16_250);
        let original = fastnbt::to_bytes(&fastnbt::nbt!({"owner":"other"})).unwrap();
        let bytes = state.replacement(&original).unwrap();
        let root: Compound = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(root["owner"], Value::String("other".into()));
        let mut state = Interface::from_nbt(&bytes).unwrap();
        assert_eq!(state.stock[0].as_ref().unwrap().amount(), 16_000);
        assert_eq!(state.stock[2].as_ref().unwrap().amount(), 250);
        assert_eq!(state.move_fluid(&plain, 1000, false), 0);
        assert_eq!(state.move_fluid(&marked, 20_000, false), 16_250);
        assert!(matches!(state.stock[1], Some(Entry::Item(_))));
        assert!(state.stock[2].is_none());
    }
}
