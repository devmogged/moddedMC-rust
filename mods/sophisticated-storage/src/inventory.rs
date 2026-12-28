use std::{collections::HashMap, ops::Range};

use fastnbt::Value;

use crate::{blocks::Storage, locking, upgrade_slots};

// Private second item page inside a saved Ender bank only. Physical block
// entities continue to use their ordinary, release-compatible byte slot IDs.
const BANK_TAIL: &str = "sophisticatedstorage:bank_tail_items";
// Deliberately not a legal NBT root type. Pre-wide packages treat Data as
// opaque while editing other banks, and cannot open this as a smaller chest.
const WIDE_BANK: &[u8] = b"SSW\x01";
pub(crate) fn bank_payload(bytes: &[u8]) -> (&[u8], bool) {
    bytes
        .strip_prefix(WIDE_BANK)
        .map_or((bytes, false), |inner| (inner, true))
}

pub(crate) type Compound = HashMap<String, Value>;

#[derive(Clone, Copy)]
enum AuxiliaryLayout {
    PlacedBarrel(usize),
    PlacedIronShulker,
    CarriedIronShulker,
}

#[derive(Clone)]
pub(crate) struct Inventory {
    entity: Compound,
    slots: Vec<Option<Compound>>,
    // Non-persistent authority belongs to the observed real placed holder,
    // or the exact physical Iron Shulker being stashed by its own callback.
    ordinary_auxiliary_slots: Option<AuxiliaryLayout>,
}

impl Inventory {
    pub(crate) fn read(bytes: &[u8], capacity: usize) -> Option<Self> {
        Self::from_entity(fastnbt::from_bytes(bytes).ok()?, capacity)
    }

    pub(crate) fn read_storage(bytes: &[u8], storage: &Storage) -> Option<Self> {
        Self::from_storage_entity(fastnbt::from_bytes(bytes).ok()?, storage)
    }

    fn from_storage_entity(mut entity: Compound, storage: &Storage) -> Option<Self> {
        if entity.contains_key(BANK_TAIL) {
            return None;
        }
        let capacity = upgrade_slots::inventory_count(storage, &entity);
        upgrade_slots::remember(storage, &mut entity);
        Self::from_entity(entity, capacity)
    }

    fn from_entity(mut entity: Compound, capacity: usize) -> Option<Self> {
        let slots = Self::read_slots(entity.remove("Items"), capacity)?;
        Some(Self {
            entity,
            slots,
            ordinary_auxiliary_slots: None,
        })
    }

    /// The caller must already hold the actual ordinary block image. Read
    /// the observed slot declaration before Inventory's legacy recovery ever
    /// expands it; the distinct carried stash path is below.
    pub(crate) fn admit_ordinary_auxiliary_layout(&mut self, storage: &Storage, observed: &[u8]) {
        self.ordinary_auxiliary_slots = fastnbt::from_bytes::<Compound>(observed)
            .ok()
            .and_then(|data| crate::compression::ordinary_auxiliary_slot_bound(storage, &data))
            .map(|bound| {
                if crate::compression::passive_shulker::is_holder(storage) {
                    AuxiliaryLayout::PlacedIronShulker
                } else {
                    AuxiliaryLayout::PlacedBarrel(bound)
                }
            });
    }

    /// Only quick_stash calls this after decoding the actual singleton shell
    /// and its inline portable body, never from a linked or reconstructed bank.
    pub(crate) fn admit_carried_iron_shulker_layout(
        &mut self,
        storage: &Storage,
        observed: &Compound,
    ) -> bool {
        if crate::compression::passive_shulker::paid_pair(storage, observed)
            && self.capacity() == crate::compression::passive_shulker::CARGO
        {
            self.ordinary_auxiliary_slots = Some(AuxiliaryLayout::CarriedIronShulker);
            true
        } else {
            false
        }
    }

    pub(crate) fn ordinary_auxiliary_slots(&self) -> Option<usize> {
        use crate::compression::passive_shulker;
        match self.ordinary_auxiliary_slots? {
            AuxiliaryLayout::PlacedBarrel(bound) => {
                (crate::compression::ordinary_auxiliary_data(&self.entity)
                    && crate::compression::paid_auxiliary_slots(&self.entity, bound)
                    && crate::stack_upgrades::read_slots(&self.entity, bound).is_some())
                .then_some(bound)
            }
            AuxiliaryLayout::PlacedIronShulker => (self.capacity() == passive_shulker::CARGO
                && passive_shulker::valid_data(&self.entity))
            .then_some(passive_shulker::UPGRADES),
            AuxiliaryLayout::CarriedIronShulker => (self.capacity() == passive_shulker::CARGO
                && passive_shulker::paid_pair_data(&self.entity))
            .then_some(passive_shulker::UPGRADES),
        }
    }

    pub(crate) fn ordinary_auxiliary_layout(&self) -> bool {
        self.ordinary_auxiliary_slots().is_some()
    }

    /// A wide bank is two bounded byte-indexed lists, not one physical cell
    /// with an oversized slot declaration. All logical indices remain stable.
    pub(crate) fn read_bank(bytes: &[u8], storage: &Storage) -> Option<Self> {
        let (inner, wide) = bank_payload(bytes);
        let mut entity: Compound = fastnbt::from_bytes(inner).ok()?;
        let half = upgrade_slots::MAX_INVENTORY;
        let total = match (wide, entity.get(upgrade_slots::INVENTORY_KEY)) {
            (true, Some(Value::Int(n))) if *n > half as i32 => usize::try_from(*n).ok()?,
            (true, _) | (false, Some(Value::Int(181..))) => return None,
            (false, _) => return Self::from_storage_entity(entity, storage),
        };
        if storage.family != crate::blocks::Family::Chest || total > 2 * half {
            return None;
        }
        let Value::List(tail) = entity.remove(BANK_TAIL)? else {
            return None;
        };
        let mut bank = Self::from_entity(entity, half)?;
        bank.slots
            .extend(Self::read_slots(Some(Value::List(tail)), total - half)?);
        Some(bank)
    }

