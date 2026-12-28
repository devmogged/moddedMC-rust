//! v3.2.1 StorageConfiguration for the digital sources of a network.
//! The source filters insertion only, keeps insert-only contents visible,
//! and distinguishes accepted (including voided) from actually stored items.
use crate::{
    Runtime, disk,
    fluid_storage::{self, Resource},
    interface::{Entry, FLUID_LIMIT, Interface},
    network::Network,
    settings::{self, Compound, Settings},
    stack::Stack,
    storage_block_tier,
};
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{EntitySnapshot, World},
};
use std::cmp::Reverse;

const KEY: &str = "refinedstorage_storage_policy";
pub const SLOTS: usize = 9;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Access {
    #[default]
    Both,
    Insert,
    Extract,
}

impl Access {
    pub fn next(self) -> Self {
        match self {
            Self::Both => Self::Insert,
            Self::Insert => Self::Extract,
            Self::Extract => Self::Both,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Both => "Insert and extract",
            Self::Insert => "Insert only",
            Self::Extract => "Extract only",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Redstone {
    #[default]
    Ignore,
    High,
    Low,
}

impl Redstone {
    pub fn from_id(id: i8) -> Option<Self> {
        match id {
            0 => Some(Self::Ignore),
            1 => Some(Self::High),
            2 => Some(Self::Low),
            _ => None,
        }
    }
    pub fn id(self) -> i8 {
        match self {
            Self::Ignore => 0,
            Self::High => 1,
            Self::Low => 2,
        }
    }
    pub fn icon(self) -> &'static str {
        match self {
            Self::Ignore => "minecraft:lever",
            Self::High => "minecraft:redstone_torch",
            Self::Low => "minecraft:redstone",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Ignore => Self::High,
            Self::High => Self::Low,
            Self::Low => Self::Ignore,
        }
    }
    pub fn active(self, powered: bool) -> bool {
        match self {
            Self::Ignore => true,
            Self::High => powered,
            Self::Low => !powered,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Ignore => "Ignore redstone",
            Self::High => "High signal",
            Self::Low => "Low signal",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Policy {
    pub insert_priority: i32,
    pub extract_priority: i32,
    pub access: Access,
    pub redstone: Redstone,
    pub allowlist: bool,
    pub fuzzy: bool,
    pub void_excess: bool,
    pub filters: crate::transfer::Filters,
    pub fluid_filters: [Option<Resource>; SLOTS],
    pub fluid_edit: bool,
    // Old saves used a bucket item ghost for both resource types. Retain
    // that behavior only for untouched legacy slots, not newly edited ones.
    legacy_bucket_slots: u16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Moved {
    pub accepted: u32,
    pub stored: u32,
}

impl Policy {
    /// A ghost slot copies one item without consuming the cursor.
    pub fn set_filter(&mut self, index: usize, item: Option<&Stack>) -> bool {
        let Some(slot) = self.fluid_filters.get_mut(index) else {
            return false;
        };
        let legacy = self.legacy_bucket_slots & (1 << index) != 0;
        self.legacy_bucket_slots &= !(1 << index);
        if let Some(fluid) = item
            .filter(|_| self.fluid_edit)
            .and_then(fluid_storage::from_bucket)
        {
            let changed = slot.as_ref() != Some(&fluid);
            *slot = Some(fluid);
            return self.filters.set(index, None) || changed || legacy;
        }
        let removed = slot.take().is_some();
        self.filters.set(index, item) || removed || legacy
    }
    pub fn clear_filters(&mut self) -> bool {
        let fluid = std::mem::take(&mut self.fluid_filters)
            .iter()
            .any(Option::is_some);
        let legacy = std::mem::take(&mut self.legacy_bucket_slots) != 0;
        self.filters.clear() || fluid || legacy
    }
    pub fn legacy_bucket(&self, index: usize) -> bool {
        index < SLOTS && self.legacy_bucket_slots & (1 << index) != 0
    }
    fn allows_fluid(&self, resource: &Resource) -> bool {
        let found = self.fluid_filters.iter().flatten().any(|filter| {
            if self.fuzzy {
                filter.id == resource.id
            } else {
                filter == resource
            }
        }) || fluid_storage::bucket_item(resource)
            .as_deref()
            .and_then(Stack::of)
            .is_some_and(|sample| {
                self.filters.iter().enumerate().any(|(index, filter)| {
                    self.legacy_bucket(index)
                        && filter.as_ref().is_some_and(|filter| {
                            if self.fuzzy {
                                filter.id == sample.id
                            } else {
                                filter.same_item(&sample)
                            }
                        })
                })
            });
        found == self.allowlist
    }
    fn allows(&self, item: &Stack) -> bool {
        let found = self.filters.iter().flatten().any(|filter| {
            if self.fuzzy {
                filter.id == item.id
            } else {
                filter.same_item(item)
            }
        });
        found == self.allowlist
    }
    fn change_as(
        &self,
        cell: &mut dyn Cell,
        item: &Stack,
        amount: u32,
        insert: bool,
        actor: Option<(&str, u64)>,
    ) -> Moved {
        if insert {
            if self.access == Access::Extract
                || !self.allows(item)
                || disk::Tier::from_item(&item.id).is_some()
                || !cell.has_items()
            {
                return Moved::default();
            }
            let stored = cell.change(item, amount, true, actor);
            Moved {
                accepted: if self.allowlist && self.void_excess {
                    amount
                } else {
                    stored
                },
                stored,
            }
        } else {
            if self.access == Access::Insert {
                return Moved::default();
            }
            let taken = cell.change(item, amount, false, actor);
            Moved {
                accepted: taken,
                stored: taken,
            }
        }
    }
}

impl Settings for Policy {
    fn decode(root: &Compound) -> Option<Self> {
        let Some(raw) = root.get(KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(data) = raw else {
            return None;
        };
        let int = |name| match data.get(name)? {
            Value::Int(value) => Some(*value),
            _ => None,
        };
        let byte = |name| match data.get(name)? {
            Value::Byte(value) => Some(*value),
            _ => None,
        };
        let flag = |name| match byte(name)? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        };
        let Value::List(filters) = data.get("filters")? else {
            return None;
        };
        let mut policy = Self {
            insert_priority: int("insert_priority")?,
            extract_priority: int("extract_priority")?,
            access: match byte("access")? {
                0 => Access::Both,
                1 => Access::Insert,
                2 => Access::Extract,
                _ => return None,
            },
            redstone: match byte("redstone")? {
                0 => Redstone::Ignore,
                1 => Redstone::High,
                2 => Redstone::Low,
                _ => return None,
            },
            allowlist: flag("allowlist")?,
            fuzzy: flag("fuzzy")?,
            void_excess: flag("void_excess")?,
            filters: crate::transfer::Filters::decode(filters)?,
            ..Self::default()
        };
        if let Some(Value::List(entries)) = data.get("fluid_filters") {
            if entries.len() != SLOTS {
                return None;
            }
            for ((slot, item), entry) in policy
                .fluid_filters
                .iter_mut()
                .zip(policy.filters.iter())
                .zip(entries)
            {
                let Value::Compound(fields) = entry else {
                    return None;
                };
                if fields.is_empty() {
                    continue;
                }
                if item.is_some() {
                    return None;
                }
                let mut records = fluid_storage::decode_records(&Value::List(vec![entry.clone()]))?;
                let record = records.pop()?;
                if record.amount != fluid_storage::BUCKET {
                    return None;
                }
                *slot = Some(record.resource);
            }
        } else if data.contains_key("fluid_filters") {
            return None;
        }
        let old_bucket_slots =
            policy
                .filters
                .iter()
                .enumerate()
                .fold(0u16, |mask, (index, filter)| {
                    if filter.as_ref().is_some_and(|item| {
                        matches!(
                            item.id.as_str(),
                            "minecraft:water_bucket" | "minecraft:lava_bucket"
                        )
                    }) {
                        mask | (1 << index)
                    } else {
                        mask
                    }
                });
        policy.legacy_bucket_slots = match data.get("legacy_bucket_slots") {
            Some(Value::Int(mask)) => {
                let mask = u16::try_from(*mask).ok()?;
                if mask & !old_bucket_slots != 0 {
                    return None;
                }
                mask
            }
            None if !data.contains_key("fluid_filters") => old_bucket_slots,
            None => 0,
            _ => return None,
        };
        policy.fluid_edit = match data.get("fluid_edit") {
            None | Some(Value::Byte(0)) => false,
            Some(Value::Byte(1)) => true,
            _ => return None,
        };
        Some(policy)
    }
    fn encode(&self, root: &mut Compound) -> Option<()> {
        let mut fluids = Vec::with_capacity(SLOTS);
        for (fluid, item) in self.fluid_filters.iter().zip(self.filters.iter()) {
            let entry = if let Some(resource) = fluid {
                if item.is_some() || !resource.valid() {
                    return None;
                }
                let Value::List(mut records) =
                    fluid_storage::encode_records(&[fluid_storage::Record {
                        resource: resource.clone(),
                        amount: fluid_storage::BUCKET,
                    }])
                else {
                    return None;
                };
                records.pop()?
            } else {
                Value::Compound(Compound::new())
            };
            fluids.push(entry);
        }
        root.insert(
            KEY.into(),
            Value::Compound(Compound::from([
                ("insert_priority".into(), Value::Int(self.insert_priority)),
                ("extract_priority".into(), Value::Int(self.extract_priority)),
                ("access".into(), Value::Byte(self.access as i8)),
                ("redstone".into(), Value::Byte(self.redstone as i8)),
                ("allowlist".into(), Value::Byte(i8::from(self.allowlist))),
                ("fuzzy".into(), Value::Byte(i8::from(self.fuzzy))),
                (
                    "void_excess".into(),
                    Value::Byte(i8::from(self.void_excess)),
                ),
                ("filters".into(), Value::List(self.filters.encode())),
                ("fluid_filters".into(), Value::List(fluids)),
                ("fluid_edit".into(), Value::Byte(i8::from(self.fluid_edit))),
                (
                    "legacy_bucket_slots".into(),
                    Value::Int(i32::from(self.legacy_bucket_slots)),
                ),
            ])),
        );
        Some(())
    }
}

pub fn load(world: World<'_>, site: Pos) -> Option<Policy> {
    settings::load(world, site)
}

pub fn update(world: World<'_>, site: Pos, change: impl FnOnce(&mut Policy) -> bool) -> bool {
    settings::update(world, site, change)
}

/// A single drive (all its disks) or one built-in storage block.
pub trait Cell {
    fn has_items(&self) -> bool;
    fn change(
        &mut self,
        item: &Stack,
        amount: u32,
        insert: bool,
        actor: Option<(&str, u64)>,
    ) -> u32;
}

impl Cell for disk::Drive {
    fn has_items(&self) -> bool {
        self.capacity() != 0
    }
    fn change(
        &mut self,
        item: &Stack,
        amount: u32,
        insert: bool,
        actor: Option<(&str, u64)>,
    ) -> u32 {
        if actor.is_some() {
            self.change(item, amount, insert, actor)
        } else if insert {
            self.insert(item, amount)
        } else {
            self.withdraw(item, amount)
        }
    }
}
impl Cell for disk::Disk {
    fn has_items(&self) -> bool {
        !self.tier.fluid()
    }
    fn change(
        &mut self,
        item: &Stack,
        amount: u32,
        insert: bool,
        actor: Option<(&str, u64)>,
    ) -> u32 {
        let moved = if insert {
            self.insert(item, amount)
        } else {
            self.withdraw(item, amount)
        };
        if moved > 0
            && let Some((actor, time)) = actor
        {
            self.track(item, actor, time);
        }
        moved
    }
}

#[derive(Clone, Copy)]
enum Backend {
    Drive,
    Block(disk::Tier),
    Interface,
}

pub struct Target {
    pub site: Pos,
    backend: Backend,
    pub policy: Policy,
    preimage: Option<Value>,
    state: u32,
    incarnation: u64,
}

impl Target {
    pub fn at(world: World<'_>, site: Pos, tier: Option<disk::Tier>) -> Option<Self> {
        let snapshot = world.entity_snapshot(site)?;
        let root: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
        Some(Self {
            site,
            backend: tier.map_or(Backend::Drive, Backend::Block),
            policy: Policy::decode(&root)?,
            preimage: root.get(KEY).cloned(),
            state: snapshot.state,
            incarnation: snapshot.incarnation,
        })
    }
    fn interface(world: World<'_>, site: Pos, external: crate::transfer::External) -> Option<Self> {
        let snapshot = world.entity_snapshot(site)?;
        if !crate::blocks::is_interface(snapshot.state) {
            return None;
        }
        let policy = Policy {
            access: match (external.can_insert, external.can_extract) {
                (true, true) => Access::Both,
                (true, false) => Access::Insert,
                (false, true) => Access::Extract,
                _ => return None,
            },
            insert_priority: external.insert_priority,
            extract_priority: external.extract_priority,
            filters: external.filters,
            fluid_filters: external.fluid_filters,
            fuzzy: external.fuzzy,
            allowlist: external.allowlist,
            ..Default::default()
        };
        Some(Self {
            site,
            backend: Backend::Interface,
            policy,
            preimage: None,
            state: snapshot.state,
            incarnation: snapshot.incarnation,
        })
    }

    pub(crate) fn is_interface(&self) -> bool {
        matches!(self.backend, Backend::Interface)
    }

    pub fn active(&self, world: World<'_>) -> bool {
        self.policy
            .redstone
            .active(world.has_neighbor_signal(self.site))
    }
    fn matches(&self, snapshot: &EntitySnapshot) -> bool {
        snapshot.state == self.state
            && snapshot.incarnation == self.incarnation
            && fastnbt::from_bytes::<Compound>(&snapshot.nbt)
                .ok()
                .is_some_and(|root| root.get(KEY) == self.preimage.as_ref())
    }
    fn prepare<R>(
        &self,
        world: World<'_>,
        change: impl FnOnce(&mut dyn Cell) -> Option<R>,
    ) -> Option<(EntitySnapshot, Vec<u8>, R)> {
        let before = world.entity_snapshot(self.site)?;
        let (replacement, result) = self.prepare_image(world, &before, &before.nbt, change)?;
        Some((before, replacement, result))
    }

    fn prepare_image<R>(
        &self,
        world: World<'_>,
        before: &EntitySnapshot,
        staged: &[u8],
        change: impl FnOnce(&mut dyn Cell) -> Option<R>,
    ) -> Option<(Vec<u8>, R)> {
        if !self.active(world) || !self.matches(before) {
            return None;
        }
        let mut root: Compound = fastnbt::from_bytes(staged).ok()?;
        if root.get(KEY) != self.preimage.as_ref() {
            return None;
        }
        let result = match self.backend {
            Backend::Drive => disk::edit_drive(&mut root, |drive| change(drive)),
            Backend::Block(tier) => disk::edit_block(&mut root, tier, |disk| change(disk)),
            Backend::Interface => {
                settings::edit_image::<Interface, _>(&mut root, |state| change(state))
            }
        }?;
        Some((fastnbt::to_bytes(&root).ok()?, result))
    }

    /// The multi-resource Stack Disk Interface path is only for one ordinary
    /// finite owned item block. In particular, accepted Void offers are not
    /// retained credits and cannot fund this exact paired work plan.
    pub(crate) fn stack_work_item_bank(&self) -> bool {
        matches!(self.backend, Backend::Block(tier) if !tier.fluid() && !tier.unlimited())
            && self.policy.access == Access::Both
            && self.policy.redstone == Redstone::Ignore
            && !self.policy.void_excess
    }

    /// One actual owned-bank preimage and its finite item contents. Later
    /// pure changes must retain this cell's actual policy preimage.
    pub(crate) fn stack_work_item_snapshot(
        &self,
        world: World<'_>,
    ) -> Option<(EntitySnapshot, disk::Disk)> {
        let Backend::Block(tier) = self.backend else {
            return None;
        };
        if !self.stack_work_item_bank() {
            return None;
        }
        let before = world.entity_snapshot(self.site)?;
        if !self.matches(&before) {
            return None;
        }
        let root = fastnbt::from_bytes(&before.nbt).ok()?;
        Some((before, disk::decode_block(&root, tier)?))
    }

    /// The selected bank's insertion filter is an actual refusal, rather
    /// than an unknown capacity. Extraction keeps its ordinary visible order.
    pub(crate) fn stack_work_allows(&self, item: &Stack, insert: bool) -> bool {
        !insert || self.policy.allows(item)
    }

    /// Plan one exact resource row into an already staged owned bank. The
    /// caller journals the final image against the same original snapshot.
    pub(crate) fn prepare_stack_work_move(
        &self,
        world: World<'_>,
        before: &EntitySnapshot,
        staged: &[u8],
        item: &Stack,
        amount: u32,
        insert: bool,
    ) -> Option<(Vec<u8>, Moved)> {
        if !self.stack_work_item_bank() {
            return None;
        }
        self.prepare_image(world, before, staged, |cell| {
            self.change_item(cell, item, amount, insert, None)
        })
    }

    /// A bucket item and its contents can come from two disks in one Drive.
    /// Complete the already-staged fluid edit rather than writing two images.
    pub fn extract_one_from_staged(
        &self,
        world: World<'_>,
        before: &EntitySnapshot,
        staged: &[u8],
        item: &Stack,
        actor: &str,
    ) -> Option<Vec<u8>> {
        let (replacement, _) = self.prepare_image(world, before, staged, |cell| {
            let moved = self.change_item(cell, item, 1, false, Some(actor))?;
            (moved.accepted == 1).then_some(())
        })?;
        Some(replacement)
    }

    pub(crate) fn ordinary_item_pair(&self) -> bool {
        matches!(self.backend, Backend::Block(tier) if !tier.fluid() && !tier.unlimited())
            && self.policy.redstone == Redstone::Ignore
            && !self.policy.void_excess
    }

    fn ordinary_drive_pair(&self) -> bool {
        matches!(self.backend, Backend::Drive)
            && self.policy.access == Access::Both
            && self.policy.redstone == Redstone::Ignore
            && !self.policy.void_excess
            && !self.policy.allowlist
            && !self.policy.fuzzy
            && self.policy.filters.iter().all(Option::is_none)
            && self.policy.fluid_filters.iter().all(Option::is_none)
    }

    fn drive_pair_image(&self, before: &EntitySnapshot) -> Option<bool> {
        if !self.ordinary_drive_pair() || !self.matches(before) {
            return None;
        }
        let root = fastnbt::from_bytes::<Compound>(&before.nbt).ok()?;
        Some(disk::Drive::decode(&root)?.one_physical_item_disk())
    }

    pub(crate) fn ordinary_drive_pair_current(&self, world: World<'_>) -> Option<bool> {
        self.drive_pair_image(&world.entity_snapshot(self.site)?)
    }

    fn ordinary_drive_pair_total(
        &self,
        before: &EntitySnapshot,
        item: &Stack,
        disks: usize,
    ) -> Option<u32> {
        if !self.ordinary_drive_pair() || !self.matches(before) {
            return None;
        }
        let root: Compound = fastnbt::from_bytes(&before.nbt).ok()?;
        disk::exact_physical_pair_total(&root, item, disks)
    }

    pub(crate) fn ordinary_drive_pair_current_total(
        &self,
        world: World<'_>,
        item: &Stack,
        disks: usize,
    ) -> Option<u32> {
        self.ordinary_drive_pair_total(&world.entity_snapshot(self.site)?, item, disks)
    }

    /// In a selected three-cartridge withdrawal, the high-priority two-disk
    /// bank must exhaust both exact stocks and the low-priority single disk
    /// must pay all of the remainder. Recheck the actual images to be paid.
    pub(crate) fn prepare_exhaustive_drive_pair_withdraw(
        &self,
        world: World<'_>,
        item: &Stack,
        amount: u32,
        disks: usize,
        actor: &str,
    ) -> Option<(EntitySnapshot, Vec<u8>, Moved)> {
        let before = world.entity_snapshot(self.site)?;
        let total = self.ordinary_drive_pair_total(&before, item, disks)?;
        let expected = match disks {
            2 if total < amount => total,
            1 if amount > 0 && amount <= total => amount,
            _ => return None,
        };
        let (replacement, moved) = self.prepare_image(world, &before, &before.nbt, |cell| {
            Some(self.policy.change_as(
                cell,
                item,
                amount,
                false,
                Some((actor, crate::autocrafting::now_millis())),
            ))
        })?;
        (moved.accepted == expected && moved.stored == expected).then_some((
            before,
            replacement,
            moved,
        ))
    }

    /// Distinguish a genuine empty/full exact quote from an unavailable or
    /// replaced provider. A zero offer still contributes its unchanged image
    /// to the combined gesture rather than skipping a busy or unreadable bank.
    pub(crate) fn prepare_item_pair_move(
        &self,
        world: World<'_>,
        item: &Stack,
        amount: u32,
        insert: bool,
        actor: &str,
    ) -> Option<(EntitySnapshot, Vec<u8>, Moved)> {
        let change = |cell: &mut dyn Cell| {
            Some(self.policy.change_as(
                cell,
                item,
                amount,
                insert,
                Some((actor, crate::autocrafting::now_millis())),
            ))
        };
        let (before, mut replacement, moved) = if self.ordinary_item_pair() {
            self.prepare(world, change)?
        } else {
            // Inspect the physical disk in the very preimage to be paid.
            // A replacement after initial route selection cannot turn this
            // quote into a multi-cartridge or general Drive operation.
            let before = world.entity_snapshot(self.site)?;
            if self.drive_pair_image(&before) != Some(true) {
                return None;
            }
            let (replacement, moved) = self.prepare_image(world, &before, &before.nbt, change)?;
            (before, replacement, moved)
        };
        if moved.accepted != moved.stored || moved.accepted > amount {
            return None;
        }
        if moved.accepted == 0 {
            replacement.clone_from(&before.nbt);
        }
        Some((before, replacement, moved))
    }

    pub fn prepare_move(
        &self,
        world: World<'_>,
        item: &Stack,
        amount: u32,
        insert: bool,
    ) -> Option<(EntitySnapshot, Vec<u8>, Moved)> {
        self.prepare_move_as(world, item, amount, insert, None)
    }
    pub fn prepare_move_as(
        &self,
        world: World<'_>,
        item: &Stack,
        amount: u32,
        insert: bool,
        actor: Option<&str>,
    ) -> Option<(EntitySnapshot, Vec<u8>, Moved)> {
        self.prepare(world, |cell| {
            self.change_item(cell, item, amount, insert, actor)
        })
    }

    fn change_item(
        &self,
        cell: &mut dyn Cell,
        item: &Stack,
        amount: u32,
        insert: bool,
        actor: Option<&str>,
    ) -> Option<Moved> {
        if insert && self.is_interface() && !self.policy.allows(item) {
            return None;
        }
        let moved = self.policy.change_as(
            cell,
            item,
            amount,
            insert,
            actor.map(|name| (name, crate::autocrafting::now_millis())),
        );
        (moved.accepted > 0).then_some(moved)
    }

    pub fn move_items(&self, world: World<'_>, item: &Stack, amount: u32, insert: bool) -> Moved {
        self.move_items_as(world, item, amount, insert, None)
    }
    pub fn move_items_as(
        &self,
        world: World<'_>,
        item: &Stack,
        amount: u32,
        insert: bool,
        actor: Option<&str>,
    ) -> Moved {
        let edit = if actor.is_some() {
            self.prepare_move_as(world, item, amount, insert, actor)
        } else {
            self.prepare_move(world, item, amount, insert)
        };
        edit.filter(|(snapshot, replacement, _)| {
            world.compare_entity(self.site, snapshot, replacement)
        })
        .map_or_else(Moved::default, |(_, _, moved)| moved)
    }
    pub fn records(&self, world: World<'_>) -> Option<Vec<disk::Record>> {
        if !self.active(world) {
            return Some(Vec::new());
        }
        let snapshot = world.entity_snapshot(self.site)?;
        if !self.matches(&snapshot) {
            return None;
        }
        let root = fastnbt::from_bytes::<Compound>(&snapshot.nbt).ok()?;
        match self.backend {
            Backend::Drive => Some(disk::Drive::decode(&root)?.records().cloned().collect()),
            Backend::Block(tier) => Some(disk::decode_block(&root, tier)?.items),
            Backend::Interface => Some(
                Interface::decode(&root)?
                    .stock
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| {
                        let Entry::Item(sample) = entry else {
                            return None;
                        };
                        Some(disk::Record {
                            count: u64::from(sample.count),
                            sample,
                        })
                    })
                    .collect(),
            ),
        }
    }
    /// Exact fluid ID/components remain separate from item keys.
    pub fn fluid_records(&self, world: World<'_>) -> Option<Vec<crate::fluid_storage::Record>> {
        if !self.active(world) {
            return Some(Vec::new());
        }
        let snapshot = world.entity_snapshot(self.site)?;
        if !self.matches(&snapshot) {
            return None;
        }
        let root = fastnbt::from_bytes::<Compound>(&snapshot.nbt).ok()?;
        match self.backend {
            Backend::Drive => Some(
                disk::Drive::decode(&root)?
                    .disks
                    .into_iter()
                    .flatten()
                    .flat_map(|disk| disk.into_contents().fluids)
                    .collect(),
            ),
            Backend::Block(tier) => Some(disk::decode_block(&root, tier)?.fluids),
            Backend::Interface => Some(
                Interface::decode(&root)?
                    .stock
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| {
                        let Entry::Fluid(record) = entry else {
                            return None;
                        };
                        Some(record)
                    })
                    .collect(),
            ),
        }
    }
    pub fn fluid_capacity(&self, world: World<'_>) -> Option<u64> {
        let snapshot = world.entity_snapshot(self.site)?;
        if !self.matches(&snapshot) {
            return None;
        }
        let root = fastnbt::from_bytes::<Compound>(&snapshot.nbt).ok()?;
        match self.backend {
            Backend::Drive => Some(disk::Drive::decode(&root)?.fluid_capacity()),
            Backend::Block(tier) => Some(if tier.fluid() { tier.capacity() } else { 0 }),
            Backend::Interface => Some(
                Interface::decode(&root)?
                    .stock
                    .iter()
                    .filter(|entry| !matches!(entry, Some(Entry::Item(_))))
                    .count() as u64
                    * FLUID_LIMIT,
            ),
        }
    }
    /// Stage a partial fluid move, without committing. The quantities are
    /// (accepted, actually stored), including the configured void-excess
    /// behavior. The caller settles all required owners together.
    pub fn prepare_fluid_move(
        &self,
        world: World<'_>,
        resource: &crate::fluid_storage::Resource,
        amount: u64,
        insert: bool,
    ) -> Option<(EntitySnapshot, Vec<u8>, (u64, u64))> {
        self.prepare_fluid_move_as(world, resource, amount, insert, None)
    }

    pub(crate) fn prepare_fluid_move_as(
        &self,
        world: World<'_>,
        resource: &crate::fluid_storage::Resource,
        amount: u64,
        insert: bool,
        actor: Option<&str>,
    ) -> Option<(EntitySnapshot, Vec<u8>, (u64, u64))> {
        use crate::fluid_storage::{change_disk, change_drive, track};
        let actor = actor.map(|name| (name, crate::autocrafting::now_millis()));
        if amount == 0
            || !resource.valid()
            || !self.active(world)
            || self.fluid_capacity(world)? == 0
        {
            return None;
        }
        if insert {
            if self.policy.access == Access::Extract {
                return None;
            }
            if !self.policy.allows_fluid(resource) {
                return None;
            }
        } else if self.policy.access == Access::Insert {
            return None;
        }
        let quantities = |stored| {
            let accepted = if insert && self.policy.allowlist && self.policy.void_excess {
                amount
            } else {
                stored
            };
            (accepted > 0).then_some((accepted, stored))
        };
        let edit = match self.backend {
            Backend::Interface => settings::prepare::<Interface, _>(world, self.site, |state| {
                quantities(u64::from(state.move_fluid(
                    resource,
                    amount.min(u64::from(u32::MAX)) as u32,
                    insert,
                )))
            }),
            Backend::Drive => disk::prepare_update(world, self.site, |drive| {
                quantities(change_drive(drive, resource, amount, insert, actor))
            }),
            Backend::Block(tier) => disk::prepare_block(world, self.site, tier, |disk| {
                let stored = change_disk(disk, resource, amount, insert);
                if stored > 0
                    && let Some((name, time)) = actor
                {
                    track(disk, resource, name, time);
                }
                quantities(stored)
            }),
        }?;
        self.matches(&edit.0).then_some(edit)
    }
    pub fn fluid_tracked(&self, world: World<'_>) -> Option<Vec<crate::fluid_storage::Tracked>> {
        if !self.active(world) || self.policy.access == Access::Extract {
            return Some(Vec::new());
        }
        let snapshot = world.entity_snapshot(self.site)?;
        if !self.matches(&snapshot) {
            return None;
        }
        let root = fastnbt::from_bytes::<Compound>(&snapshot.nbt).ok()?;
        match self.backend {
            Backend::Interface => Some(Vec::new()),
            Backend::Drive => Some(
                disk::Drive::decode(&root)?
                    .disks
                    .into_iter()
                    .flatten()
                    .flat_map(|disk| disk.into_contents().fluid_tracked)
                    .collect(),
            ),
            Backend::Block(tier) => Some(disk::decode_block(&root, tier)?.fluid_tracked),
        }
    }
    pub fn tracked(&self, world: World<'_>) -> Option<Vec<disk::Tracked>> {
        if !self.active(world) || self.policy.access == Access::Extract {
            return Some(Vec::new());
        }
        let snapshot = world.entity_snapshot(self.site)?;
        if !self.matches(&snapshot) {
            return None;
        }
        let root = fastnbt::from_bytes::<Compound>(&snapshot.nbt).ok()?;
        match self.backend {
            Backend::Interface => Some(Vec::new()),
            Backend::Drive => Some(disk::Drive::decode(&root)?.tracked().cloned().collect()),
            Backend::Block(tier) => Some(disk::decode_block(&root, tier)?.tracked),
        }
    }
}

/// Highest priority first for each direction; stable drive-first order at ties.
pub fn targets(api: Runtime, world: World<'_>, net: &Network, insert: bool) -> Option<Vec<Target>> {
    let mut targets = Vec::new();
    for &site in &net.drives {
        targets.push(Target::at(world, site, None)?);
    }
    for &site in &net.storage_blocks {
        let tier = storage_block_tier(api, world, site)?;
        targets.push(Target::at(world, site, Some(tier))?);
    }
    for (endpoint, policy) in crate::transfer::interface_connections(world, net, insert) {
        targets.push(Target::interface(world, endpoint.pos, policy)?);
    }
    targets.sort_by_key(|target| {
        Reverse(if insert {
            target.policy.insert_priority
        } else {
            target.policy.extract_priority
        })
    });
    Some(targets)
}
