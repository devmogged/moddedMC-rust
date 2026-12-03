//! Persistent Refined Storage v3.2.1 item and fluid disks. The source item
//! variants use 1024, 4096, 16384 and 65536 item units; fluid variants use
//! 64, 256, 1024 and 4096 buckets. Each drive has eight shared slots.
//! Every inventory mutation is a CAS of one complete drive block entity.

use crate::stack::Stack;
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{EntitySnapshot, World},
};
use std::collections::HashMap;

type Compound = HashMap<String, Value>;
const KEY: &str = "refinedstorage_disks";
const STORAGE_BLOCK_KEY: &str = "refinedstorage_storage_block";
pub const DRIVE_SLOTS: usize = 8;
const MAX_TYPES: usize = 1024;
// shortcut: bounded tracked history travels with each cartridge; a shared
// UUID repository would permit the released unbounded history.
const MAX_TRACKED: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    OneK,
    FourK,
    SixteenK,
    SixtyFourK,
    Creative,
    Fluid64,
    Fluid256,
    Fluid1024,
    Fluid4096,
    FluidCreative,
}

impl Tier {
    pub fn from_item(id: &str) -> Option<Self> {
        match id {
            "refinedstorage:1k_storage_disk" => Some(Self::OneK),
            "refinedstorage:4k_storage_disk" => Some(Self::FourK),
            "refinedstorage:16k_storage_disk" => Some(Self::SixteenK),
            "refinedstorage:64k_storage_disk" => Some(Self::SixtyFourK),
            "refinedstorage:creative_storage_disk" => Some(Self::Creative),
            "refinedstorage:64b_fluid_storage_disk" => Some(Self::Fluid64),
            "refinedstorage:256b_fluid_storage_disk" => Some(Self::Fluid256),
            "refinedstorage:1024b_fluid_storage_disk" => Some(Self::Fluid1024),
            "refinedstorage:4096b_fluid_storage_disk" => Some(Self::Fluid4096),
            "refinedstorage:creative_fluid_storage_disk" => Some(Self::FluidCreative),
            _ => None,
        }
    }
    pub fn item(self) -> &'static str {
        match self {
            Self::OneK => "refinedstorage:1k_storage_disk",
            Self::FourK => "refinedstorage:4k_storage_disk",
            Self::SixteenK => "refinedstorage:16k_storage_disk",
            Self::SixtyFourK => "refinedstorage:64k_storage_disk",
            Self::Creative => "refinedstorage:creative_storage_disk",
            Self::Fluid64 => "refinedstorage:64b_fluid_storage_disk",
            Self::Fluid256 => "refinedstorage:256b_fluid_storage_disk",
            Self::Fluid1024 => "refinedstorage:1024b_fluid_storage_disk",
            Self::Fluid4096 => "refinedstorage:4096b_fluid_storage_disk",
            Self::FluidCreative => "refinedstorage:creative_fluid_storage_disk",
        }
    }
    pub fn from_block(id: &str) -> Option<Self> {
        match id {
            "refinedstorage:1k_storage_block" => Some(Self::OneK),
            "refinedstorage:4k_storage_block" => Some(Self::FourK),
            "refinedstorage:16k_storage_block" => Some(Self::SixteenK),
            "refinedstorage:64k_storage_block" => Some(Self::SixtyFourK),
            "refinedstorage:creative_storage_block" => Some(Self::Creative),
            "refinedstorage:64b_fluid_storage_block" => Some(Self::Fluid64),
            "refinedstorage:256b_fluid_storage_block" => Some(Self::Fluid256),
            "refinedstorage:1024b_fluid_storage_block" => Some(Self::Fluid1024),
            "refinedstorage:4096b_fluid_storage_block" => Some(Self::Fluid4096),
            "refinedstorage:creative_fluid_storage_block" => Some(Self::FluidCreative),
            _ => None,
        }
    }
    pub fn part(self) -> Option<String> {
        (!self.unlimited()).then(|| {
            if self.fluid() {
                format!("refinedstorage:{}_fluid_storage_part", self.name())
            } else {
                format!("refinedstorage:{}_storage_part", self.name())
            }
        })
    }
    pub fn fluid(self) -> bool {
        matches!(
            self,
            Self::Fluid64
                | Self::Fluid256
                | Self::Fluid1024
                | Self::Fluid4096
                | Self::FluidCreative
        )
    }
    pub fn unlimited(self) -> bool {
        matches!(self, Self::Creative | Self::FluidCreative)
    }
    fn name(self) -> &'static str {
        match self {
            Self::OneK => "1k",
            Self::FourK => "4k",
            Self::SixteenK => "16k",
            Self::SixtyFourK => "64k",
            Self::Creative => "creative",
            Self::Fluid64 => "64b",
            Self::Fluid256 => "256b",
            Self::Fluid1024 => "1024b",
            Self::Fluid4096 => "4096b",
            Self::FluidCreative => "creative_fluid",
        }
    }
    fn from_name(name: &str) -> Option<Self> {
        match name {
            "1k" => Some(Self::OneK),
            "4k" => Some(Self::FourK),
            "16k" => Some(Self::SixteenK),
            "64k" => Some(Self::SixtyFourK),
            "creative" => Some(Self::Creative),
            "64b" => Some(Self::Fluid64),
            "256b" => Some(Self::Fluid256),
            "1024b" => Some(Self::Fluid1024),
            "4096b" => Some(Self::Fluid4096),
            "creative_fluid" => Some(Self::FluidCreative),
            _ => None,
        }
    }
    pub fn capacity(self) -> u64 {
        match self {
            Self::OneK => 1024,
            Self::FourK => 4096,
            Self::SixteenK => 16384,
            Self::SixtyFourK => 65536,
            Self::Creative => u64::MAX,
            Self::Fluid64 => 64000,
            Self::Fluid256 => 256000,
            Self::Fluid1024 => 1024000,
            Self::Fluid4096 => 4096000,
            Self::FluidCreative => u64::MAX,
        }
    }

    pub fn capacity_label(self) -> String {
        if self.unlimited() {
            "Unlimited".into()
        } else {
            self.capacity().to_string()
        }
    }
}