    fn read_slots(raw: Option<Value>, capacity: usize) -> Option<Vec<Option<Compound>>> {
        let stacks = match raw {
            None => Vec::new(),
            Some(Value::List(items)) if items.len() <= capacity => items,
            _ => return None,
        };
        let mut slots = vec![None; capacity];
        for stack in stacks {
            let Value::Compound(mut stack) = stack else {
                return None;
            };
            let Value::Byte(slot) = stack.remove("Slot")? else {
                return None;
            };
            let slot = slots.get_mut(usize::from(slot.cast_unsigned()))?;
            normalize(&mut stack);
            if slot.replace(stack).is_some() {
                return None;
            }
        }
        Some(slots)
    }

    pub(crate) fn page_stacks(&self, range: Range<usize>) -> Option<Vec<Option<Vec<u8>>>> {
        self.slots
            .get(range)?
            .iter()
            .map(|slot| match slot {
                Some(stack) => fastnbt::to_bytes(stack).ok().map(Some),
                None => Some(None),
            })
            .collect()
    }

    pub(crate) fn matches_page<'a>(
        &self,
        range: Range<usize>,
        before: impl ExactSizeIterator<Item = Option<&'a [u8]>>,
    ) -> bool {
        self.slots.get(range).is_some_and(|slots| {
            before.len() == slots.len()
                && slots
                    .iter()
                    .zip(before)
                    .all(|(saved, before)| match (saved, before) {
                        (None, None) => true,
                        (Some(saved), Some(before)) => decode_stack(before)
                            .as_ref()
                            .is_some_and(|before| before == saved),
                        _ => false,
                    })
        })
    }

    pub(crate) fn replace_exact_page<'a>(
        &mut self,
        range: Range<usize>,
        expected: impl ExactSizeIterator<Item = Option<&'a [u8]>>,
        replacement: impl ExactSizeIterator<Item = Option<&'a [u8]>>,
    ) -> Option<()> {
        if !self.matches_page(range.clone(), expected) {
            return None;
        }
        self.replace_page(range, replacement)
    }
    pub(crate) fn replace_page<'a>(
        &mut self,
        range: Range<usize>,
        slots: impl ExactSizeIterator<Item = Option<&'a [u8]>>,
    ) -> Option<()> {
        if slots.len() != self.slots.get(range.clone())?.len() {
            return None;
        }
        // Validate the whole page before publishing slot or memory changes. A
        // late malformed stack or conflicting reservation must not apply a prefix.
        let mut replacement = Vec::with_capacity(slots.len());
        for (index, stack) in range.clone().zip(slots) {
            let stack = match stack {
                Some(raw) => {
                    let stack = decode_stack(raw)?;
                    if !crate::memory::allows(&self.entity, index, &stack)
                        || locking::reserved(&self.entity, index).is_some()
                            && !locking::matches_reserved(&self.entity, index, &stack)
                    {
                        return None;
                    }
                    Some(stack)
                }
                None => None,
            };
            replacement.push(stack);
        }
        for (index, stack) in range.clone().zip(&replacement) {
            if let Some(stack) = stack {
                locking::remember(&mut self.entity, index, stack);
            }
        }
        self.slots.get_mut(range)?.clone_from_slice(&replacement);
        Some(())
    }

    pub(crate) fn append(&mut self, other: Self) {
        // Pair formation never inherits ordinary-cell decode authority.
        self.ordinary_auxiliary_slots = None;
        crate::memory::append(&mut self.entity, &other.entity, self.slots.len());
        crate::memory::append_no_sort(&mut self.entity, &other.entity, self.slots.len());
        self.slots.extend(other.slots);
    }

    pub(crate) fn grow(&mut self, capacity: usize) {
        self.slots.resize_with(capacity, || None);
    }

    pub(crate) fn resize(&mut self, capacity: usize) -> bool {
        if self.slots.iter().skip(capacity).any(Option::is_some) {
            return false;
        }
        self.grow(capacity);
        true
    }

    pub(crate) fn capacity(&self) -> usize {
        self.slots.len()
    }

    pub(crate) fn encode_at(&mut self, id: &str, position: moddedmc_api::Pos) -> Option<Vec<u8>> {
        self.set_location(id, position);
        self.encode()
    }

    pub(crate) fn set_location(&mut self, id: &str, position: moddedmc_api::Pos) {
        self.entity
            .insert("id".into(), Value::String(id.to_owned()));
        self.entity.insert("x".into(), Value::Int(position.x));
        self.entity.insert("y".into(), Value::Int(position.y));
        self.entity.insert("z".into(), Value::Int(position.z));
    }

    pub(crate) fn take_tail(&mut self, other: &mut Self, start: usize) {
        self.slots = other.slots.split_off(start);
        crate::memory::take_tail(&mut self.entity, &mut other.entity, start);
        crate::memory::take_no_sort_tail(&mut self.entity, &mut other.entity, start);
    }

    pub(crate) fn encode(&mut self) -> Option<Vec<u8>> {
        self.entity
            .insert("Items".into(), Self::item_list(&self.slots)?);
        fastnbt::to_bytes(&self.entity).ok()
    }

    pub(crate) fn encode_bank(&mut self, storage: &Storage) -> Option<Vec<u8>> {
        let length = self.slots.len();
        let width = upgrade_slots::MAX_INVENTORY;
        if length <= width {
            self.entity.remove(BANK_TAIL);
            return self.encode();
        }
        if storage.family != crate::blocks::Family::Chest || length > width * 2 {
            return None;
        }
        let (head, tail) = self.slots.split_at(width);
        self.entity.insert("Items".into(), Self::item_list(head)?);
        self.entity.insert(BANK_TAIL.into(), Self::item_list(tail)?);
        upgrade_slots::save_inventory(storage, &mut self.entity, length);
        let mut wire = WIDE_BANK.to_vec();
        fastnbt::to_writer(&mut wire, &self.entity).ok()?;
        Some(wire)
    }

    fn item_list(slots: &[Option<Compound>]) -> Option<Value> {
        let mut items = Vec::new();
        for (index, stack) in slots.iter().enumerate() {
            if let Some(stack) = stack {
                let mut stack = stack.clone();
                stack.insert(
                    "Slot".into(),
                    Value::Byte(u8::try_from(index).ok()?.cast_signed()),
                );
                items.push(Value::Compound(stack));
            }
        }
        Some(Value::List(items))
    }

    /// Insert one legal stack, returning the last slot used if the whole stack fits.
    pub(crate) fn insert(&mut self, bytes: &[u8], limit: u32) -> Option<usize> {
        let (slot, remaining) = self.insert_with_void(bytes, limit, false)?;
        if remaining == 0 { slot } else { None }
    }

    /// Fill compatible stacks first. If an upgrade voids an otherwise eligible
    /// empty-slot insertion, return the last actually changed slot and no remainder.
    pub(crate) fn insert_with_void(
        &mut self,
        bytes: &[u8],
        limit: u32,
        void_empty: bool,
    ) -> Option<(Option<usize>, i32)> {
        self.insert_in_range(0..self.capacity(), bytes, limit, void_empty)
    }

    pub(crate) fn insert_ordinary_range(
        &mut self,
        range: Range<usize>,
        bytes: &[u8],
        limit: u32,
    ) -> Option<usize> {
        let (slot, remaining) = self.offer_ordinary_range(range, bytes, limit)?;
        (remaining == 0).then_some(slot).flatten()
    }

    pub(crate) fn offer_ordinary_range(
        &mut self,
        range: Range<usize>,
        bytes: &[u8],
        limit: u32,
    ) -> Option<(Option<usize>, i32)> {
        self.insert_in_range(range, bytes, limit, false)
    }

    fn insert_in_range(
        &mut self,
        range: std::ops::Range<usize>,
        bytes: &[u8],
        limit: u32,
        void_empty: bool,
    ) -> Option<(Option<usize>, i32)> {
        let start = range.start;
        let limit = i32::try_from(limit).ok()?;
        let mut offered = decode_stack(bytes)?;
        let Value::Int(mut remaining) = *offered.get("count")? else {
            return None;
        };
        if !(1..=limit).contains(&remaining) {
            return None;
        }
        let restricted = self.offer_restriction(&offered)?;
        let allowed =
            |index, offered: &Compound| offer_allows(&self.entity, index, offered, restricted);
        let slots = self.slots.get_mut(range)?;
        let mut last = None;
        for (index, stack) in slots.iter_mut().enumerate() {
            if !allowed(start + index, &offered) {
                continue;
            }
            let Some(stack) = stack else { continue };
            let Some(Value::Int(count)) = stack.get("count") else {
                continue;
            };
            let count = *count;
            if !(1..limit).contains(&count) {
                continue;
            }
            offered.insert("count".into(), Value::Int(count));
            if *stack != offered {
                continue;
            }
            let transfer = remaining.min(limit - count);
            stack.insert("count".into(), Value::Int(count + transfer));
            remaining -= transfer;
            last = Some(start + index);
            if remaining == 0 {
                return Some((last, 0));
            }
        }
        let Some(index) = offer_empty_slot(&self.entity, slots, start, &offered, restricted) else {
            return Some((last, remaining));
        };
        if void_empty {
            return Some((last, 0));
        }
        offered.insert("count".into(), Value::Int(remaining));
        slots[index] = Some(offered);
        Some((Some(start + index), 0))
    }

    fn offer_restriction(&self, offered: &Compound) -> Option<bool> {
        if !locking::is_locked(&self.entity) {
            return Some(false);
        }
        let id = crate::filters::item_id(offered)?;
        self.has_item(id)
            .then(|| locking::reserves_slots(&self.entity))
    }

    /// Upgrade processing can change the matching slot set during an offer.
    /// Visit the initial partial slots only once, rechecking each live slot,
    /// and select the empty destination only after all paid insert callbacks.
    pub(crate) fn insert_ordered(
        &mut self,
        bytes: &[u8],
        limit: u32,
        consume: impl Fn(&Self, &Compound, bool) -> bool,
        after_insert: impl Fn(&mut Self),
    ) -> Option<(Option<usize>, i32)> {
        let signed_limit = i32::try_from(limit).ok()?;
        let mut offered = decode_stack(bytes)?;
        let Value::Int(mut remaining) = *offered.get("count")? else {
            return None;
        };
        if !(1..=signed_limit).contains(&remaining) {
            return None;
        }
        let restricted = self.offer_restriction(&offered)?;
        let partial_count = |slot: &Option<Compound>, offered: &Compound| {
            matching_count(slot.as_ref()?, offered).filter(|&count| count < limit)
        };
        let partials: Vec<_> = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| partial_count(slot, &offered).map(|_| index))
            .collect();
        let mut last = None;
        for index in partials {
            let Some(count) = partial_count(&self.slots[index], &offered) else {
                continue;
            };
            if !offer_allows(&self.entity, index, &offered, restricted) {
                continue;
            }
            if consume(self, &offered, false) {
                return Some((last, 0));
            }
            let count = i32::try_from(count).ok()?;
            let moved = remaining.min(signed_limit - count);
            self.slots[index]
                .as_mut()?
                .insert("count".into(), Value::Int(count + moved));
            remaining -= moved;
            last = Some(index);
            after_insert(self);
            if remaining == 0 {
                return Some((last, 0));
            }
        }
        let Some(index) = offer_empty_slot(&self.entity, &self.slots, 0, &offered, restricted)
        else {
            return Some((last, remaining));
        };
        if consume(self, &offered, true) {
            return Some((last, 0));
        }
        offered.insert("count".into(), Value::Int(remaining));
        self.slots[index] = Some(offered);
        after_insert(self);
        Some((Some(index), 0))
    }

    /// A finite resource-handler offer, unlike a GUI result slot, may span
    /// several physical slots. This is only used on a private transaction
    /// image after the caller excludes inventory-processing upgrades.
    pub(crate) fn offer_ranked_peer(
        &mut self,
        bytes: &[u8],
        limit: u32,
        external: bool,
    ) -> Option<u32> {
        let mut offered = decode_stack(bytes)?;
        let Value::Int(total) = *offered.get("count")? else {
            return None;
        };
        if total <= 0 || !(1..=i32::MAX as u32).contains(&limit) {
            return None;
        }
        let id = crate::filters::item_id(&offered)?;
        // Ordinary Storage locks filter the external handler by actual
        // item type or Memory. Its own upgrade-processing handler still
        // accesses the ordinary inventory directly.
        if external
            && locking::is_locked(&self.entity)
            && !self.has_item(id)
            && !crate::memory::matches_contents(&self.entity, &offered)
        {
            return Some(0);
        }
        #[derive(Clone, Copy)]
        enum Rank {
            Partial,
            ItemMemory,
            ExactMemory,
            Empty,
        }
        let mut remaining = total;
        for rank in [
            Rank::Partial,
            Rank::ItemMemory,
            Rank::ExactMemory,
            Rank::Empty,
        ] {
            for index in 0..self.capacity() {
                if !offer_allows(&self.entity, index, &offered, false) {
                    continue;
                }
                let eligible = match rank {
                    Rank::Partial => self.slots[index]
                        .as_ref()
                        .and_then(|stack| matching_count(stack, &offered))
                        .is_some_and(|count| count < limit),
                    Rank::ItemMemory => crate::memory::route_slot(self, index, &offered, false),
                    Rank::ExactMemory => crate::memory::route_slot(self, index, &offered, true),
                    Rank::Empty => {
                        self.empty_slot(index) && !crate::memory::reserved(&self.entity, index)
                    }
                };
                if !eligible {
                    continue;
                }
                offered.insert("count".into(), Value::Int(remaining));
                remaining =
                    self.insert_slot(index, &fastnbt::to_bytes(&offered).ok()?, limit, false)?;
                if remaining == 0 {
                    return Some(total.cast_unsigned());
                }
            }
        }
        Some((total - remaining).cast_unsigned())
    }

    pub(crate) fn clear_slot(&mut self, slot: usize) -> bool {
        self.slots.get_mut(slot).and_then(Option::take).is_some()
    }

    pub(crate) fn take_one(&mut self, index: usize, expected: Option<&[u8]>) -> Option<Vec<u8>> {
        self.take(index, 1, expected)
    }

    pub(crate) fn take(
        &mut self,
        index: usize,
        amount: u32,
        expected: Option<&[u8]>,
    ) -> Option<Vec<u8>> {
        let slot = self.slots.get_mut(index)?;
        let mut stack = slot.clone()?;
        let Some(Value::Int(count)) = stack.get("count") else {
            return None;
        };
        let count = *count;
        let amount = i32::try_from(amount).ok()?.min(count);
        if amount < 1 {
            return None;
        }
        stack.insert("count".into(), Value::Int(amount));
        let item = fastnbt::to_bytes(&stack).ok()?;
        if let Some(expected) = expected {
            if decode_stack(expected)? != stack {
                return None;
            }
            *slot = if count == amount {
                None
            } else {
                stack.insert("count".into(), Value::Int(count - amount));
                Some(stack)
            };
        }
        Some(item)
    }

    pub(crate) fn insert_slot(
        &mut self,
        index: usize,
        bytes: &[u8],
        limit: u32,
        existing_only: bool,
    ) -> Option<i32> {
        let slot = self.slots.get_mut(index)?;
        let mut item = decode_stack(bytes)?;
        let Value::Int(count) = *item.get("count")? else {
            return None;
        };
        crate::filters::item_id(&item)?;
        if !crate::memory::allows(&self.entity, index, &item) {
            return None;
        }
        let reserved = locking::reserved(&self.entity, index);
        if reserved.is_some() && !locking::matches_reserved(&self.entity, index, &item) {
            return None;
        }
        let limit = i32::try_from(limit).ok()?;
        let occupied = if let Some(stored) = slot {
            let Value::Int(occupied) = *stored.get("count")? else {
                return None;
            };
            item.insert("count".into(), Value::Int(occupied));
            if *stored != item {
                return None;
            }
            occupied
        } else if existing_only && reserved.is_none() {
            return None;
        } else {
            0
        };
        if count < 1 || !(0..limit).contains(&occupied) {
            return None;
        }
        let moved = count.min(limit - occupied);
        item.insert("count".into(), Value::Int(occupied + moved));
        locking::remember(&mut self.entity, index, &item);
        *slot = Some(item);
        Some(count - moved)
    }

    pub(crate) fn sort<K: Ord>(
        &mut self,
        evaluate: impl Fn(&str, &[u8], u64) -> Option<(K, u32)>,
    ) -> Option<()> {
        struct Group {
            id: String,
            template: Compound,
            total: u64,
        }

        let no_sort: std::collections::BTreeSet<_> =
            crate::memory::no_sort_slots(&self.entity).collect();
        let sortable = |index| {
            locking::reserved(&self.entity, index).is_none()
                && !crate::memory::reserved(&self.entity, index)
                && !no_sort.contains(&index)
        };
        let mut groups: Vec<Group> = Vec::new();
        for (index, saved) in self.slots.iter().enumerate() {
            let Some(stack) = saved.as_ref().filter(|_| sortable(index)) else {
                continue;
            };
            let Value::Int(count) = *stack.get("count")? else {
                return None;
            };
            let count = u64::try_from(count).ok().filter(|&count| count > 0)?;
            let mut template = stack.clone();
            template.insert("count".into(), Value::Int(1));
            if let Some(group) = groups.iter_mut().find(|group| group.template == template) {
                group.total += count;
            } else {
                let Value::String(id) = stack.get("id")? else {
                    return None;
                };
                groups.push(Group {
                    id: id.clone(),
                    template,
                    total: count,
                });
            }
        }
        let mut sorted = groups
            .into_iter()
            .map(|group| {
                let bytes = fastnbt::to_bytes(&group.template).ok()?;
                let (key, limit) = evaluate(&group.id, &bytes, group.total)?;
                Some((key, u64::from(limit).min(i32::MAX as u64), group))
            })
            .collect::<Option<Vec<_>>>()?;
        sorted.sort_by(|a, b| a.0.cmp(&b.0));

        // Empty remembered slots may accept actual matching stock before
        // ordinary packing. Keep occupied memory, locks and no-sort intact.
        let empty_memory: Vec<_> = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| {
                (slot.is_none()
                    && locking::reserved(&self.entity, index).is_none()
                    && !no_sort.contains(&index)
                    && crate::memory::reserved(&self.entity, index))
                .then_some(index)
            })
            .collect();
        let mut refills = vec![None; empty_memory.len()];
        for (_, limit, group) in &mut sorted {
            if *limit == 0 {
                return None;
            }
            for (&index, planned) in empty_memory.iter().zip(&mut refills) {
                if group.total == 0 {
                    break;
                }
                if planned.is_some()
                    || !crate::memory::allows(&self.entity, index, &group.template)
                {
                    continue;
                }
                let count = group.total.min(*limit);
                let mut stack = group.template.clone();
                stack.insert("count".into(), Value::Int(count as i32));
                *planned = Some(stack);
                group.total -= count;
            }
        }

        let available = (0..self.slots.len())
            .filter(|&index| sortable(index))
            .count();
        let mut ordered = Vec::with_capacity(available);
        for (
            _,
            limit,
            Group {
                template,
                mut total,
                ..
            },
        ) in sorted
        {
            if limit == 0 || total.div_ceil(limit) > (available - ordered.len()) as u64 {
                return None;
            }
            while total > 0 {
                let count = total.min(limit);
                let mut stack = template.clone();
                stack.insert("count".into(), Value::Int(count as i32));
                ordered.push(stack);
                total -= count;
            }
        }
        let mut ordered = ordered.into_iter();
        for (index, slot) in self.slots.iter_mut().enumerate() {
            if sortable(index) {
                *slot = ordered.next();
            }
        }
        // Both plans are complete and capacity-checked before either is
        // installed. Unsatisfied or invalid remembered slots stay empty.
        for (index, stack) in empty_memory.into_iter().zip(refills) {
            if let Some(stack) = stack {
                self.slots[index] = Some(stack);
            }
        }
        Some(())
    }

    pub(crate) fn count_matching(&self, template: &Compound) -> u64 {
        self.slots
            .iter()
            .flatten()
            .filter_map(|stored| matching_count(stored, template))
            .map(u64::from)
            .sum()
    }

    pub(crate) fn debit_matching(&mut self, template: &Compound, mut amount: u64) -> bool {
        for slot in &mut self.slots {
            let Some(stored) = slot.as_mut() else {
                continue;
            };
            let Some(count) = matching_count(stored, template) else {
                continue;
            };
            let taken = amount.min(u64::from(count)) as u32;
            if taken == count {
                *slot = None;
            } else {
                stored.insert("count".into(), Value::Int((count - taken) as i32));
            }
            amount -= u64::from(taken);
            if amount == 0 {
                return true;
            }
        }
        false
    }

    pub(crate) fn any_stack(&self, matcher: impl FnMut(&Compound) -> bool) -> bool {
        self.slots.iter().flatten().any(matcher)
    }

    pub(crate) fn contains_full(&self, template: &Compound, limit: u32) -> bool {
        self.contains_full_in(template, limit, |_| true)
    }

    pub(crate) fn contains_full_in(
        &self,
        template: &Compound,
        limit: u32,
        physical: impl Fn(usize) -> bool,
    ) -> bool {
        self.slots.iter().enumerate().any(|(index, slot)| {
            physical(index)
                && slot.as_ref().is_some_and(|stored| {
                    matching_count(stored, template).is_some_and(|count| count >= limit)
                })
        })
    }

    pub(crate) fn stack_matches(&self, index: usize, template: &Compound) -> bool {
        self.slots
            .get(index)
            .and_then(Option::as_ref)
            .is_some_and(|stack| matching_count(stack, template).is_some())
    }

    pub(crate) fn empty_slot(&self, index: usize) -> bool {
        self.slots.get(index).is_some_and(Option::is_none)
    }

    pub(crate) fn has_space(&self, template: &Compound, limit: u32) -> bool {
        let Some(id) = crate::filters::item_id(template) else {
            return false;
        };
        let allowed = !locking::is_locked(&self.entity) || self.has_item(id);
        allowed
            && self.slots.iter().enumerate().any(|(index, slot)| {
                crate::memory::allows(&self.entity, index, template)
                    && match slot {
                        Some(stack) => {
                            matching_count(stack, template).is_some_and(|count| count < limit)
                        }
                        None => {
                            !locking::reserves_slots(&self.entity)
                                || locking::matches_reserved(&self.entity, index, template)
                        }
                    }
            })
    }

    pub(crate) fn has_stack(&self, bytes: &[u8]) -> bool {
        let Some(mut offered) = decode_stack(bytes) else {
            return false;
        };
        self.slots.iter().flatten().any(|stored| {
            if let Some(count) = stored.get("count") {
                offered.insert("count".into(), count.clone());
            }
            *stored == offered
        })
    }

    pub(crate) fn has_item(&self, id: &str) -> bool {
        locking::reserves_item(&self.entity, id)
            || self
                .slots
                .iter()
                .flatten()
                .any(|stack| matches!(stack.get("id"), Some(Value::String(saved)) if saved == id))
    }

    pub(crate) fn occupied(&self) -> impl Iterator<Item = u32> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| slot.as_ref().map(|_| index as u32))
    }

    pub(crate) fn batches(&self) -> impl Iterator<Item = (u32, Vec<u8>)> {
        self.slots.iter().flatten().filter_map(item_batch)
    }

    pub(crate) fn preview(&self, slot: usize) -> Option<(u32, Vec<u8>)> {
        item_batch(self.slots.get(slot)?.as_ref()?)
    }

    pub(crate) fn entity_data(&self) -> &Compound {
        &self.entity
    }

    pub(crate) fn entity_data_mut(&mut self) -> &mut Compound {
        &mut self.entity
    }
}

