use std::{collections::HashMap, ops::Range};

use fastnbt::Value;

use crate::{blocks::Storage, locking, upgrade_slots};

pub(crate) type Compound = HashMap<String, Value>;

#[derive(Clone)]
pub(crate) struct Inventory {
    entity: Compound,
    slots: Vec<Option<Compound>>,
}

impl Inventory {
    pub(crate) fn read(bytes: &[u8], capacity: usize) -> Option<Self> {
        Self::from_entity(fastnbt::from_bytes(bytes).ok()?, capacity)
    }

    pub(crate) fn read_storage(bytes: &[u8], storage: &Storage) -> Option<Self> {
        let mut entity: Compound = fastnbt::from_bytes(bytes).ok()?;
        let capacity = upgrade_slots::inventory_count(storage, &entity);
        upgrade_slots::remember(storage, &mut entity);
        Self::from_entity(entity, capacity)
    }

    fn from_entity(mut entity: Compound, capacity: usize) -> Option<Self> {
        let stacks = match entity.remove("Items") {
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
        Some(Self { entity, slots })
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

    pub(crate) fn replace_page<'a>(
        &mut self,
        range: Range<usize>,
        slots: impl ExactSizeIterator<Item = Option<&'a [u8]>>,
    ) -> Option<()> {
        let first = range.start;
        let page = self.slots.get_mut(range)?;
        if slots.len() != page.len() {
            return None;
        }
        for (offset, (slot, stack)) in page.iter_mut().zip(slots).enumerate() {
            *slot = match stack {
                Some(stack) => {
                    let stack = decode_stack(stack)?;
                    let index = first + offset;
                    if let Some(reserved) = locking::reserved(&self.entity, index)
                        && !matches!(stack.get("id"), Some(Value::String(id)) if id == reserved)
                    {
                        return None;
                    }
                    locking::remember(&mut self.entity, index, &stack);
                    Some(stack)
                }
                None => None,
            };
        }
        Some(())
    }

    pub(crate) fn append(&mut self, other: Self) {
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
        self.entity
            .insert("id".into(), Value::String(id.to_owned()));
        self.entity.insert("x".into(), Value::Int(position.x));
        self.entity.insert("y".into(), Value::Int(position.y));
        self.entity.insert("z".into(), Value::Int(position.z));
        self.encode()
    }

    pub(crate) fn take_tail(&mut self, other: &mut Self, start: usize) {
        self.slots = other.slots.split_off(start);
    }

    pub(crate) fn encode(&mut self) -> Option<Vec<u8>> {
        let mut items = Vec::new();
        for (index, stack) in self.slots.iter().enumerate() {
            if let Some(stack) = stack {
                let mut stack = stack.clone();
                stack.insert(
                    "Slot".into(),
                    Value::Byte(u8::try_from(index).ok()?.cast_signed()),
                );
                items.push(Value::Compound(stack));
            }
        }
        self.entity.insert("Items".into(), Value::List(items));
        fastnbt::to_bytes(&self.entity).ok()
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
        let limit = i32::try_from(limit).ok()?;
        let mut offered = decode_stack(bytes)?;
        let Value::Int(mut remaining) = *offered.get("count")? else {
            return None;
        };
        if !(1..=limit).contains(&remaining) {
            return None;
        }
        let restricted = if locking::is_locked(&self.entity) {
            let Value::String(id) = offered.get("id")? else {
                return None;
            };
            if !self.has_item(id) {
                return None;
            }
            locking::reserves_slots(&self.entity).then(|| id.clone())
        } else {
            None
        };
        let allowed = |index| {
            restricted
                .as_deref()
                .is_none_or(|id| locking::reserved(&self.entity, index) == Some(id))
        };
        let mut last = None;
        for (index, stack) in self.slots.iter_mut().enumerate() {
            if !allowed(index) {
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
            last = Some(index);
            if remaining == 0 {
                return Some((last, 0));
            }
        }
        let Some(index) = self
            .slots
            .iter()
            .enumerate()
            .position(|(index, slot)| slot.is_none() && allowed(index))
        else {
            return Some((last, remaining));
        };
        if void_empty {
            return Some((last, 0));
        }
        offered.insert("count".into(), Value::Int(remaining));
        self.slots[index] = Some(offered);
        Some((Some(index), 0))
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
        let Value::String(id) = item.get("id")? else {
            return None;
        };
        let reserved = locking::reserved(&self.entity, index);
        if reserved.is_some_and(|reserved| id != reserved) {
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

        let sortable = |index| locking::reserved(&self.entity, index).is_none();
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
        self.any_stack(|stored| {
            matching_count(stored, template).is_some_and(|count| count >= limit)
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
            && self
                .slots
                .iter()
                .enumerate()
                .any(|(index, slot)| match slot {
                    Some(stack) => {
                        matching_count(stack, template).is_some_and(|count| count < limit)
                    }
                    None => {
                        !locking::reserves_slots(&self.entity)
                            || locking::reserved(&self.entity, index) == Some(id)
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

fn matching_count(stored: &Compound, template: &Compound) -> Option<u32> {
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
mod tests {
    use super::*;

    #[test]
    fn count_sort_compacts_identical_items_and_preserves_components() {
        let stack = |id: &str, count: i32, marker: Option<i32>| {
            let mut stack = Compound::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(count)),
            ]);
            if let Some(marker) = marker {
                let data = Value::Compound(Compound::from([("marker".into(), Value::Int(marker))]));
                stack.insert(
                    "components".into(),
                    Value::Compound(Compound::from([("minecraft:custom_data".into(), data)])),
                );
            }
            stack
        };
        let gold = stack("minecraft:gold_ingot", 17, None);
        let marked = stack("minecraft:diamond", 7, Some(42));
        let mut inventory = Inventory {
            entity: Compound::new(),
            slots: vec![
                Some(gold.clone()),
                Some(stack("minecraft:diamond", 11, None)),
                None,
                Some(marked.clone()),
                Some(stack("minecraft:diamond", 9, None)),
            ],
        };
        let before = inventory.slots.clone();
        assert_eq!(inventory.sort(|_, _, _| Some(((), 1))), None);
        assert_eq!(inventory.slots, before);

        inventory
            .sort(|id, _, count| Some(((std::cmp::Reverse(count), id.to_owned()), 16)))
            .expect("items fit");
        let mut gold_full = gold.clone();
        gold_full.insert("count".into(), Value::Int(16));
        assert_eq!(
            inventory.slots,
            [
                Some(stack("minecraft:diamond", 16, None)),
                Some(stack("minecraft:diamond", 4, None)),
                Some(gold_full),
                Some(stack("minecraft:gold_ingot", 1, None)),
                Some(marked),
            ],
        );
    }

    #[test]
    fn a_default_component_patch_matches_an_omitted_patch() {
        let id = Value::String("minecraft:diamond".into());
        let mut stack = Compound::from([("id".into(), id.clone())]);
        let canonical = Compound::from([
            ("id".into(), id),
            ("count".into(), Value::Int(1)),
            ("components".into(), Value::Compound(Compound::new())),
        ]);
        let bytes = fastnbt::to_bytes(&canonical).expect("serialize canonical stack");
        normalize(&mut stack);
        assert_eq!(decode_stack(&bytes), Some(stack));
    }

    #[test]
    fn occupied_slot_keeps_item_components_and_rejects_a_stale_preimage() {
        let original: Compound = HashMap::from([(
            "id".into(),
            Value::String("sophisticatedstorage:barrel".into()),
        )]);
        let component = Value::Compound(HashMap::from([("marker".into(), Value::Int(42))]));
        let stack: Compound = HashMap::from([
            ("id".into(), Value::String("minecraft:diamond".into())),
            ("count".into(), Value::Int(7)),
            (
                "components".into(),
                Value::Compound(HashMap::from([("minecraft:custom_data".into(), component)])),
            ),
        ]);
        let stack_bytes = fastnbt::to_bytes(&stack).expect("serialize exact stack");
        let bytes = fastnbt::to_bytes(&original).expect("serialize empty barrel");
        let mut empty = Inventory::read(&bytes, 27).expect("read empty barrel");
        empty
            .replace_page(
                0..27,
                (0..27).map(|slot| (slot == 26).then_some(stack_bytes.as_slice())),
            )
            .expect("write barrel");
        let updated = empty.encode().expect("save barrel");
        let restored = Inventory::read(&updated, 27).expect("read updated barrel");

        assert!(restored.matches_page(
            0..27,
            (0..27).map(|slot| (slot == 26).then_some(stack_bytes.as_slice()))
        ));
        assert!(!restored.matches_page(0..27, (0..27).map(|_| None)));
        assert!(Inventory::read(&updated, 26).is_none());
    }

    #[test]
    fn split_double_chest_keeps_both_high_slots_and_block_entity_metadata() {
        let cell = |x| {
            fastnbt::to_bytes(&Compound::from([("x".into(), Value::Int(x))]))
                .expect("save a block entity at its own position")
        };
        let mut right = Inventory::read(&cell(12), 132).expect("read right chest");
        let mut left = Inventory::read(&cell(11), 132).expect("read left chest");
        let diamonds = fastnbt::to_bytes(&Compound::from([
            ("id".into(), Value::String("minecraft:diamond".into())),
            ("count".into(), Value::Int(13)),
        ]))
        .expect("write diamonds");
        let gold = fastnbt::to_bytes(&Compound::from([
            ("id".into(), Value::String("minecraft:gold_ingot".into())),
            ("count".into(), Value::Int(7)),
        ]))
        .expect("write gold");
        right.append(Inventory::read(&cell(11), 132).expect("read left slots"));
        right
            .replace_page(131..132, std::iter::once(Some(diamonds.as_slice())))
            .expect("write to right half");
        right
            .replace_page(263..264, std::iter::once(Some(gold.as_slice())))
            .expect("write to left half");
        left.take_tail(&mut right, 132);

        let restored = |inventory: &mut Inventory| {
            let data = inventory
                .encode()
                .expect("save one half with byte-indexed slots");
            Inventory::read(&data, 132).expect("restore one half")
        };
        let right = restored(&mut right);
        let left = restored(&mut left);
        assert_eq!(right.entity_data().get("x"), Some(&Value::Int(12)));
        assert_eq!(left.entity_data().get("x"), Some(&Value::Int(11)));
        assert!(right.matches_page(131..132, std::iter::once(Some(diamonds.as_slice()))));
        assert!(left.matches_page(131..132, std::iter::once(Some(gold.as_slice()))));
    }
}