#[derive(Clone, Debug)]
pub struct Record {
    pub sample: Stack,
    pub count: u64,
}

#[derive(Clone, Debug)]
pub struct Tracked {
    pub sample: Stack,
    pub time: u64,
    pub actor: String,
}

#[derive(Clone, Debug)]
pub struct Disk {
    pub tier: Tier,
    pub items: Vec<Record>,
    pub tracked: Vec<Tracked>,
    pub fluids: Vec<crate::fluid_storage::Record>,
    pub fluid_tracked: Vec<crate::fluid_storage::Tracked>,
}

impl Disk {
    pub(crate) fn empty(tier: Tier) -> Self {
        Self {
            tier,
            items: Vec::new(),
            tracked: Vec::new(),
            fluids: Vec::new(),
            fluid_tracked: Vec::new(),
        }
    }
    pub fn used(&self) -> u64 {
        if self.tier.fluid() {
            return self
                .fluids
                .iter()
                .fold(0u64, |sum, entry| sum.saturating_add(entry.amount));
        }
        self.items
            .iter()
            .fold(0u64, |acc, entry| acc.saturating_add(entry.count))
    }
    pub fn remaining(&self) -> u64 {
        if self.tier.unlimited() {
            u64::MAX
        } else {
            self.tier.capacity().saturating_sub(self.used())
        }
    }
    pub(crate) fn validate(&self) -> bool {
        if self.tier.fluid() {
            return self.items.is_empty()
                && self.tracked.is_empty()
                && self.fluid_tracked.len() <= MAX_TRACKED
                && crate::fluid_storage::valid_records(&self.fluids, self.tier.capacity());
        }
        if !self.fluids.is_empty() || !self.fluid_tracked.is_empty() {
            return false;
        }
        self.items.len() <= MAX_TYPES
            && self.tracked.len() <= MAX_TRACKED
            && self.used() <= self.tier.capacity()
            && self.items.iter().all(|entry| {
                entry.count > 0
                    && entry.count <= i64::MAX as u64
                    && entry.sample.count == 1
                    && Tier::from_item(&entry.sample.id).is_none()
            } /* storage disks cannot nest */)
    }
    pub(crate) fn insert(&mut self, item: &Stack, amount: u32) -> u32 {
        if self.tier.fluid() || Tier::from_item(&item.id).is_some() {
            return 0;
        }
        let mut accepted = amount.min(self.remaining().min(u64::from(u32::MAX)) as u32);
        if accepted == 0 {
            return 0;
        }
        if let Some(record) = self.items.iter_mut().find(|r| r.sample.same_item(item)) {
            accepted = accepted.min(
                (i64::MAX as u64)
                    .saturating_sub(record.count)
                    .min(u64::from(u32::MAX)) as u32,
            );
            record.count += u64::from(accepted);
        } else {
            if self.items.len() >= MAX_TYPES {
                return 0;
            }
            let Some(raw) = item.with_count(1) else {
                return 0;
            };
            let Some(sample) = Stack::parse(&raw) else {
                return 0;
            };
            self.items.push(Record {
                sample,
                count: u64::from(accepted),
            });
        }
        accepted
    }
    pub(crate) fn withdraw(&mut self, item: &Stack, amount: u32) -> u32 {
        if self.tier.fluid() {
            return 0;
        }
        let Some(idx) = self.items.iter().position(|r| r.sample.same_item(item)) else {
            return 0;
        };
        let taken = u64::from(amount).min(self.items[idx].count);
        self.items[idx].count -= taken;
        if self.items[idx].count == 0 {
            self.items.remove(idx);
        }
        taken as u32
    }
    pub fn track(&mut self, item: &Stack, actor: &str, time: u64) {
        if actor.is_empty() || actor.len() > 256 || time > i64::MAX as u64 {
            return;
        }
        if let Some(existing) = self
            .tracked
            .iter_mut()
            .find(|entry| entry.sample.same_item(item))
        {
            existing.time = time;
            existing.actor = actor.to_owned();
            return;
        }
        let Some(sample) = item.with_count(1).and_then(|raw| Stack::parse(&raw)) else {
            return;
        };
        if self.tracked.len() == MAX_TRACKED
            && let Some((oldest, _)) = self
                .tracked
                .iter()
                .enumerate()
                .min_by_key(|(_, entry)| entry.time)
        {
            self.tracked.remove(oldest);
        }
        self.tracked.push(Tracked {
            sample,
            time,
            actor: actor.to_owned(),
        });
    }
    fn encode(&self) -> Option<Compound> {
        self.validate().then_some(())?;
        if self.tier.fluid() {
            let mut fields = Compound::from([
                ("tier".into(), Value::String(self.tier.name().into())),
                (
                    "fluids".into(),
                    crate::fluid_storage::encode_records(&self.fluids),
                ),
            ]);
            if !self.fluid_tracked.is_empty() {
                let budget = moddedmc_api::abi::MAX_STACK_BYTES
                    .saturating_sub(512 + fastnbt::to_bytes(&fields).ok()?.len())
                    .min(16 * 1024);
                fields.insert(
                    "fluid_tracked".into(),
                    crate::fluid_storage::encode_history(&self.fluid_tracked, budget),
                );
            }
            return Some(fields);
        }
        let items = self
            .items
            .iter()
            .map(|record| {
                let mut template = record.sample.key.clone();
                template.insert("count".into(), Value::Int(1));
                Value::Compound(Compound::from([
                    ("item".into(), Value::Compound(template)),
                    (
                        "amount".into(),
                        Value::Long(i64::try_from(record.count).unwrap_or(0)),
                    ),
                ]))
            })
            .collect();
        let mut fields = Compound::from([
            ("tier".into(), Value::String(self.tier.name().into())),
            ("items".into(), Value::List(items)),
        ]);
        if self.tracked.is_empty() {
            return Some(fields);
        }
        // The native cartridge is an ItemStack, not the source's UUID
        // repository. Limit history independently of ownership data so
        // tracking cannot make an otherwise usable cartridge too large.
        let mut budget = moddedmc_api::abi::MAX_STACK_BYTES
            .saturating_sub(512 + fastnbt::to_bytes(&fields).ok()?.len())
            .min(16 * 1024);
        let mut newest: Vec<_> = self.tracked.iter().collect();
        newest.sort_by_key(|entry| std::cmp::Reverse(entry.time));
        let tracked: Vec<_> = newest
            .into_iter()
            .filter_map(|entry| {
                let mut sample = entry.sample.key.clone();
                sample.insert("count".into(), Value::Int(1));
                let fields = Compound::from([
                    ("item".into(), Value::Compound(sample)),
                    ("time".into(), Value::Long(entry.time as i64)),
                    ("actor".into(), Value::String(entry.actor.clone())),
                ]);
                let size = fastnbt::to_bytes(&fields).ok()?.len();
                if size > budget {
                    return None;
                }
                budget -= size;
                Some(Value::Compound(fields))
            })
            .collect();
        if !tracked.is_empty() {
            fields.insert("tracked".into(), Value::List(tracked));
        }
        Some(fields)
    }
    fn decode(fields: &Compound) -> Option<Self> {
        let Value::String(tier) = fields.get("tier")? else {
            return None;
        };
        let tier = Tier::from_name(tier)?;
        if tier.fluid() {
            if fields.contains_key("items") || fields.contains_key("tracked") {
                return None;
            }
            let mut disk = Self::empty(tier);
            disk.fluids = crate::fluid_storage::decode_records(fields.get("fluids")?)?;
            if let Some(history) = fields.get("fluid_tracked") {
                disk.fluid_tracked = crate::fluid_storage::decode_history(history)?;
            }
            return disk.validate().then_some(disk);
        }
        if fields.contains_key("fluids") || fields.contains_key("fluid_tracked") {
            return None;
        }
        let Value::List(entries) = fields.get("items")? else {
            return None;
        };
        if entries.len() > MAX_TYPES {
            return None;
        }
        let mut items = Vec::<Record>::with_capacity(entries.len());
        for entry in entries {
            let Value::Compound(fields) = entry else {
                return None;
            };
            let (Some(Value::Compound(template)), Some(Value::Long(count))) =
                (fields.get("item"), fields.get("amount"))
            else {
                return None;
            };
            let sample = Stack::parse(&fastnbt::to_bytes(template).ok()?)?;
            if *count <= 0 || items.iter().any(|r| r.sample.same_item(&sample)) {
                return None;
            }
            items.push(Record {
                sample,
                count: u64::try_from(*count).ok()?,
            });
        }
        let mut tracked: Vec<Tracked> = Vec::new();
        if let Some(raw) = fields.get("tracked") {
            let Value::List(entries) = raw else {
                return None;
            };
            if entries.len() > MAX_TRACKED {
                return None;
            }
            for entry in entries {
                let Value::Compound(fields) = entry else {
                    return None;
                };
                let (
                    Some(Value::Compound(sample)),
                    Some(Value::Long(time)),
                    Some(Value::String(actor)),
                ) = (fields.get("item"), fields.get("time"), fields.get("actor"))
                else {
                    return None;
                };
                let sample = Stack::parse(&fastnbt::to_bytes(sample).ok()?)?;
                if sample.count != 1
                    || actor.is_empty()
                    || actor.len() > 256
                    || tracked.iter().any(|entry| entry.sample.same_item(&sample))
                {
                    return None;
                }
                tracked.push(Tracked {
                    sample,
                    time: u64::try_from(*time).ok()?,
                    actor: actor.clone(),
                });
            }
        }
        let disk = Self {
            tier,
            items,
            tracked,
            fluids: Vec::new(),
            fluid_tracked: Vec::new(),
        };
        disk.validate().then_some(disk)
    }
}