fn offer_allows(data: &Compound, index: usize, offered: &Compound, restricted: bool) -> bool {
    crate::memory::allows(data, index, offered)
        && (!restricted || locking::matches_reserved(data, index, offered))
}

fn offer_empty_slot(
    data: &Compound,
    slots: &[Option<Compound>],
    start: usize,
    offered: &Compound,
    restricted: bool,
) -> Option<usize> {
    let eligible = |index: usize, slot: &Option<Compound>| {
        slot.is_none() && offer_allows(data, start + index, offered, restricted)
    };
    crate::memory::configured(data)
        .then(|| {
            slots.iter().enumerate().position(|(index, slot)| {
                eligible(index, slot) && crate::memory::reserved(data, start + index)
            })
        })
        .flatten()
        .or_else(|| {
            slots
                .iter()
                .enumerate()
                .position(|(index, slot)| eligible(index, slot))
        })
}

pub(crate) fn matching_count(stored: &Compound, template: &Compound) -> Option<u32> {
    let Value::Int(count) = *stored.get("count")? else {
        return None;
    };
    (count > 0
        && stored.len() == template.len()
        && stored
            .iter()
            .all(|(key, value)| key == "count" || template.get(key) == Some(value)))
    .then_some(count.cast_unsigned())
}

fn item_batch(stack: &Compound) -> Option<(u32, Vec<u8>)> {
    let Value::Int(count) = *stack.get("count")? else {
        return None;
    };
    let count = u32::try_from(count).ok().filter(|count| *count > 0)?;
    let mut template = stack.clone();
    template.insert("count".into(), Value::Int(1));
    Some((count, fastnbt::to_bytes(&template).ok()?))
}

