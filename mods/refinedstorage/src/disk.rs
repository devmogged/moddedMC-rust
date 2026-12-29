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
use std::{
    collections::HashMap,
    ops::{Deref, DerefMut},
};

type Compound = HashMap<String, Value>;
const KEY: &str = "refinedstorage_disks";
const STORAGE_BLOCK_KEY: &str = "refinedstorage_storage_block";
pub(crate) mod oversized_block;
const MOUNTED_CARRIER: &str = "mounted_carrier";
pub const DRIVE_SLOTS: usize = crate::release_layouts::DISK_DRIVE_SLOTS;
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
pub struct MountedDisk {
    contents: Disk,
    /// Only the item envelope, never a second copy of the contents.
    carrier: Option<Stack>,
}

impl MountedDisk {
    fn from_cartridge(item: &Stack) -> Option<Self> {
        let contents = load_cartridge(item)?;
        let mut root = item.key.clone();
        root.insert("count".into(), Value::Int(1));
        if let Some(Value::Compound(components)) = root.get_mut("components")
            && let Some(Value::Compound(custom)) = components.get_mut("minecraft:custom_data")
        {
            custom.remove("refinedstorage_disk");
        }
        let carrier = Stack::parse(&fastnbt::to_bytes(&root).ok()?)?;
        Some(Self {
            contents,
            carrier: Some(carrier),
        })
    }

    pub fn item(&self) -> Option<Vec<u8>> {
        match &self.carrier {
            Some(carrier) => Some(replace_cartridge_contents(carrier, &self.contents)?.raw),
            None => cartridge_item(&self.contents),
        }
    }

    pub fn into_contents(self) -> Disk {
        self.contents
    }

    fn encode(&self) -> Option<Compound> {
        let mut saved = self.contents.encode()?;
        if let Some(carrier) = &self.carrier {
            saved.insert(
                MOUNTED_CARRIER.into(),
                fastnbt::from_bytes(&carrier.raw).ok()?,
            );
        }
        Some(saved)
    }

    fn decode(saved: &Compound) -> Option<Self> {
        let contents = Disk::decode(saved)?;
        let carrier = match saved.get(MOUNTED_CARRIER) {
            None => None, // original v1 Drive slot
            Some(Value::Compound(raw)) => {
                let item = Stack::parse(&fastnbt::to_bytes(raw).ok()?)?;
                if load_cartridge(&item)?.tier != contents.tier
                    || matches!(
                        item.key.get("components"),
                        Some(Value::Compound(components))
                            if matches!(
                                components.get("minecraft:custom_data"),
                                Some(Value::Compound(custom)) if custom.contains_key("refinedstorage_disk")
                            )
                    )
                {
                    return None;
                }
                Some(item)
            }
            Some(_) => return None,
        };
        Some(Self { contents, carrier })
    }
}

impl Deref for MountedDisk {
    type Target = Disk;

    fn deref(&self) -> &Disk {
        &self.contents
    }
}

impl DerefMut for MountedDisk {
    fn deref_mut(&mut self) -> &mut Disk {
        &mut self.contents
    }
}

#[derive(Clone, Debug)]
pub struct Drive {
    pub disks: Vec<Option<MountedDisk>>,
}
impl Default for Drive {
    fn default() -> Self {
        Self {
            disks: vec![None; DRIVE_SLOTS],
        }
    }
}

impl Drive {
    /// A paired Drive offer must represent one real mounted finite item
    /// cartridge, not an old envelope-less slot, a fluid or creative disk,
    /// or two separately owned disk images assigned to one quote.
    pub(crate) fn one_physical_item_disk(&self) -> bool {
        let mut mounted = self.disks.iter().flatten();
        mounted.next().is_some_and(|disk| {
            disk.carrier.is_some() && !disk.tier.fluid() && !disk.tier.unlimited()
        }) && mounted.next().is_none()
    }