#[derive(Clone, Debug)]
pub struct Drive {
    pub disks: Vec<Option<Disk>>,
}
impl Default for Drive {
    fn default() -> Self {
        Self {
            disks: vec![None; DRIVE_SLOTS],
        }
    }
}

impl Drive {
    pub fn capacity(&self) -> u64 {
        self.disks
            .iter()
            .filter_map(Option::as_ref)
            .filter(|disk| !disk.tier.fluid())
            .map(|d| d.tier.capacity())
            .fold(0u64, u64::saturating_add)
    }
    pub fn used(&self) -> u64 {
        self.disks
            .iter()
            .filter_map(Option::as_ref)
            .filter(|disk| !disk.tier.fluid())
            .map(Disk::used)
            .fold(0u64, u64::saturating_add)
    }
    pub fn install(&mut self, disk: Disk) -> bool {
        if !disk.validate() {
            return false;
        }
        let Some(slot) = self.disks.iter_mut().find(|entry| entry.is_none()) else {
            return false;
        };
        *slot = Some(disk);
        true
    }
    pub fn fluid_capacity(&self) -> u64 {
        self.disks
            .iter()
            .flatten()
            .filter(|disk| disk.tier.fluid())
            .fold(0u64, |sum, disk| sum.saturating_add(disk.tier.capacity()))
    }
    pub fn fluid_used(&self) -> u64 {
        self.disks
            .iter()
            .flatten()
            .filter(|disk| disk.tier.fluid())
            .fold(0u64, |sum, disk| sum.saturating_add(disk.used()))
    }
    pub fn eject(&mut self, slot: usize) -> Option<Disk> {
        self.disks.get_mut(slot)?.take()
    }
    pub fn insert(&mut self, item: &Stack, requested: u32) -> u32 {
        self.change(item, requested, true, None)
    }
    pub fn withdraw(&mut self, item: &Stack, requested: u32) -> u32 {
        self.change(item, requested, false, None)
    }
    pub fn change(
        &mut self,
        item: &Stack,
        requested: u32,
        insert: bool,
        actor: Option<(&str, u64)>,
    ) -> u32 {
        let mut moved = 0;
        for disk in self.disks.iter_mut().flatten() {
            let count = if insert {
                disk.insert(item, requested - moved)
            } else {
                disk.withdraw(item, requested - moved)
            };
            if count > 0
                && let Some((actor, time)) = actor
            {
                disk.track(item, actor, time);
            }
            moved += count;
            if moved == requested {
                break;
            }
        }
        moved
    }
    pub fn tracked(&self) -> impl Iterator<Item = &Tracked> {
        self.disks
            .iter()
            .flatten()
            .flat_map(|disk| disk.tracked.iter())
    }
    #[cfg(test)]
    pub fn count(&self, item: &Stack) -> u64 {
        self.disks
            .iter()
            .flatten()
            .flat_map(|disk| disk.items.iter())
            .filter(|entry| entry.sample.same_item(item))
            .map(|entry| entry.count)
            .sum()
    }
    pub fn records(&self) -> impl Iterator<Item = &Record> {
        self.disks
            .iter()
            .flatten()
            .flat_map(|disk| disk.items.iter())
    }
    pub fn encode(&self, root: &mut Compound) -> Option<()> {
        if self.disks.len() != DRIVE_SLOTS {
            return None;
        }
        let entries = self
            .disks
            .iter()
            .map(|slot| match slot {
                Some(disk) => disk.encode().map(Value::Compound),
                None => Some(Value::Compound(Compound::new())),
            })
            .collect::<Option<Vec<_>>>()?;
        root.insert(
            KEY.into(),
            Value::Compound(Compound::from([
                ("v".into(), Value::Int(1)),
                ("disks".into(), Value::List(entries)),
            ])),
        );
        Some(())
    }
    pub fn decode(root: &Compound) -> Option<Self> {
        let Some(stored) = root.get(KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(stored) = stored else {
            return None;
        };
        let (Some(Value::Int(1)), Some(Value::List(disks))) =
            (stored.get("v"), stored.get("disks"))
        else {
            return None;
        };
        if disks.len() != DRIVE_SLOTS {
            return None;
        }
        let mut slots = Vec::with_capacity(DRIVE_SLOTS);
        for item in disks {
            let Value::Compound(raw) = item else {
                return None;
            };
            slots.push(if raw.is_empty() {
                None
            } else {
                Some(Disk::decode(raw)?)
            });
        }
        Some(Self { disks: slots })
    }
}

/// Loaded named-root block data, preserving all foreign fields on each CAS.
pub fn load(world: World<'_>, pos: Pos) -> Option<Drive> {
    let snapshot = world.entity_snapshot(pos)?;
    let root: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    Drive::decode(&root)
}
pub fn update<T>(
    world: World<'_>,
    pos: Pos,
    apply: impl FnOnce(&mut Drive) -> Option<T>,
) -> Option<T> {
    let (snapshot, encoded, output) = prepare_update(world, pos, apply)?;
    world
        .compare_entity(pos, &snapshot, &encoded)
        .then_some(output)
}

/// Prepare an exact entity edit without publishing it. The caller can combine
/// it with a player inventory transaction instead of committing separately.
pub fn prepare_update<T>(
    world: World<'_>,
    pos: Pos,
    apply: impl FnOnce(&mut Drive) -> Option<T>,
) -> Option<(EntitySnapshot, Vec<u8>, T)> {
    let snapshot = world.entity_snapshot(pos)?;
    let mut root: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let mut drive = Drive::decode(&root)?;
    let output = apply(&mut drive)?;
    drive.encode(&mut root)?;
    let encoded = fastnbt::to_bytes(&root).ok()?;
    Some((snapshot, encoded, output))
}

/// A disk item's private NBT carries its contents when moved between drives.
pub fn load_cartridge(item: &Stack) -> Option<Disk> {
    let tier = Tier::from_item(&item.id)?;
    if item.count != 1 {
        return None;
    }
    let Some(component) = item.key.get("components") else {
        return Some(Disk::empty(tier));
    };
    let Value::Compound(parts) = component else {
        return None;
    };
    let Some(custom) = parts.get("minecraft:custom_data") else {
        return Some(Disk::empty(tier));
    };
    let Value::Compound(data) = custom else {
        return None;
    };
    let Some(saved) = data.get("refinedstorage_disk") else {
        return Some(Disk::empty(tier));
    };
    let Value::Compound(raw) = saved else {
        return None;
    };
    let disk = Disk::decode(raw)?;
    (disk.tier == tier).then_some(disk)
}
pub fn cartridge_item(disk: &Disk) -> Option<Vec<u8>> {
    let mut data = Compound::from([
        ("id".into(), Value::String(disk.tier.item().into())),
        ("count".into(), Value::Int(1)),
    ]);
    data.insert(
        "components".into(),
        Value::Compound(Compound::from([(
            "minecraft:custom_data".into(),
            Value::Compound(Compound::from([(
                "refinedstorage_disk".into(),
                Value::Compound(disk.encode()?),
            )])),
        )])),
    );
    fastnbt::to_bytes(&data).ok()
}

/// Rewrite only the saved storage contents of an already-owned cartridge.
/// All unrelated item components (including custom_data siblings) survive.
/// This is not a tier upgrade and cannot change the cartridge's item identity.
pub fn replace_cartridge_contents(item: &Stack, contents: &Disk) -> Option<Stack> {
    if load_cartridge(item)?.tier != contents.tier {
        return None;
    }
    let mut data = item.key.clone();
    data.insert("count".into(), Value::Int(1));
    let Value::Compound(components) = data
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let Value::Compound(custom) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    custom.insert(
        "refinedstorage_disk".into(),
        Value::Compound(contents.encode()?),
    );
    let bytes = fastnbt::to_bytes(&data).ok()?;
    if bytes.len() > moddedmc_api::abi::MAX_STACK_BYTES {
        return None;
    }
    Stack::parse(&bytes)
}

/// A Storage Block has one permanently mounted capacity tier. Source RS 2
/// stores its cells through an external storage repository keyed by UUID;
/// until the host exposes that repository, persist one bounded cell inside
/// the block entity's own CAS NBT.
pub fn load_block(world: World<'_>, site: Pos, tier: Tier) -> Option<Disk> {
    let snapshot = world.entity_snapshot(site)?;
    let root: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    decode_block(&root, tier)
}

pub(crate) fn decode_block(root: &Compound, tier: Tier) -> Option<Disk> {
    let Some(record) = root.get(STORAGE_BLOCK_KEY) else {
        return Some(Disk::empty(tier));
    };
    let Value::Compound(raw) = record else {
        return None;
    };
    let disk = Disk::decode(raw)?;
    (disk.tier == tier).then_some(disk)
}

pub fn update_block<T>(
    world: World<'_>,
    site: Pos,
    tier: Tier,
    apply: impl FnOnce(&mut Disk) -> Option<T>,
) -> Option<T> {
    let (snapshot, encoded, result) = prepare_block(world, site, tier, apply)?;
    world
        .compare_entity(site, &snapshot, &encoded)
        .then_some(result)
}

pub fn prepare_block<T>(
    world: World<'_>,
    site: Pos,
    tier: Tier,
    apply: impl FnOnce(&mut Disk) -> Option<T>,
) -> Option<(EntitySnapshot, Vec<u8>, T)> {
    let snapshot = world.entity_snapshot(site)?;
    let mut root: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let mut disk = decode_block(&root, tier)?;
    let result = apply(&mut disk)?;
    root.insert(STORAGE_BLOCK_KEY.into(), Value::Compound(disk.encode()?));
    let encoded = fastnbt::to_bytes(&root).ok()?;
    Some((snapshot, encoded, result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creative_storage_has_no_finite_tier_limit_and_preserves_signed_counts() {
        let item = Stack::of("minecraft:diamond").unwrap();
        let mut disk = Disk::empty(Tier::Creative);
        assert_eq!(disk.insert(&item, 100_000_000), 100_000_000);
        assert_eq!(disk.used(), 100_000_000);
        let raw = cartridge_item(&disk).unwrap();
        let mut restored = load_cartridge(&Stack::parse(&raw).unwrap()).unwrap();
        assert_eq!(restored.tier, Tier::Creative);
        assert_eq!(restored.withdraw(&item, 64), 64);
        assert_eq!(restored.used(), 99_999_936);
        assert!(Tier::Creative.part().is_none());
        restored.items[0].count = i64::MAX as u64 - 1;
        assert_eq!(restored.insert(&item, 10), 1);
        assert_eq!(restored.insert(&item, 1), 0);
        assert!(restored.validate());
        let mut drive = Drive::default();
        assert!(drive.install(restored.clone()));
        assert!(drive.install(restored));
        assert_eq!(drive.capacity(), u64::MAX);
        assert_eq!(drive.used(), 2 * i64::MAX as u64);
    }

    #[test]
    fn tracked_player_history_survives_empty_disk_and_cartridge_roundtrip() {
        let item = Stack::of("minecraft:diamond").unwrap();
        let mut drive = Drive::default();
        assert!(drive.install(Disk::empty(Tier::OneK)));
        assert_eq!(drive.change(&item, 2, true, Some(("alice", 100))), 2);
        assert_eq!(drive.change(&item, 2, false, Some(("bob", 200))), 2);
        assert_eq!(drive.used(), 0);
        let disk = drive.eject(0).unwrap();
        let stack = Stack::parse(&cartridge_item(&disk).unwrap()).unwrap();
        let restored = load_cartridge(&stack).unwrap();
        assert_eq!(restored.tracked.len(), 1);
        assert_eq!(restored.tracked[0].time, 200);
        assert_eq!(restored.tracked[0].actor, "bob");
        assert!(restored.tracked[0].sample.same_item(&item));
        assert!(restored.items.is_empty());
    }
    fn item(id: &str, count: i32, damage: i32) -> Stack {
        Stack::parse(
            &fastnbt::to_bytes(&Compound::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(count)),
                (
                    "components".into(),
                    Value::Compound(Compound::from([(
                        "minecraft:damage".into(),
                        Value::Int(damage),
                    )])),
                ),
            ]))
            .unwrap(),
        )
        .unwrap()
    }
    #[test]
    fn official_disk_capacities_and_8_slots_bound_storage() {
        assert_eq!(Tier::OneK.capacity(), 1024);
        assert_eq!(Tier::FourK.capacity(), 4096);
        assert_eq!(Tier::SixteenK.capacity(), 16384);
        assert_eq!(Tier::SixtyFourK.capacity(), 65536);
        let mut drive = Drive::default();
        assert_eq!(drive.capacity(), 0);
        for _ in 0..DRIVE_SLOTS {
            assert!(drive.install(Disk::empty(Tier::OneK)));
        }
        assert!(!drive.install(Disk::empty(Tier::OneK)));
        assert_eq!(drive.capacity(), 8192);
    }
    #[test]
    fn durable_components_capacity_and_cartridge_move() {
        let sword = item("minecraft:diamond_sword", 1, 8);
        let other = item("minecraft:diamond_sword", 1, 9);
        let mut drive = Drive::default();
        assert!(drive.install(Disk::empty(Tier::OneK)));
        assert_eq!(drive.insert(&sword, 100), 100);
        assert_eq!(drive.insert(&other, 50), 50);
        assert_eq!(drive.count(&sword), 100);
        assert_eq!(drive.count(&other), 50);
        let mut root = Compound::from([("foreign".into(), Value::Int(123))]);
        drive.encode(&mut root).unwrap();
        let persisted: Compound = fastnbt::from_bytes(&fastnbt::to_bytes(&root).unwrap()).unwrap();
        assert_eq!(persisted.get("foreign"), Some(&Value::Int(123)));
        let mut restored = Drive::decode(&persisted).unwrap();
        assert_eq!(restored.withdraw(&sword, 20), 20);
        assert_eq!(restored.count(&sword), 80);
        let cartridge = restored.eject(0).unwrap();
        let encoded = cartridge_item(&cartridge).unwrap();
        let opened = load_cartridge(&Stack::parse(&encoded).unwrap()).unwrap();
        assert_eq!(opened.items.len(), 2);
        assert_eq!(opened.used(), 130);
    }
    #[test]
    fn corrupt_disk_capacity_and_malformed_item_fail_closed() {
        let mut drive = Drive::default();
        assert!(drive.install(Disk::empty(Tier::OneK)));
        let stone = item("minecraft:stone", 1, 0);
        assert_eq!(drive.insert(&stone, 1024), 1024);
        assert_eq!(drive.insert(&stone, 1), 0);
        let mut nbt = Compound::new();
        drive.encode(&mut nbt).unwrap();
        let Value::Compound(stored) = nbt.get_mut(KEY).unwrap() else {
            unreachable!()
        };
        let Value::List(entries) = stored.get_mut("disks").unwrap() else {
            unreachable!()
        };
        let Value::Compound(disk) = &mut entries[0] else {
            unreachable!()
        };
        let Value::List(items) = disk.get_mut("items").unwrap() else {
            unreachable!()
        };
        let Value::Compound(record) = &mut items[0] else {
            unreachable!()
        };
        record.insert("amount".into(), Value::Long(1025));
        assert!(Drive::decode(&nbt).is_none());
    }

    #[test]
    fn storage_block_rejects_foreign_capacity_or_tampered_records() {
        let gold = item("minecraft:gold_ingot", 1, 0);
        let tier = Tier::FourK;
        let mut cell = decode_block(&Compound::new(), tier).unwrap();
        assert_eq!(cell.tier, tier);
        assert_eq!(cell.insert(&gold, 4096), 4096);
        assert_eq!(cell.insert(&gold, 1), 0);
        let root = Compound::from([
            ("foreign".into(), Value::Byte(7)),
            (
                STORAGE_BLOCK_KEY.into(),
                Value::Compound(cell.encode().unwrap()),
            ),
        ]);
        let restored = decode_block(&root, tier).unwrap();
        assert_eq!(restored.used(), 4096);
        assert!(decode_block(&root, Tier::OneK).is_none());
        assert_eq!(root.get("foreign"), Some(&Value::Byte(7)));
    }
}