pub(crate) fn stack_limit(base_limit: u32, template: &[u8], native: u32) -> u32 {
    if base_limit == 64 || native == 0 {
        return native;
    }
    let unstackable = fastnbt::from_bytes::<Compound>(template).ok().is_some_and(|item| {
        matches!(item.get("id"), Some(Value::String(id)) if crate::stack_upgrades::excluded(id))
    });
    if unstackable {
        native
    } else {
        (u64::from(native) * u64::from(base_limit) / 64).clamp(1, i32::MAX as u64) as u32
    }
}

pub(crate) fn decode_stack(bytes: &[u8]) -> Option<Compound> {
    let mut stack = fastnbt::from_bytes(bytes).ok()?;
    normalize(&mut stack);
    Some(stack)
}

pub(crate) fn normalize(stack: &mut Compound) {
    // The host may save a default stack with an explicit empty component patch.
    if matches!(stack.get("components"), Some(Value::Compound(components)) if components.is_empty())
    {
        stack.remove("components");
    }
    if !stack.contains_key("count") {
        stack.insert("count".into(), Value::Int(1));
    }
    // The bundle codec writes each contained stack through the same host
    // encoder. Only descend through item components, never custom data.
    if let Some(Value::Compound(components)) = stack.get_mut("components")
        && let Some(Value::List(items)) = components.get_mut("minecraft:bundle_contents")
    {
        for item in items {
            if let Value::Compound(nested) = item {
                normalize(nested);
            }
        }
    }
}