    /// Exact positive item stock on every mounted cartridge in this narrow
    /// paired exhaustion quote. No legacy, fluid, creative or extra disks.
    fn physical_pair_item_total(&self, item: &Stack, disks: usize) -> Option<u32> {
        if !matches!(disks, 1 | 2) || self.disks.len() != DRIVE_SLOTS {
            return None;
        }
        let mut mounted = 0;
        let mut total = 0u32;
        for disk in self.disks.iter().flatten() {
            if disk.carrier.is_none() || disk.tier.fluid() || disk.tier.unlimited() {
                return None;
            }
            mounted += 1;
            let count = disk
                .items
                .iter()
                .find(|record| record.sample.same_item(item))?
                .count;
            if count == 0 {
                return None;
            }
            total = total.checked_add(u32::try_from(count).ok()?)?;
        }
        (mounted == disks).then_some(total)
    }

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
            .map(|disk| disk.used())
            .fold(0u64, u64::saturating_add)
    }
    pub fn install(&mut self, item: &Stack) -> bool {
        let Some(disk) = MountedDisk::from_cartridge(item) else {
            return false;
        };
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
    pub fn eject(&mut self, slot: usize) -> Option<MountedDisk> {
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
                Some(MountedDisk::decode(raw)?)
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
    let output = edit_drive(&mut root, apply)?;
    let encoded = fastnbt::to_bytes(&root).ok()?;
    Some((snapshot, encoded, output))
}

pub fn edit_drive<T>(
    root: &mut Compound,
    apply: impl FnOnce(&mut Drive) -> Option<T>,
) -> Option<T> {
    let mut drive = Drive::decode(root)?;
    let result = apply(&mut drive)?;
    drive.encode(root)?;
    Some(result)
}

/// Admit only an exact current ordinary physical Drive image for the
/// multi-cartridge exhaustion path. A noncanonical image or an unknown saved
/// extension remains outside this new scope instead of being rewritten.
pub(crate) fn exact_physical_pair_total(
    root: &Compound,
    item: &Stack,
    disks: usize,
) -> Option<u32> {
    let drive = Drive::decode(root)?;
    let mut canonical = Compound::new();
    drive.encode(&mut canonical)?;
    (canonical.get(KEY) == root.get(KEY)).then_some(())?;
    drive.physical_pair_item_total(item, disks)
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

/// Original StorageBlockLootItemFunction transfers this cell, not the network or block position.
/// For the inline port, let the host attach only the exact saved cell to its matching block item.
fn block_drop_stack(
    api: crate::Runtime,
    block: &str,
    plain: &[u8],
    saved: &[u8],
) -> Option<Vec<u8>> {
    let tier = Tier::from_block(block)?;
    let fields: Compound = fastnbt::from_bytes(saved).ok()?;
    if !matches!(fields.get("id"), Some(Value::String(id)) if id == block) {
        return None;
    }
    let Some(record) = fields.get(STORAGE_BLOCK_KEY) else {
        return Some(plain.to_vec());
    };
    decode_block(&fields, tier)?;
    // Keep the serialized history exactly: mining must not shorten or regenerate it.
    let clean = Compound::from([
        ("id".into(), Value::String(block.to_owned())),
        (STORAGE_BLOCK_KEY.into(), record.clone()),
    ]);
    api.stacks
        .portable_block_entity(plain, &fastnbt::to_bytes(&clean).ok()?)
}

pub(crate) fn loot(ctx: moddedmc_api::content::NativeBlockDrop<'_>) -> Option<Vec<Vec<u8>>> {
    let api = *crate::RUNTIME.get()?;
    let (block, _) = crate::blocks::kind(api.content, ctx.state)?;
    if block.role != crate::Role::Storage {
        return crate::interface::drops(ctx);
    }
    let item = Stack::parse(ctx.stack)?;
    if item.id != block.id || item.count != 1 {
        return None;
    }
    Some(vec![block_drop_stack(
        api,
        block.id,
        ctx.stack,
        ctx.block_entity?,
    )?])
}

pub(crate) fn can_mine(api: crate::Runtime, world: World<'_>, pos: Pos, state: u32) -> bool {
    let Some((block, _)) = crate::blocks::kind(api.content, state) else {
        return false;
    };
    if block.role != crate::Role::Storage {
        return true;
    }
    let Some(saved) = world
        .entity_snapshot(pos)
        .filter(|snap| snap.state == state)
    else {
        return false;
    };
    let Some(stack) = Stack::of(block.id) else {
        return false;
    };
    block_drop_stack(api, block.id, &stack.raw, &saved.nbt).is_some()
        || Tier::from_block(block.id)
            .is_some_and(|tier| oversized_block::can_carry(&saved, block.id, tier))
}

const PORTABLE: &str = "pumpkin:portable_block_entity";

/// Retier just the cell on a paid physical block; source-only data is not allowed onto the
/// new device. Host placement checks item/entity agreement and restores the cell atomically.
pub(crate) fn upgraded_block(
    source: &[u8],
    base: &str,
    target: &Stack,
    stacks: moddedmc_api::stacks::ItemStacks,
) -> Option<Vec<u8>> {
    let old = Tier::from_block(base)?;
    let new = Tier::from_block(&target.id)?;
    if old.fluid() != new.fluid() || old.capacity() >= new.capacity() {
        return None;
    }
    let fields: Compound = fastnbt::from_bytes(source).ok()?;
    if !matches!(fields.get("id"), Some(Value::String(id)) if id == base) {
        return None;
    }
    if let Some(upgraded) = oversized_block::upgrade_ticket(&fields, target) {
        return upgraded;
    }
    let Some(Value::Compound(components)) = fields.get("components") else {
        return Some(target.raw.clone());
    };
    let Some(Value::Compound(custom)) = components.get("minecraft:custom_data") else {
        return Some(target.raw.clone());
    };
    let Some(portable) = custom.get(PORTABLE) else {
        return Some(target.raw.clone());
    };
    if fields.get("count") != Some(&Value::Int(1)) {
        return None;
    }
    let Value::Compound(saved) = portable else {
        return None;
    };
    if !matches!(saved.get("id"), Some(Value::String(id)) if id == base) {
        return None;
    }
    let mut cell = decode_block(saved, old)?;
    cell.tier = new;
    if !cell.validate() {
        return None;
    }
    let mut out = Compound::from([("id".into(), Value::String(target.id.clone()))]);
    if let Some(Value::Compound(record)) = saved.get(STORAGE_BLOCK_KEY) {
        let mut record = record.clone();
        record.insert("tier".into(), Value::String(new.name().into()));
        out.insert(STORAGE_BLOCK_KEY.into(), Value::Compound(record));
    }
    stacks.portable_block_entity(&target.raw, &fastnbt::to_bytes(&out).ok()?)
}

pub fn prepare_block<T>(
    world: World<'_>,
    site: Pos,
    tier: Tier,
    apply: impl FnOnce(&mut Disk) -> Option<T>,
) -> Option<(EntitySnapshot, Vec<u8>, T)> {
    let snapshot = world.entity_snapshot(site)?;
    let mut root: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let result = edit_block(&mut root, tier, apply)?;
    let encoded = fastnbt::to_bytes(&root).ok()?;
    Some((snapshot, encoded, result))
}

pub fn edit_block<T>(
    root: &mut Compound,
    tier: Tier,
    apply: impl FnOnce(&mut Disk) -> Option<T>,
) -> Option<T> {
    let mut disk = decode_block(root, tier)?;
    let result = apply(&mut disk)?;
    root.insert(STORAGE_BLOCK_KEY.into(), Value::Compound(disk.encode()?));
    Some(result)
}

#[cfg(test)]
mod mounted_disk_tests {
    use super::*;

    #[test]
    fn envelope_survives_stock_changes_without_a_second_content_copy() {
        let carrier = fastnbt::nbt!({
            "id": "refinedstorage:1k_storage_disk",
            "count": 1i32,
            "components": {
                "minecraft:custom_data": {"mark": 443i32},
                "minecraft:custom_name": {"text": "Recorded cartridge"}
            }
        });
        let carrier = Stack::parse(&fastnbt::to_bytes(&carrier).unwrap()).unwrap();
        let mut drive = Drive::default();
        assert!(drive.install(&carrier));
        assert_eq!(drive.insert(&Stack::of("minecraft:diamond").unwrap(), 7), 7);
        let mut saved = Compound::new();
        drive.encode(&mut saved).unwrap();
        let mut reopened = Drive::decode(&saved).unwrap();
        let mounted = reopened.eject(0).unwrap();
        assert_eq!(mounted.carrier.as_ref().unwrap().key, carrier.key);
        let returned = Stack::parse(&mounted.item().unwrap()).unwrap();
        assert_eq!(load_cartridge(&returned).unwrap().used(), 7);
        let Value::Compound(components) = &returned.key["components"] else {
            panic!("missing components");
        };
        let Value::Compound(custom) = &components["minecraft:custom_data"] else {
            panic!("missing custom data");
        };
        assert_eq!(custom.get("mark"), Some(&Value::Int(443)));
        assert!(components.contains_key("minecraft:custom_name"));
    }

    #[test]
    fn paired_drive_needs_exactly_one_physical_finite_item_cartridge() -> Result<(), &'static str> {
        let cartridge = |id: &str| {
            let raw = fastnbt::to_bytes(&fastnbt::nbt!({
                "id": id, "count": 1i32,
                "components": {"minecraft:custom_data": {"mark": 992i32}}
            }))
            .map_err(|_| "encode cartridge")?;
            Stack::parse(&raw).ok_or("decode cartridge")
        };
        let mut drive = Drive::default();
        assert!(!drive.one_physical_item_disk());
        assert!(drive.install(&cartridge("refinedstorage:1k_storage_disk")?));
        assert!(drive.one_physical_item_disk());
        let mut root = Compound::new();
        drive.encode(&mut root).ok_or("save drive")?;
        assert!(
            Drive::decode(&root)
                .ok_or("decode drive")?
                .one_physical_item_disk()
        );
        assert!(drive.install(&cartridge("refinedstorage:4k_storage_disk")?));
        assert!(!drive.one_physical_item_disk());
        for id in [
            "refinedstorage:64b_fluid_storage_disk",
            "refinedstorage:creative_storage_disk",
        ] {
            let mut excluded = Drive::default();
            assert!(excluded.install(&cartridge(id)?));
            assert!(!excluded.one_physical_item_disk());
        }
        let mut legacy = Drive::default();
        legacy.disks[0] = Some(MountedDisk {
            contents: Disk::empty(Tier::OneK),
            carrier: None,
        });
        assert!(!legacy.one_physical_item_disk());
        Ok(())
    }

    #[test]
    fn paired_drive_exhaustion_is_independent_of_two_cartridge_order() -> Result<(), &'static str> {
        let stack = |id: &str, mark: i32| {
            let raw = fastnbt::to_bytes(&fastnbt::nbt!({
                "id": id, "count": 1i32,
                "components": {"minecraft:custom_data": {"pair_mark": mark}}
            }))
            .map_err(|_| "encode stack")?;
            Stack::parse(&raw).ok_or("decode stack")
        };
        let item = stack("minecraft:diamond", 1)?;
        let decoy = stack("minecraft:diamond", 2)?;
        let mut drive = Drive::default();
        assert!(drive.install(&stack("refinedstorage:1k_storage_disk", 3)?));
        assert!(drive.install(&stack("refinedstorage:4k_storage_disk", 4)?));
        let first = drive.disks[0].as_mut().ok_or("first cartridge")?;
        assert_eq!(first.insert(&item, 2), 2);
        assert_eq!(first.insert(&decoy, 1), 1);
        let second = drive.disks[1].as_mut().ok_or("second cartridge")?;
        assert_eq!(second.insert(&item, 3), 3);
        assert_eq!(second.insert(&decoy, 1), 1);
        let mut root = Compound::new();
        drive.encode(&mut root).ok_or("save drive")?;
        assert_eq!(exact_physical_pair_total(&root, &item, 2), Some(5));
        assert_eq!(exact_physical_pair_total(&root, &item, 1), None);
        let mut extended = root.clone();
        let Some(Value::Compound(saved)) = extended.get_mut(KEY) else {
            return Err("drive compound");
        };
        saved.insert("opaque_extension".into(), Value::Int(1));
        assert_eq!(exact_physical_pair_total(&extended, &item, 2), None);
        let mut extra = drive.clone();
        assert!(extra.install(&stack("refinedstorage:1k_storage_disk", 5)?));
        assert_eq!(extra.physical_pair_item_total(&item, 2), None);
        let mut legacy = drive.clone();
        legacy.disks[1].as_mut().ok_or("legacy cartridge")?.carrier = None;
        assert_eq!(legacy.physical_pair_item_total(&item, 2), None);

        let mut reverse = drive.clone();
        reverse.disks.reverse();
        assert_eq!(drive.change(&item, 9, false, Some(("payer", 100))), 5);
        assert_eq!(reverse.change(&item, 9, false, Some(("payer", 100))), 5);
        reverse.disks.reverse();
        let mut forward_image = Compound::new();
        let mut reverse_image = Compound::new();
        drive.encode(&mut forward_image).ok_or("forward image")?;
        reverse.encode(&mut reverse_image).ok_or("reverse image")?;
        assert_eq!(forward_image, reverse_image);
        assert_eq!(exact_physical_pair_total(&forward_image, &item, 2), None);
        assert_eq!(
            exact_physical_pair_total(&forward_image, &decoy, 2),
            Some(2)
        );
        Ok(())
    }

    #[test]
    fn legacy_slots_without_an_envelope_eject_the_original_tier() {
        let saved = Disk::empty(Tier::OneK).encode().unwrap();
        let mounted = MountedDisk::decode(&saved).unwrap();
        assert!(mounted.carrier.is_none());
        assert_eq!(
            Stack::parse(&mounted.item().unwrap()).unwrap().id,
            "refinedstorage:1k_storage_disk"
        );
    }
}
