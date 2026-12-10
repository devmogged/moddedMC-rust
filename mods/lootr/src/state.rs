//! Per-container, per-player inventories; empty inventories remain claimed.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Site {
    pub dimension: String,
    pub position: [i32; 3],
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Archive {
    next_id: i64,
    pub records: Vec<Record>,
    /// Identity survives refresh or clearing the last owner's inventory.
    /// Older archives derive bindings from their per-record site fields.
    #[serde(default)]
    bindings: BTreeMap<String, Site>,
    #[serde(default)]
    schedules: BTreeMap<String, crate::lifecycle::Schedule>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    native_refresh: BTreeMap<String, i64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    native_decay: BTreeMap<String, i64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Record {
    pub id: i64,
    pub container: String,
    #[serde(default)]
    pub site: Option<Site>,
    /// A moving native container has no block site. Its immutable UUID is
    /// part of the identity, independently of the menu's runtime entity id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<NativeSite>,
    owner: String,
    size: i32,
    items: Vec<Slot>,
    // Older records were claimed via an open. Keep their visual marker.
    #[serde(default = "opened_default")]
    pub(crate) visual_opened: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct NativeSite {
    pub uuid: String,
    pub family: String,
}

impl NativeSite {
    pub fn container(&self) -> String {
        // Separate native and block key domains while retaining the existing
        // hexadecimal shard addressing format.
        format!(
            "{:x}",
            md5::compute(format!("lootr:native:{}:{}", self.family, self.uuid))
        )
    }
}

/// Exact cause for refusing a native menu's pre-click image. This intentionally
/// reports a slot and category, not private item NBT or component contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreimageMismatch {
    InvalidSavedSize(i32),
    SlotCount {
        saved: usize,
        trial: usize,
    },
    CorruptSavedSlot(i32),
    Occupancy {
        slot: usize,
        saved: bool,
        trial: bool,
    },
    Stack {
        slot: usize,
        difference: StackDifference,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StackDifference {
    MalformedNbt,
    ItemId,
    Count,
    Components,
    OtherTags,
}

/// Canonical comparison of the item's complete typed NBT. Pumpkin serializes
/// an empty `components` compound for a vanilla stack while original Lootr
/// source records may omit it; those two forms denote the same item. All
/// nonempty component values remain part of the exact stale-view CAS.
fn normalized_item_nbt(bytes: &[u8]) -> Option<fastnbt::Value> {
    if bytes.len() > moddedmc_api::abi::MAX_STACK_BYTES {
        return None;
    }
    let mut reader = std::io::Cursor::new(bytes);
    let mut value: fastnbt::Value = fastnbt::from_reader(&mut reader).ok()?;
    if reader.position() != bytes.len() as u64 {
        return None;
    }
    let fastnbt::Value::Compound(ref mut tags) = value else {
        return None;
    };
    if !matches!(tags.get("id"), Some(fastnbt::Value::String(id)) if !id.is_empty())
        || !matches!(tags.get("count"), Some(fastnbt::Value::Int(count)) if *count > 0)
        || tags
            .get("components")
            .is_some_and(|parts| !matches!(parts, fastnbt::Value::Compound(_)))
    {
        return None;
    }
    if matches!(tags.get("components"), Some(fastnbt::Value::Compound(parts)) if parts.is_empty()) {
        tags.remove("components");
    }
    Some(value)
}

fn same_item_nbt(left: &[u8], right: &[u8]) -> bool {
    match (normalized_item_nbt(left), normalized_item_nbt(right)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

fn difference_in_stack(saved: &[u8], trial: &[u8]) -> StackDifference {
    let (Some(fastnbt::Value::Compound(saved)), Some(fastnbt::Value::Compound(trial))) =
        (normalized_item_nbt(saved), normalized_item_nbt(trial))
    else {
        return StackDifference::MalformedNbt;
    };
    if saved.get("id") != trial.get("id") {
        StackDifference::ItemId
    } else if saved.get("count") != trial.get("count") {
        StackDifference::Count
    } else if saved.get("components") != trial.get("components") {
        StackDifference::Components
    } else {
        StackDifference::OtherTags
    }
}

fn opened_default() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Slot {
    index: i32,
    stack: fastnbt::ByteArray,
}

fn owner_key(uuid: [u8; 16]) -> String {
    uuid.iter().map(|b| format!("{b:02x}")).collect()
}

fn supported_slot_count(size: usize) -> bool {
    size == 1 || ((9..=54).contains(&size) && size.is_multiple_of(9))
}

impl Archive {
    /// Retain the allocation high-water mark when moving an existing claim.
    pub(crate) fn partition(&self, accepts: impl Fn(&str) -> bool) -> Self {
        let mut part = Self {
            next_id: self.next_id,
            records: self
                .records
                .iter()
                .filter(|record| accepts(&record.container))
                .cloned()
                .collect(),
            bindings: self
                .bindings
                .iter()
                .filter(|(id, _)| accepts(id))
                .map(|(id, site)| (id.clone(), site.clone()))
                .collect(),
            schedules: self
                .schedules
                .iter()
                .filter(|(id, _)| accepts(id))
                .map(|(id, schedule)| (id.clone(), schedule.clone()))
                .collect(),
            native_refresh: self
                .native_refresh
                .iter()
                .filter(|(id, _)| accepts(id))
                .map(|(id, time)| (id.clone(), *time))
                .collect(),
            native_decay: self
                .native_decay
                .iter()
                .filter(|(id, _)| accepts(id))
                .map(|(id, time)| (id.clone(), *time))
                .collect(),
        };
        // Preserve site ownership in legacy records independently of claims.
        for record in &part.records {
            if let Some(site) = &record.site {
                part.bindings
                    .entry(record.container.clone())
                    .or_insert_with(|| site.clone());
            }
        }
        part
    }

    pub(crate) fn fits_id_space(&self, max: i64) -> bool {
        self.next_id <= max
    }

    pub(crate) fn high_water(&self) -> i64 {
        self.next_id
    }

    pub(crate) fn raise_high_water(&mut self, floor: i64) {
        self.next_id = self.next_id.max(floor);
    }

    pub(crate) fn empty_at(next_id: i64) -> Self {
        Self {
            next_id,
            ..Self::default()
        }
    }

    pub(crate) fn container_ids(&self) -> impl Iterator<Item = &str> {
        self.records
            .iter()
            .map(|r| r.container.as_str())
            .chain(self.bindings.keys().map(String::as_str))
            .chain(self.schedules.keys().map(String::as_str))
            .chain(self.native_refresh.keys().map(String::as_str))
            .chain(self.native_decay.keys().map(String::as_str))
    }

    pub(crate) fn all_containers_match(&self, accepts: impl Fn(&str) -> bool) -> bool {
        self.container_ids().all(accepts)
    }

    /// Reject malformed or ambiguous saved records before exposing any slots.
    pub fn validate(&self) -> bool {
        let mut ids = HashSet::new();
        let mut owners = HashSet::new();
        let mut sites = HashMap::new();
        self.next_id >= 0
            && self
                .schedules
                .iter()
                .all(|(id, schedule)| self.bindings.contains_key(id) && schedule.valid())
            && self
                .native_refresh
                .iter()
                .chain(&self.native_decay)
                .all(|(id, time)| valid_id(id) && *time >= 0 && !self.bindings.contains_key(id))
            && self.bindings.iter().all(|(id, site)| {
                valid_id(id) && !site.dimension.is_empty() && sites.insert(id, site).is_none()
            })
            && self.records.iter().all(|r| {
                let mut slots = HashSet::new();
                r.id > 0
                    && r.id <= self.next_id
                    && ids.insert(r.id)
                    && valid_id(&r.container)
                    && valid_id(&r.owner)
                    && owners.insert((&r.container, &r.owner))
                    && r.native.as_ref().is_none_or(|native| {
                        r.site.is_none()
                            && !self.bindings.contains_key(&r.container)
                            && (!self.has_native_schedule(&r.container) || native.family == "cart")
                            && valid_id(&native.uuid)
                            && matches!(native.family.as_str(), "cart" | "frame")
                            && native.container() == r.container
                            && r.size == if native.family == "cart" { 27 } else { 1 }
                    })
                    && r.site.as_ref().is_none_or(|site| {
                        !site.dimension.is_empty()
                            && *sites.entry(&r.container).or_insert(site) == site
                    })
                    && usize::try_from(r.size).is_ok_and(supported_slot_count)
                    && r.items.iter().all(|item| {
                        (0..r.size).contains(&item.index)
                            && slots.insert(item.index)
                            && !item.stack.is_empty()
                            && item.stack.len() <= moddedmc_api::abi::MAX_STACK_BYTES
                    })
            })
    }

    pub fn site_available(&self, container: &str, site: &Site) -> bool {
        self.bindings
            .get(container)
            .is_none_or(|existing| existing == site)
            && self
                .records
                .iter()
                .filter(|r| r.container == container)
                .all(|r| {
                    r.native.is_none() && r.site.as_ref().is_none_or(|existing| existing == site)
                })
    }

    pub(crate) fn has_binding(&self, container: &str) -> bool {
        self.bindings.contains_key(container)
    }

    pub(crate) fn bind_site(&mut self, container: &str, site: &Site) -> bool {
        if !valid_id(container)
            || site.dimension.is_empty()
            || self.has_native_schedule(container)
            || !self.site_available(container, site)
        {
            return false;
        }
        self.bindings
            .entry(container.into())
            .or_insert_with(|| site.clone());
        true
    }

    /// Move exactly this container's position binding and all of its claims.
    /// Legacy records may have no site. Explicit sites must match the source.
    pub(crate) fn move_site(&mut self, container: &str, from: &Site, to: &Site) -> Option<bool> {
        if !valid_id(container)
            || from.dimension.is_empty()
            || from.dimension != to.dimension
            || !self.site_available(container, from)
        {
            return None;
        }
        let mut changed = self.bindings.get(container) != Some(to);
        if changed {
            self.bindings.insert(container.into(), to.clone());
        }
        for record in self.records.iter_mut().filter(|r| r.container == container) {
            if record.site.as_ref() != Some(to) {
                record.site = Some(to.clone());
                changed = true;
            }
        }
        Some(changed)
    }

    pub(crate) fn open_bounded(
        &mut self,
        container: &str,
        uuid: [u8; 16],
        size: usize,
        max_id: i64,
        generate: impl FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    ) -> Option<i64> {
        if !valid_id(container) {
            return None;
        }
        let owner = owner_key(uuid);
        if let Some(record) = self
            .records
            .iter()
            .find(|r| r.container == container && r.owner == owner)
        {
            return (record.size as usize == size).then_some(record.id);
        }
        if !supported_slot_count(size) {
            return None;
        }
        let id = self.next_id.checked_add(1)?;
        if id > max_id {
            return None;
        }
        let slots = generate()?;
        if slots.len() != size {
            return None;
        }
        let mut record = Record {
            id,
            container: container.into(),
            site: None,
            native: None,
            owner,
            size: size as i32,
            items: Vec::new(),
            visual_opened: true,
        };
        record.replace(slots.iter().map(|s| s.as_deref()))?;
        self.next_id = id;
        self.records.push(record);
        Some(id)
    }

    pub(crate) fn open_native(
        &mut self,
        native: &NativeSite,
        owner: [u8; 16],
        max_id: i64,
        generate: impl FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    ) -> Option<i64> {
        let container = native.container();
        let size = match native.family.as_str() {
            "cart" => 27,
            "frame" => 1,
            _ => return None,
        };
        if !valid_id(&native.uuid)
            || self.bindings.contains_key(&container)
            || (native.family != "cart" && self.has_native_schedule(&container))
            || self
                .records
                .iter()
                .filter(|record| record.container == container)
                .any(|record| record.native.as_ref() != Some(native))
        {
            return None;
        }
        let id = self.open_bounded(&container, owner, size, max_id, generate)?;
        self.get_mut(id, owner)?.native = Some(native.clone());
        Some(id)
    }

    pub fn get(&self, id: i64, uuid: [u8; 16]) -> Option<&Record> {
        let owner = owner_key(uuid);
        self.records.iter().find(|r| r.id == id && r.owner == owner)
    }

    pub fn get_mut(&mut self, id: i64, uuid: [u8; 16]) -> Option<&mut Record> {
        let owner = owner_key(uuid);
        self.records
            .iter_mut()
            .find(|r| r.id == id && r.owner == owner)
    }

    /// Upstream refresh clears all private inventories for this container.
    /// Never recycle menu IDs, even if a stale screen submits another click.
    pub fn refresh(&mut self, container: &str) -> usize {
        self.native_refresh.remove(container);
        if let Some(schedule) = self.schedules.get_mut(container) {
            schedule.refresh_at = None;
        }
        if self
            .schedules
            .get(container)
            .is_some_and(|s| *s == crate::lifecycle::Schedule::default())
        {
            self.schedules.remove(container);
        }
        let before = self.records.len();
        self.records.retain(|record| {
            if record.container != container {
                return true;
            }
            if let Some(site) = &record.site {
                self.bindings
                    .entry(record.container.clone())
                    .or_insert_with(|| site.clone());
            }
            false
        });
        before - self.records.len()
    }

    pub(crate) fn schedule(&self, container: &str) -> Option<&crate::lifecycle::Schedule> {
        self.schedules.get(container)
    }

    fn has_native_schedule(&self, container: &str) -> bool {
        self.native_refresh.contains_key(container) || self.native_decay.contains_key(container)
    }

    pub(crate) fn native_schedule(&self, container: &str) -> crate::lifecycle::Schedule {
        crate::lifecycle::Schedule {
            refresh_at: self.native_refresh.get(container).copied(),
            decay_at: self.native_decay.get(container).copied(),
        }
    }

    pub(crate) fn set_native_schedule(
        &mut self,
        container: &str,
        schedule: &crate::lifecycle::Schedule,
    ) {
        for (timers, deadline) in [
            (&mut self.native_refresh, schedule.refresh_at),
            (&mut self.native_decay, schedule.decay_at),
        ] {
            if let Some(deadline) = deadline {
                timers.insert(container.into(), deadline);
            } else {
                timers.remove(container);
            }
        }
    }

    pub(crate) fn retire_native(&mut self, container: &str, max_id: i64) -> Option<()> {
        // Even an unopened cart changes its archive generation in the
        // settlement, so the journal compares the exact archive preimage.
        let next = self.next_id.checked_add(1).filter(|next| *next <= max_id)?;
        self.refresh(container);
        self.native_decay.remove(container);
        self.next_id = next;
        Some(())
    }

    /// Reject a mutation through an already-open menu when a persisted
    /// *tick-managed* deadline is due, even if the transient budgeted queue
    /// has not processed it. An open-only refresh/decay must not invalidate
    /// this screen until the next use (the upstream policy distinction).
    pub(crate) fn claim_due(
        &self,
        container: &str,
        config: &crate::lifecycle::Config,
        now: i64,
    ) -> bool {
        self.native_schedule(container).due(config, now, true) != crate::lifecycle::Action::None
            || self.schedule(container).is_some_and(|schedule| {
                schedule.due(config, now, true) != crate::lifecycle::Action::None
            })
    }

    pub(crate) fn has_claims(&self, container: &str) -> bool {
        self.records
            .iter()
            .any(|record| record.container == container)
    }

    /// Actual opener membership is independent of the visual marker.
    pub(crate) fn has_owner_claim(&self, container: &str, uuid: [u8; 16]) -> bool {
        let owner = owner_key(uuid);
        self.records
            .iter()
            .any(|record| record.container == container && record.owner == owner)
    }

    pub(crate) fn opener_ids<'a>(&'a self, container: &'a str) -> impl Iterator<Item = &'a str> {
        self.records
            .iter()
            .filter(move |r| r.container == container)
            .map(|r| r.owner.as_str())
    }

    pub(crate) fn visual_owners<'a>(&'a self, container: &'a str) -> impl Iterator<Item = &'a str> {
        self.records
            .iter()
            .filter(move |record| record.container == container && record.visual_opened)
            .map(|record| record.owner.as_str())
    }

    pub(crate) fn owner_record(&self, container: &str, uuid: [u8; 16]) -> Option<&Record> {
        let owner = owner_key(uuid);
        self.records
            .iter()
            .find(|r| r.container == container && r.owner == owner)
    }

    pub(crate) fn set_schedule(
        &mut self,
        container: &str,
        schedule: crate::lifecycle::Schedule,
    ) -> bool {
        if !self.bindings.contains_key(container) || !schedule.valid() {
            return false;
        }
        if schedule == crate::lifecycle::Schedule::default() {
            self.schedules.remove(container);
        } else {
            self.schedules.insert(container.into(), schedule);
        }
        true
    }

    /// Evaluate a bound container against a supplied persisted world age.
    /// Refresh and its deadline reset are one shard mutation. Decay is a
    /// proposal: callers must guard the block/entity replacement separately.
    pub(crate) fn advance_lifecycle(
        &mut self,
        container: &str,
        config: &crate::lifecycle::Config,
        now: i64,
        table: Option<&str>,
        ticking: bool,
        structures: crate::lifecycle::StructureMatches,
    ) -> Option<crate::lifecycle::Action> {
        use crate::lifecycle::Action;
        let site = self.bindings.get(container)?.clone();
        let mut schedule = self.schedule(container).cloned().unwrap_or_default();
        let action = schedule.due(config, now, ticking);
        if action == Action::Decay {
            return Some(action);
        }
        if action == Action::Refresh {
            self.refresh(container);
            schedule.refresh_at = None;
            // The Java tick clears hasBeenOpened; only a subsequent open
            // starts the next deadline. The open path starts it immediately.
            if ticking {
                self.set_schedule(container, schedule);
                return Some(action);
            }
        }
        if !ticking || self.records.iter().any(|r| r.container == container) {
            schedule.begin(config, now, table, &site.dimension, ticking, structures);
        }
        self.set_schedule(container, schedule);
        Some(action)
    }

    pub(crate) fn mark_visual(&mut self, container: &str, uuid: [u8; 16], opened: bool) -> bool {
        let owner = owner_key(uuid);
        let Some(record) = self
            .records
            .iter_mut()
            .find(|r| r.container == container && r.owner == owner)
        else {
            return false;
        };
        let changed = record.visual_opened != opened;
        record.visual_opened = opened;
        changed
    }

    /// The upstream administrative clear removes a player's stored inventories.
    pub(crate) fn clear_player_sites(&mut self, uuid: [u8; 16]) -> (usize, Vec<Site>) {
        let owner = owner_key(uuid);
        let before = self.records.len();
        let mut sites = Vec::new();
        self.records.retain(|record| {
            if record.owner != owner {
                return true;
            }
            if let Some(site) = &record.site {
                sites.push(site.clone());
                self.bindings
                    .entry(record.container.clone())
                    .or_insert_with(|| site.clone());
            }
            false
        });
        (before - self.records.len(), sites)
    }
}

pub fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

impl Record {
    pub fn slots(&self) -> Vec<Option<Vec<u8>>> {
        let mut slots = vec![None; self.size as usize];
        for item in &self.items {
            if let Some(slot) = slots.get_mut(item.index as usize) {
                *slot = Some(item.stack.iter().map(|b| *b as u8).collect());
            }
        }
        slots
    }

    /// Exact pre-click comparison for a menu transfer. Check every slot,
    /// including empties, against the authoritative persisted claim. Native
    /// stack bytes contain components as well as item identity and count; a
    /// same-count item with different components is a stale view too.
    ///
    /// Older valid archive records may list occupied slots out of order.
    /// Compare by slot index and reject duplicate/corrupt indices rather than
    /// relying on their serialization order.
    pub fn matches_slots<'a>(
        &self,
        expected: impl ExactSizeIterator<Item = Option<&'a [u8]>>,
    ) -> bool {
        self.check_slots(expected).is_ok()
    }

    /// Compare the saved claim to the host's full pre-click image and report
    /// the first exact mismatch. A persisted record may enumerate occupied
    /// slots in any order, but duplicate entries are never accepted. The
    /// comparison understands NBT map order and absent/empty components,
    /// without ignoring any actual item count or component difference.
    pub fn check_slots<'a>(
        &self,
        expected: impl ExactSizeIterator<Item = Option<&'a [u8]>>,
    ) -> Result<(), PreimageMismatch> {
        let Ok(size) = usize::try_from(self.size) else {
            return Err(PreimageMismatch::InvalidSavedSize(self.size));
        };
        if !supported_slot_count(size) {
            return Err(PreimageMismatch::InvalidSavedSize(self.size));
        }
        if expected.len() != size {
            return Err(PreimageMismatch::SlotCount {
                saved: size,
                trial: expected.len(),
            });
        }
        let mut occupied: [Option<&Slot>; 54] = [None; 54];
        for item in &self.items {
            let Ok(index) = usize::try_from(item.index) else {
                return Err(PreimageMismatch::CorruptSavedSlot(item.index));
            };
            if index >= size
                || item.stack.is_empty()
                || item.stack.len() > moddedmc_api::abi::MAX_STACK_BYTES
                || occupied[index].replace(item).is_some()
            {
                return Err(PreimageMismatch::CorruptSavedSlot(item.index));
            }
        }
        for (index, proposed) in expected.enumerate() {
            match (occupied[index], proposed) {
                (None, None) => {}
                (Some(existing), Some(bytes)) => {
                    // Named-root NBT compounds are unordered. Persisted Java
                    // loot may omit the empty components compound which the
                    // host explicitly serializes for an identical item.
                    if existing.stack.len() == bytes.len()
                        && existing
                            .stack
                            .iter()
                            .zip(bytes)
                            .all(|(&saved, &trial)| saved as u8 == trial)
                    {
                        if normalized_item_nbt(bytes).is_some() {
                            continue;
                        }
                        return Err(PreimageMismatch::Stack {
                            slot: index,
                            difference: StackDifference::MalformedNbt,
                        });
                    }
                    // Differently serialized images need semantic decoding.
                    let saved: Vec<u8> = existing.stack.iter().map(|b| *b as u8).collect();
                    if !same_item_nbt(&saved, bytes) {
                        return Err(PreimageMismatch::Stack {
                            slot: index,
                            difference: difference_in_stack(&saved, bytes),
                        });
                    }
                }
                (saved, trial) => {
                    return Err(PreimageMismatch::Occupancy {
                        slot: index,
                        saved: saved.is_some(),
                        trial: trial.is_some(),
                    });
                }
            }
        }
        Ok(())
    }

    /// The pre-click CAS and mutation form one operation on the record held
    /// under the caller's archive/save fence. Any mismatch or invalid proposed
    /// stack leaves the original record untouched.
    pub fn replace_if_matches<'a, 'b>(
        &mut self,
        before: impl ExactSizeIterator<Item = Option<&'a [u8]>>,
        after: impl ExactSizeIterator<Item = Option<&'b [u8]>>,
    ) -> Option<()> {
        self.matches_slots(before).then_some(())?;
        if usize::try_from(self.size).ok()? != after.len() {
            return None;
        }
        let after: Vec<_> = after.collect();
        if after.iter().flatten().any(|bytes| {
            bytes.len() > moddedmc_api::abi::MAX_STACK_BYTES || normalized_item_nbt(bytes).is_none()
        }) {
            return None;
        }
        self.replace(after.into_iter())
    }

    pub fn replace<'a>(
        &mut self,
        slots: impl ExactSizeIterator<Item = Option<&'a [u8]>>,
    ) -> Option<()> {
        if slots.len() != self.size as usize {
            return None;
        }
        let mut items = Vec::new();
        for (index, stack) in slots.enumerate() {
            if let Some(stack) = stack {
                if stack.is_empty() || stack.len() > moddedmc_api::abi::MAX_STACK_BYTES {
                    return None;
                }
                items.push(Slot {
                    index: index as i32,
                    stack: fastnbt::ByteArray::new(stack.iter().map(|b| *b as i8).collect()),
                });
            }
        }
        self.items = items;
        Some(())
    }
}