pub(crate) fn signal(fill: f64, slots: usize) -> u8 {
    // The source normalizes by the internal slot limit and each item's native stack size.
    if fill > 0.0 {
        (fill / slots as f64 * 14.0).floor().clamp(0.0, 14.0) as u8 + 1
    } else {
        0
    }
}

#[cfg(test)]
mod atomic_pages {
    use super::*;

    #[test]
    fn wide_linked_bank_preserves_last_slots_and_rejects_truncated_pages() {
        let chest = crate::blocks::STORAGE
            .iter()
            .find(|s| s.id == "sophisticatedstorage:netherite_chest")
            .unwrap();
        let cap = 2 * upgrade_slots::MAX_INVENTORY;
        let mut inv = Inventory::from_entity(Compound::new(), cap).unwrap();
        for slot in [0, 179, 180, 255, 256, 263, cap - 1] {
            inv.slots[slot] = Some(Compound::from([
                ("id".into(), Value::String("minecraft:emerald".into())),
                ("count".into(), Value::Int(1)),
                (
                    "components".into(),
                    fastnbt::nbt!({"minecraft:custom_data":{"sourceSlot":slot as i32}}),
                ),
            ]));
        }
        let raw = inv.encode_bank(chest).unwrap();
        let decoded = Inventory::read_bank(&raw, chest).unwrap();
        assert_eq!(decoded.slots, inv.slots);
        assert!(Inventory::read_storage(&raw, chest).is_none());
        assert!(fastnbt::from_bytes::<Compound>(&raw).is_err());
        let (inner, wide) = bank_payload(&raw);
        assert!(wide);
        assert!(Inventory::read_bank(inner, chest).is_none());
        let mut data: Compound = fastnbt::from_bytes(inner).unwrap();
        let wire = |data: &Compound| {
            let mut out = WIDE_BANK.to_vec();
            fastnbt::to_writer(&mut out, data).unwrap();
            out
        };
        data.remove(BANK_TAIL);
        assert!(Inventory::read_bank(&wire(&data), chest).is_none());
        data.insert(
            BANK_TAIL.into(),
            Value::List(vec![
                fastnbt::nbt!({"Slot":-1i8,"id":"minecraft:iron_ingot"}),
            ]),
        );
        assert!(Inventory::read_bank(&wire(&data), chest).is_none());
        data.insert(BANK_TAIL.into(), Value::List(vec![]));
        data.insert(
            upgrade_slots::INVENTORY_KEY.into(),
            Value::Int(cap as i32 + 1),
        );
        assert!(Inventory::read_bank(&wire(&data), chest).is_none());
    }

