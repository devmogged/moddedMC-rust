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

    pub fn open(
        &mut self,
        container: &str,
        uuid: [u8; 16],
        size: usize,
        generate: impl FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    ) -> Option<i64> {
        self.open_bounded(container, uuid, size, i64::MAX, generate)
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
    pub fn clear_player(&mut self, uuid: [u8; 16]) -> usize {
        self.clear_player_sites(uuid).0
    }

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

#[cfg(test)]
mod tests {
    use super::*;
    const CHEST: &str = "00000000000000000000000000000001";

    #[test]
    fn falling_site_move_preserves_spent_and_unspent_claims_after_reload() {
        let from = Site {
            dimension: "minecraft:overworld".into(),
            position: [4, 72, 9],
        };
        let to = Site {
            position: [4, 69, 9],
            ..from.clone()
        };
        let mut archive = Archive::default();
        assert!(archive.bind_site(CHEST, &from));

        let spent = archive
            .open(CHEST, [1; 16], 1, || Some(vec![None]))
            .unwrap();
        let stack = fastnbt::to_bytes(&HashMap::from([
            ("id", fastnbt::Value::String("minecraft:emerald".into())),
            ("count", fastnbt::Value::Int(1)),
        ]))
        .unwrap();
        let unspent = archive
            .open(CHEST, [2; 16], 1, || Some(vec![Some(stack.clone())]))
            .unwrap();
        archive.get_mut(unspent, [2; 16]).unwrap().site = Some(from.clone());
        assert!(archive.mark_visual(CHEST, [2; 16], false));

        assert_eq!(archive.move_site(CHEST, &from, &to), Some(true));
        let saved = fastnbt::to_bytes(&archive).unwrap();
        let mut reloaded: Archive = fastnbt::from_bytes(&saved).unwrap();
        assert!(reloaded.validate());
        assert!(!reloaded.bind_site(CHEST, &from));
        assert_eq!(reloaded.move_site(CHEST, &from, &to), None);
        assert_eq!(reloaded.move_site(CHEST, &to, &to), Some(false));
        assert_eq!(reloaded.open(CHEST, [1; 16], 1, || None), Some(spent));
        let spent = reloaded.get(spent, [1; 16]).unwrap();
        assert!(spent.visual_opened);
        assert_eq!(spent.slots(), [None]);
        assert_eq!(spent.site.as_ref(), Some(&to));
        let unspent = reloaded.get(unspent, [2; 16]).unwrap();
        assert!(!unspent.visual_opened);
        assert_eq!(unspent.slots(), [Some(stack)]);
        assert_eq!(unspent.site.as_ref(), Some(&to));
    }

    #[test]
    fn falling_site_move_rejects_mismatched_legacy_records_and_dimensions() {
        let from = Site {
            dimension: "minecraft:overworld".into(),
            position: [4, 72, 9],
        };
        let to = Site {
            position: [4, 69, 9],
            ..from.clone()
        };
        let other_dimension = Site {
            dimension: "minecraft:the_nether".into(),
            ..to.clone()
        };
        let mut archive = Archive::default();
        assert_eq!(archive.move_site(CHEST, &from, &other_dimension), None);
        assert_eq!(archive.move_site("invalid", &from, &to), None);
        let id = archive
            .open(CHEST, [1; 16], 1, || Some(vec![None]))
            .unwrap();
        archive.get_mut(id, [1; 16]).unwrap().site = Some(to.clone());
        assert_eq!(archive.move_site(CHEST, &from, &to), None);
        assert!(archive.bindings.is_empty());
        assert_eq!(archive.get(id, [1; 16]).unwrap().site.as_ref(), Some(&to));
    }

    #[test]
    fn single_slot_claim_remains_consumed_after_serialization() {
        let mut archive = Archive::default();
        let owner = [1; 16];
        let stack = fastnbt::to_bytes(&HashMap::from([
            ("id", fastnbt::Value::String("minecraft:emerald".into())),
            ("count", fastnbt::Value::Int(1)),
        ]))
        .expect("encode loot stack");
        let id = archive
            .open(CHEST, owner, 1, || Some(vec![Some(stack.clone())]))
            .expect("open single-slot claim");
        archive
            .get_mut(id, owner)
            .expect("find claim")
            .replace_if_matches(
                std::iter::once(Some(stack.as_slice())),
                std::iter::once(None),
            )
            .expect("consume exact stack");

        let saved = fastnbt::to_bytes(&archive).expect("encode consumed claim");
        let mut reloaded: Archive = fastnbt::from_bytes(&saved).expect("reload consumed claim");
        assert!(reloaded.validate());
        assert_eq!(reloaded.open(CHEST, owner, 1, || None), Some(id));
        assert_eq!(
            reloaded.get(id, owner).expect("reopen claim").slots(),
            [None]
        );
        assert!(
            reloaded
                .open(CHEST, [2; 16], 2, || Some(vec![None; 2]))
                .is_none()
        );
    }

    #[test]
    fn absent_components_and_empty_components_match_but_real_components_do_not() {
        use fastnbt::Value;
        let mut plain_tags = HashMap::new();
        plain_tags.insert("id".to_string(), Value::String("minecraft:diamond".into()));
        plain_tags.insert("count".to_string(), Value::Int(7));
        let plain = fastnbt::to_bytes(&plain_tags).unwrap();
        let mut empty_tags = plain_tags.clone();
        empty_tags.insert("components".to_string(), Value::Compound(HashMap::new()));
        let empty = fastnbt::to_bytes(&empty_tags).unwrap();
        let mut altered_tags = empty_tags;
        altered_tags.insert(
            "components".to_string(),
            Value::Compound(HashMap::from([(
                "minecraft:custom_name".into(),
                Value::String("different".into()),
            )])),
        );
        let altered = fastnbt::to_bytes(&altered_tags).unwrap();
        assert!(same_item_nbt(&plain, &empty));
        assert!(same_item_nbt(&empty, &plain));
        assert!(!same_item_nbt(&plain, &altered));
        assert!(!same_item_nbt(&empty, &altered));
    }

    #[test]
    fn preimage_diagnostics_distinguish_equivalent_nbt_from_stale_private_claims() {
        use fastnbt::Value;
        let value = |id: &str, count: i32, name: Option<&str>, extra: Option<i32>| {
            let mut tags = HashMap::from([
                ("id".to_owned(), Value::String(id.to_owned())),
                ("count".to_owned(), Value::Int(count)),
            ]);
            if let Some(name) = name {
                tags.insert(
                    "components".into(),
                    Value::Compound(HashMap::from([(
                        "minecraft:custom_name".to_owned(),
                        Value::String(name.to_owned()),
                    )])),
                );
            }
            if let Some(extra) = extra {
                tags.insert("extra".into(), Value::Int(extra));
            }
            fastnbt::to_bytes(&tags).unwrap()
        };
        let original = value("minecraft:diamond", 7, None, None);
        let mut archive = Archive::default();
        let id = archive
            .open(CHEST, [1; 16], 27, || {
                let mut slots = vec![None; 27];
                slots[0] = Some(original.clone());
                Some(slots)
            })
            .unwrap();
        let record = archive.get_mut(id, [1; 16]).unwrap();
        let mut trial = record.slots();

        let mut canonical: fastnbt::Value = fastnbt::from_bytes(&original).unwrap();
        let fastnbt::Value::Compound(ref mut tags) = canonical else {
            panic!("stack must be a compound");
        };
        tags.insert("components".into(), Value::Compound(HashMap::new()));
        trial[0] = Some(fastnbt::to_bytes(&canonical).unwrap());
        assert_eq!(
            record.check_slots(trial.iter().map(Option::as_deref)),
            Ok(()),
            "empty components are equivalent to absent components after restart"
        );

        for (other, expected) in [
            (
                value("minecraft:emerald", 7, None, None),
                StackDifference::ItemId,
            ),
            (
                value("minecraft:diamond", 6, None, None),
                StackDifference::Count,
            ),
            (
                value("minecraft:diamond", 7, Some("\"renamed\""), None),
                StackDifference::Components,
            ),
            (
                value("minecraft:diamond", 7, None, Some(9)),
                StackDifference::OtherTags,
            ),
            (vec![0x01, 0x02], StackDifference::MalformedNbt),
        ] {
            trial[0] = Some(other);
            assert_eq!(
                record.check_slots(trial.iter().map(Option::as_deref)),
                Err(PreimageMismatch::Stack {
                    slot: 0,
                    difference: expected,
                })
            );
        }
        trial[0] = None;
        assert_eq!(
            record.check_slots(trial.iter().map(Option::as_deref)),
            Err(PreimageMismatch::Occupancy {
                slot: 0,
                saved: true,
                trial: false
            })
        );
        trial[0] = Some(original);
        trial[2] = Some(value("minecraft:stick", 1, None, None));
        assert_eq!(
            record.check_slots(trial.iter().map(Option::as_deref)),
            Err(PreimageMismatch::Occupancy {
                slot: 2,
                saved: false,
                trial: true
            })
        );
        trial[2] = None;
        assert_eq!(
            record.check_slots(trial[..26].iter().map(Option::as_deref)),
            Err(PreimageMismatch::SlotCount {
                saved: 27,
                trial: 26
            })
        );
        record.items.push(record.items[0].clone());
        assert_eq!(
            record.check_slots(trial.iter().map(Option::as_deref)),
            Err(PreimageMismatch::CorruptSavedSlot(0))
        );
        record.items.pop();
        record.size = -1;
        assert_eq!(
            record.check_slots(trial.iter().map(Option::as_deref)),
            Err(PreimageMismatch::InvalidSavedSize(-1))
        );
    }

    #[test]
    fn saved_v1_stacks_are_accepted_after_restart_with_empty_host_components() {
        use fastnbt::Value;
        let mut fields = HashMap::from([
            ("count".to_string(), Value::Int(7)),
            ("id".to_string(), Value::String("minecraft:diamond".into())),
        ]);
        let legacy = fastnbt::to_bytes(&fields).unwrap();
        let mut archive = Archive::default();
        let id = archive
            .open(CHEST, [1; 16], 27, || {
                let mut slots = vec![None; 27];
                slots[0] = Some(legacy);
                Some(slots)
            })
            .unwrap();
        let archived = fastnbt::to_bytes(&archive).unwrap();
        let mut restored: Archive = fastnbt::from_bytes(&archived).unwrap();
        assert!(restored.validate());
        fields.insert("components".into(), Value::Compound(HashMap::new()));
        let host_before = fastnbt::to_bytes(&fields).unwrap();
        let mut proposed = vec![None; 27];
        proposed[2] = Some(host_before.clone());
        let record = restored.get_mut(id, [1; 16]).unwrap();
        let mut before = record.slots();
        before[0] = Some(host_before);
        assert_eq!(
            record.check_slots(before.iter().map(Option::as_deref)),
            Ok(())
        );
        assert!(
            record
                .replace_if_matches(
                    before.iter().map(Option::as_deref),
                    proposed.iter().map(Option::as_deref)
                )
                .is_some()
        );
        assert!(record.slots()[0].is_none());
        assert_eq!(record.slots()[2], proposed[2]);
        let second_restart: Archive =
            fastnbt::from_bytes(&fastnbt::to_bytes(&restored).unwrap()).unwrap();
        assert!(second_restart.validate());
        assert_eq!(
            second_restart.get(id, [1; 16]).unwrap().slots()[2],
            proposed[2]
        );
    }

    #[test]
    fn persisted_expiry_blocks_late_menu_changes_across_restart_and_refresh() {
        let site = Site {
            dimension: "minecraft:overworld".into(),
            position: [4, 65, -3],
        };
        let mut archive = Archive::default();
        assert!(archive.bind_site(CHEST, &site));
        let alice = archive
            .open(CHEST, [1; 16], 27, || {
                let mut slots = vec![None; 27];
                slots[0] = Some(vec![1, 2, 3]);
                Some(slots)
            })
            .unwrap();
        let bob = archive
            .open(CHEST, [2; 16], 27, || Some(vec![None; 27]))
            .unwrap();
        assert!(archive.set_schedule(
            CHEST,
            crate::lifecycle::Schedule {
                refresh_at: Some(120),
                decay_at: Some(140),
            }
        ));
        let mut restored: Archive =
            fastnbt::from_bytes(&fastnbt::to_bytes(&archive).unwrap()).unwrap();
        assert!(restored.validate());
        let config = crate::lifecycle::Config::default();
        assert!(!restored.claim_due(CHEST, &config, 119));
        assert!(restored.claim_due(CHEST, &config, 120));
        assert!(restored.claim_due(CHEST, &config, 139));
        assert!(restored.claim_due(CHEST, &config, 140));
        assert!(!restored.claim_due("00000000000000000000000000000002", &config, 1000));
        let mut open_only = config.clone();
        open_only.refresh.perform_while_ticking = false;
        open_only.decay.perform_while_ticking = false;
        assert!(
            !restored.claim_due(CHEST, &open_only, 140),
            "open-only lifecycle deadlines do not invalidate live menus"
        );
        open_only.refresh.perform_while_ticking = true;
        assert!(restored.claim_due(CHEST, &open_only, 140));
        assert_eq!(
            restored.get(alice, [1; 16]).unwrap().slots()[0],
            Some(vec![1, 2, 3])
        );
        assert!(restored.get(bob, [2; 16]).unwrap().slots()[0].is_none());
        let old_id = alice.max(bob);
        assert_eq!(restored.refresh(CHEST), 2);
        assert!(restored.claim_due(CHEST, &config, 140));
        assert!(restored.set_schedule(CHEST, crate::lifecycle::Schedule::default()));
        assert!(!restored.claim_due(CHEST, &config, 140));
        assert!(!restored.bind_site(
            CHEST,
            &Site {
                position: [5, 65, -3],
                ..site.clone()
            }
        ));
        let new_id = restored
            .open(CHEST, [1; 16], 27, || Some(vec![None; 27]))
            .unwrap();
        assert!(new_id > old_id);
    }

    #[test]
    fn checked_replace_rejects_stale_slots_and_preserves_the_full_claim() {
        #[derive(Serialize)]
        struct Stack<'a> {
            id: &'a str,
            count: i32,
            components: BTreeMap<&'a str, &'a str>,
        }
        let stack = |display_name| {
            fastnbt::to_bytes(&Stack {
                id: "minecraft:diamond",
                count: 7,
                components: BTreeMap::from([("minecraft:custom_name", display_name)]),
            })
            .unwrap()
        };
        let source = stack("\"Original\"");
        let alternate = stack("\"Renamed\"");
        let moved = stack("\"Moved\"");
        let mut archive = Archive::default();
        let id = archive
            .open(CHEST, [1; 16], 27, || {
                let mut slots = vec![None; 27];
                slots[1] = Some(source.clone());
                Some(slots)
            })
            .unwrap();
        let record = archive.get_mut(id, [1; 16]).unwrap();
        let actual = record.slots();
        let mut proposed = vec![None; 27];
        proposed[2] = Some(moved.clone());
        let mut stale = actual.clone();
        stale[1] = Some(alternate);
        let original = fastnbt::to_bytes(&*record).unwrap();

        assert!(
            record
                .replace_if_matches(
                    stale.iter().map(Option::as_deref),
                    proposed.iter().map(Option::as_deref)
                )
                .is_none()
        );
        assert_eq!(fastnbt::to_bytes(&*record).unwrap(), original);
        let mut missing = actual.clone();
        missing[1] = None;
        assert!(
            record
                .replace_if_matches(
                    missing.iter().map(Option::as_deref),
                    proposed.iter().map(Option::as_deref)
                )
                .is_none()
        );
        assert!(
            record
                .replace_if_matches(
                    actual[..26].iter().map(Option::as_deref),
                    proposed.iter().map(Option::as_deref)
                )
                .is_none()
        );
        assert_eq!(fastnbt::to_bytes(&*record).unwrap(), original);

        let mut invalid = proposed.clone();
        invalid[0] = Some(source.clone());
        invalid[2] = Some(Vec::new());
        assert!(
            record
                .replace_if_matches(
                    actual.iter().map(Option::as_deref),
                    invalid.iter().map(Option::as_deref)
                )
                .is_none()
        );
        assert_eq!(fastnbt::to_bytes(&*record).unwrap(), original);
        invalid[2] = Some(vec![0; moddedmc_api::abi::MAX_STACK_BYTES + 1]);
        assert!(
            record
                .replace_if_matches(
                    actual.iter().map(Option::as_deref),
                    invalid.iter().map(Option::as_deref)
                )
                .is_none()
        );
        assert_eq!(fastnbt::to_bytes(&*record).unwrap(), original);
        assert!(
            record
                .replace_if_matches(
                    actual.iter().map(Option::as_deref),
                    proposed.iter().map(Option::as_deref)
                )
                .is_some()
        );
        assert_eq!(record.slots(), proposed);
        // A replay of the same pre-click image cannot overwrite the updated
        // record, even when it submits the same after-image again.
        assert!(
            record
                .replace_if_matches(
                    actual.iter().map(Option::as_deref),
                    proposed.iter().map(Option::as_deref)
                )
                .is_none()
        );
    }

    #[test]
    fn pre_slot_comparison_accepts_reordered_valid_storage_but_rejects_corruption() {
        let stack = |id: &str| {
            fastnbt::to_bytes(&HashMap::from([
                ("id", fastnbt::Value::String(id.into())),
                ("count", fastnbt::Value::Int(1)),
            ]))
            .unwrap()
        };
        let mut archive = Archive::default();
        let id = archive
            .open(CHEST, [1; 16], 27, || {
                let mut slots = vec![None; 27];
                slots[3] = Some(stack("minecraft:diamond"));
                slots[19] = Some(stack("minecraft:emerald"));
                Some(slots)
            })
            .unwrap();
        let record = archive.get_mut(id, [1; 16]).unwrap();
        let expected = record.slots();
        record.items.reverse();
        assert!(record.matches_slots(expected.iter().map(Option::as_deref)));
        let mut malformed = record.clone();
        malformed.items[0].stack = fastnbt::ByteArray::new(vec![1, 2]);
        let malformed_before = malformed.slots();
        assert!(matches!(
            malformed.check_slots(malformed_before.iter().map(Option::as_deref)),
            Err(PreimageMismatch::Stack {
                difference: StackDifference::MalformedNbt,
                ..
            })
        ));
        record.items.push(record.items[0].clone());
        assert!(!record.matches_slots(expected.iter().map(Option::as_deref)));
        let unmodified = fastnbt::to_bytes(&*record).unwrap();
        assert!(
            record
                .replace_if_matches(
                    expected.iter().map(Option::as_deref),
                    std::iter::repeat_n(None, 27)
                )
                .is_none()
        );
        assert_eq!(fastnbt::to_bytes(&*record).unwrap(), unmodified);
    }

    #[test]
    fn different_players_get_independent_claims_and_empty_stays_empty_after_reload() {
        let mut a = Archive::default();
        let first = a
            .open(CHEST, [1; 16], 27, || {
                let mut slots = vec![None; 27];
                slots[0] = Some(vec![1, 2]);
                Some(slots)
            })
            .unwrap();
        let second = a.open(CHEST, [2; 16], 27, || Some(vec![None; 27])).unwrap();
        assert_ne!(first, second);
        assert!(a.get(first, [2; 16]).is_none());
        a.get_mut(first, [1; 16])
            .unwrap()
            .replace(std::iter::repeat_n(None, 27))
            .unwrap();
        let bytes = fastnbt::to_bytes(&a).unwrap();
        let mut loaded: Archive = fastnbt::from_bytes(&bytes).unwrap();
        assert!(loaded.validate());
        assert_eq!(
            loaded.open(CHEST, [1; 16], 27, || panic!("must not regenerate")),
            Some(first)
        );
        assert!(
            loaded
                .get(first, [1; 16])
                .unwrap()
                .slots()
                .iter()
                .all(Option::is_none)
        );
    }

    #[test]
    fn malformed_archive_and_failed_replacement_are_rejected() {
        let mut a = Archive::default();
        let id = a.open(CHEST, [1; 16], 27, || Some(vec![None; 27])).unwrap();
        assert!(a.validate());
        let record = a.get_mut(id, [1; 16]).unwrap();
        assert!(
            record
                .replace(std::iter::repeat_n(Some(&[][..]), 27))
                .is_none()
        );
        assert!(record.slots().iter().all(Option::is_none));
        a.records.push(a.records[0].clone());
        assert!(!a.validate());
        a.records.pop();
        a.records[0].size = -1;
        assert!(!a.validate());
    }

    #[test]
    fn replacement_container_never_inherits_old_claim() {
        let mut a = Archive::default();
        let old = a.open(CHEST, [1; 16], 27, || Some(vec![None; 27])).unwrap();
        let new = a
            .open("00000000000000000000000000000002", [1; 16], 27, || {
                Some(vec![None; 27])
            })
            .unwrap();
        assert_ne!(old, new);
        assert!(a.validate());
    }

    #[test]
    fn failed_generation_and_reset_do_not_reuse_menu_ids() {
        let mut a = Archive::default();
        assert!(a.open(CHEST, [1; 16], 27, || None).is_none());
        assert!(a.records.is_empty());
        let first = a.open(CHEST, [1; 16], 27, || Some(vec![None; 27])).unwrap();
        let second = a.open(CHEST, [2; 16], 27, || Some(vec![None; 27])).unwrap();
        assert_eq!(a.clear_player([1; 16]), 1);
        assert!(a.get(first, [1; 16]).is_none());
        assert!(a.get(second, [2; 16]).is_some());
        assert_eq!(a.refresh(CHEST), 1);
        assert!(a.get(second, [2; 16]).is_none());
        let third = a.open(CHEST, [1; 16], 27, || Some(vec![None; 27])).unwrap();
        assert!(third > second);
        assert!(a.validate());
    }

    #[test]
    fn cloned_container_id_cannot_bind_to_another_site() {
        let mut a = Archive::default();
        let first = a.open(CHEST, [1; 16], 27, || Some(vec![None; 27])).unwrap();
        let site = Site {
            dimension: "minecraft:overworld".into(),
            position: [1, 2, 3],
        };
        a.get_mut(first, [1; 16]).unwrap().site = Some(site.clone());
        assert!(a.site_available(CHEST, &site));
        let other = Site {
            position: [1, 2, 4],
            ..site
        };
        assert!(!a.site_available(CHEST, &other));
        let second = a.open(CHEST, [2; 16], 27, || Some(vec![None; 27])).unwrap();
        a.get_mut(second, [2; 16]).unwrap().site = Some(other);
        assert!(!a.validate());
    }

    #[test]
    fn refresh_and_last_player_clear_keep_identity_bound() {
        let mut a = Archive::default();
        let site = Site {
            dimension: "minecraft:overworld".into(),
            position: [1, 2, 3],
        };
        let moved = Site {
            position: [1, 2, 4],
            ..site.clone()
        };
        let id = a.open(CHEST, [1; 16], 27, || Some(vec![None; 27])).unwrap();
        a.get_mut(id, [1; 16]).unwrap().site = Some(site.clone());
        assert_eq!(a.refresh(CHEST), 1);
        assert!(a.records.is_empty());
        assert!(!a.bind_site(CHEST, &moved));
        assert!(a.bind_site(CHEST, &site));
        let id2 = a.open(CHEST, [2; 16], 27, || Some(vec![None; 27])).unwrap();
        assert!(id2 > id);
        assert_eq!(a.clear_player([2; 16]), 1);
        let bytes = fastnbt::to_bytes(&a).unwrap();
        let loaded: Archive = fastnbt::from_bytes(&bytes).unwrap();
        assert!(loaded.validate());
        assert!(!loaded.site_available(CHEST, &moved));
        let partition = loaded.partition(|id| id == CHEST);
        assert!(partition.records.is_empty());
        assert!(!partition.site_available(CHEST, &moved));
    }

    #[test]
    fn persisted_refresh_is_atomic_with_claim_invalidation() {
        use crate::lifecycle::{Action, Config};
        let config =
            Config::parse("refresh_all=true\nrefresh_value=20\ndecay_all=true\ndecay_value=60")
                .unwrap();
        let mut archive = Archive::default();
        let site = Site {
            dimension: "minecraft:overworld".into(),
            position: [1, 2, 3],
        };
        assert!(archive.bind_site(CHEST, &site));
        assert_eq!(
            archive.advance_lifecycle(
                CHEST,
                &config,
                100,
                None,
                false,
                crate::lifecycle::StructureMatches::default()
            ),
            Some(Action::None)
        );
        let id = archive
            .open(CHEST, [1; 16], 27, || Some(vec![None; 27]))
            .unwrap();
        assert!(archive.mark_visual(CHEST, [1; 16], false));
        assert!(archive.get(id, [1; 16]).is_some());
        let mut restored: Archive =
            fastnbt::from_bytes(&fastnbt::to_bytes(&archive).unwrap()).unwrap();
        assert!(restored.validate());
        assert_eq!(
            restored.advance_lifecycle(
                CHEST,
                &config,
                120,
                None,
                true,
                crate::lifecycle::StructureMatches::default()
            ),
            Some(Action::Refresh)
        );
        assert!(restored.get(id, [1; 16]).is_none());
        assert_eq!(restored.schedule(CHEST).unwrap().decay_at, Some(160));
        assert_eq!(restored.schedule(CHEST).unwrap().refresh_at, None);
        assert_eq!(
            restored.advance_lifecycle(
                CHEST,
                &config,
                121,
                None,
                true,
                crate::lifecycle::StructureMatches::default()
            ),
            Some(Action::None)
        );
        assert_eq!(restored.schedule(CHEST).unwrap().refresh_at, None);
        assert_eq!(
            restored.advance_lifecycle(
                CHEST,
                &config,
                130,
                None,
                false,
                crate::lifecycle::StructureMatches::default()
            ),
            Some(Action::None)
        );
        assert_eq!(restored.schedule(CHEST).unwrap().refresh_at, Some(150));
        let next = restored
            .open(CHEST, [1; 16], 27, || Some(vec![None; 27]))
            .unwrap();
        assert!(next > id);
        assert_eq!(
            restored.advance_lifecycle(
                CHEST,
                &config,
                160,
                None,
                false,
                crate::lifecycle::StructureMatches::default()
            ),
            Some(Action::Decay)
        );
        assert!(restored.get(next, [1; 16]).is_some());
    }
}