    #[test]
    fn sort_refills_only_empty_matching_memory_from_actual_stock() {
        let item = |id: &str, count| {
            Compound::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(count)),
            ])
        };
        let cobble = |count| item("minecraft:cobblestone", count);
        let diamond = |count, marker| {
            let mut stack = item("minecraft:diamond", count);
            stack.insert(
                "components".into(),
                fastnbt::nbt!({"minecraft:custom_data":{"Mark":marker}}),
            );
            stack
        };
        let data = Compound::from([
            (
                "sophisticatedstorage:memorySlots".into(),
                Value::Compound(Compound::from([
                    ("0".into(), Value::String("minecraft:cobblestone".into())),
                    ("1".into(), Value::Compound(diamond(1, 7))),
                    ("2".into(), Value::Compound(diamond(1, 8))),
                    ("3".into(), Value::Int(99)),
                    ("4".into(), Value::String("minecraft:cobblestone".into())),
                    ("5".into(), Value::String("minecraft:cobblestone".into())),
                    ("6".into(), Value::String("minecraft:cobblestone".into())),
                    ("7".into(), Value::String("minecraft:cobblestone".into())),
                    ("13".into(), Value::String("minecraft:redstone".into())),
                    ("99".into(), Value::String("minecraft:cobblestone".into())),
                ])),
            ),
            (
                "sophisticatedstorage:noSortSlots".into(),
                Value::IntArray(fastnbt::IntArray::new(vec![4])),
            ),
            ("locked".into(), Value::Byte(1)),
            (
                "lockedSlots".into(),
                fastnbt::nbt!({"5":"minecraft:cobblestone"}),
            ),
        ]);
        let mut inv = Inventory::from_entity(data, 14).unwrap();
        let iron = item("minecraft:iron_ingot", 5);
        let gold = item("minecraft:gold_ingot", 1);
        inv.slots[6] = Some(iron.clone());
        inv.slots[7] = Some(cobble(2));
        inv.slots[8] = Some(cobble(60));
        inv.slots[9] = Some(diamond(3, 8));
        inv.slots[10] = Some(diamond(4, 7));
        inv.slots[11] = Some(cobble(20));
        inv.slots[12] = Some(gold.clone());
        let before = inv.entity.clone();
        inv.sort(|id, _, _| Some((id.to_owned(), 64))).unwrap();
        assert_eq!(
            inv.slots,
            vec![
                Some(cobble(64)),
                Some(diamond(4, 7)),
                Some(diamond(3, 8)),
                None,
                None,
                None,
                Some(iron),
                Some(cobble(2)),
                Some(cobble(16)),
                Some(gold),
                None,
                None,
                None,
                None,
            ]
        );
        assert_eq!(inv.entity, before);
    }

    #[test]
    fn impossible_ordinary_sort_does_not_install_planned_memory_refills() {
        let item = |id: &str, count| {
            Compound::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(count)),
            ])
        };
        let data = Compound::from([
            (
                "sophisticatedstorage:memorySlots".into(),
                fastnbt::nbt!({"2":"minecraft:cobblestone"}),
            ),
            (
                "sophisticatedstorage:noSortSlots".into(),
                Value::IntArray(fastnbt::IntArray::new(vec![3])),
            ),
        ]);
        let mut inv = Inventory::from_entity(data, 4).unwrap();
        // Existing wide stacks can require repacking under a lower current
        // limit. A matching refill alone cannot make the whole plan fit.
        inv.slots[0] = Some(item("minecraft:cobblestone", 65));
        inv.slots[1] = Some(item("minecraft:diamond", 65));
        inv.slots[3] = Some(item("minecraft:stick", 1));
        let before = inv.clone();
        assert!(inv.sort(|id, _, _| Some((id.to_owned(), 64))).is_none());
        assert_eq!(inv.slots, before.slots);
        assert_eq!(inv.entity, before.entity);
        assert!(inv.sort(|id, _, _| Some((id.to_owned(), 0))).is_none());
        assert_eq!(inv.slots, before.slots);
        assert_eq!(inv.entity, before.entity);
    }

    #[test]
    fn ordered_offer_rechecks_partial_slots_after_each_real_insert() -> Result<(), &'static str> {
        let item = |count| {
            Compound::from([
                ("id".into(), Value::String("minecraft:honeycomb".into())),
                ("count".into(), Value::Int(count)),
            ])
        };
        let template = item(9);
        let bytes = fastnbt::to_bytes(&template).map_err(|_| "encode offer")?;
        let mut inventory = Inventory::from_entity(Compound::new(), 3).ok_or("inventory")?;
        inventory.slots[0] = Some(item(60));
        inventory.slots[1] = Some(item(63));
        let observed = std::cell::RefCell::new(Vec::new());
        let result = inventory.insert_ordered(
            &bytes,
            64,
            |inventory, offered, empty| empty && inventory.count_matching(offered) != 0,
            |inventory| {
                let mut observed = observed.borrow_mut();
                observed.push(inventory.count_matching(&template));
                if observed.len() == 1 {
                    // A processing callback may remove the next old partial slot.
                    inventory.clear_slot(0);
                    inventory.clear_slot(1);
                }
            },
        );
        assert_eq!(result, Some((Some(0), 0)));
        assert_eq!(observed.into_inner(), vec![127, 5]);
        assert_eq!(inventory.slots, vec![Some(item(5)), None, None]);
        Ok(())
    }

    #[test]
    fn peer_offer_prefers_paid_partials_then_item_and_exact_memory() -> Result<(), &'static str> {
        let item = |count, mark| -> Compound {
            Compound::from([
                ("id".into(), Value::String("minecraft:gold_ingot".into())),
                ("count".into(), Value::Int(count)),
                (
                    "components".into(),
                    fastnbt::nbt!({"minecraft:custom_data":{"Mark":mark}}),
                ),
            ])
        };
        let encode = |count, mark| fastnbt::to_bytes(&item(count, mark)).map_err(|_| "offer");
        let data: Compound = fastnbt::from_bytes(
            &fastnbt::to_bytes(&fastnbt::nbt!({
                "sophisticatedstorage:memorySlots":{
                    "1":{"id":"minecraft:gold_ingot", "count":1,
                         "components":{"minecraft:custom_data":{"Mark":1}}},
                    "2":"minecraft:gold_ingot"
                }
            }))
            .map_err(|_| "memory bytes")?,
        )
        .map_err(|_| "memory")?;
        let mut inv = Inventory::from_entity(data, 4).ok_or("inventory")?;
        inv.slots[0] = Some(item(1, 1));
        assert_eq!(inv.offer_ranked_peer(&encode(3, 1)?, 2, true), Some(3));
        assert_eq!(
            inv.slots,
            vec![Some(item(2, 1)), None, Some(item(2, 1)), None]
        );
        assert_eq!(inv.offer_ranked_peer(&encode(3, 1)?, 2, true), Some(3));
        assert_eq!(
            inv.slots,
            vec![
                Some(item(2, 1)),
                Some(item(2, 1)),
                Some(item(2, 1)),
                Some(item(1, 1))
            ]
        );
        assert_eq!(inv.offer_ranked_peer(&encode(5, 2)?, 2, true), Some(0));
        Ok(())
    }

    #[test]
    fn peer_offer_respects_real_lock_and_can_span_general_capacity() -> Result<(), &'static str> {
        let item = |count, mark| -> Compound {
            Compound::from([
                ("id".into(), Value::String("minecraft:gold_ingot".into())),
                ("count".into(), Value::Int(count)),
                (
                    "components".into(),
                    fastnbt::nbt!({"minecraft:custom_data":{"Mark":mark}}),
                ),
            ])
        };
        let sample = item(1, 7);
        let data = Compound::from([
            ("locked".into(), Value::Byte(1)),
            (
                "sophisticatedstorage:memorySlots".into(),
                Value::Compound(Compound::from([("1".into(), Value::Compound(sample))])),
            ),
        ]);
        let encode = |count, mark| fastnbt::to_bytes(&item(count, mark)).map_err(|_| "offer");
        let mut inv = Inventory::from_entity(data, 3).ok_or("inventory")?;
        // Without any actual matching item or matching Memory, the external
        // lock refuses even if free physical slots exist.
        assert_eq!(inv.offer_ranked_peer(&encode(5, 8)?, 2, true), Some(0));
        // Matching exact Memory comes first, then the ordinary locked
        // handler can fill other free slots of this admitted resource.
        assert_eq!(inv.offer_ranked_peer(&encode(5, 7)?, 2, true), Some(5));
        assert_eq!(
            inv.slots,
            vec![Some(item(2, 7)), Some(item(2, 7)), Some(item(1, 7))]
        );
        let mut inner =
            Inventory::from_entity(Compound::from([("locked".into(), Value::Byte(1))]), 2)
                .ok_or("inner")?;
        assert_eq!(inner.offer_ranked_peer(&encode(1, 8)?, 2, true), Some(0));
        assert_eq!(inner.offer_ranked_peer(&encode(1, 8)?, 2, false), Some(1));
        let mut ordinary = Inventory::from_entity(Compound::new(), 3).ok_or("ordinary")?;
        assert_eq!(ordinary.offer_ranked_peer(&encode(7, 7)?, 2, true), Some(6));
        assert_eq!(ordinary.slots, vec![Some(item(2, 7)); 3]);
        Ok(())
    }

    #[test]
    fn invalid_late_stack_does_not_publish_a_valid_prefix() {
        let mut inv = Inventory::from_entity(Compound::new(), 3).unwrap();
        let valid = fastnbt::to_bytes(&Compound::from([
            ("id".into(), Value::String("minecraft:iron_ingot".into())),
            ("count".into(), Value::Int(1)),
        ]))
        .unwrap();
        let before = inv.slots.clone();
        let before_tags = inv.entity.clone();
        assert!(
            inv.replace_page(
                0..2,
                [Some(valid.as_slice()), Some(b"broken".as_slice())].into_iter()
            )
            .is_none()
        );
        assert_eq!(inv.slots, before);
        assert_eq!(inv.entity, before_tags);
        assert!(
            inv.replace_page(0..2, [Some(valid.as_slice()), None].into_iter())
                .is_some()
        );
        assert_eq!(inv.preview(0).unwrap().0, 1);
        assert!(inv.preview(1).is_none());
    }
}
