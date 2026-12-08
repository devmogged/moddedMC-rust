//! CrateBlockEntity storage and CrateMenu row/transfer rules.
//!
//! The logical inventory is deliberately independent of its 54-slot viewport.
//! Callers must commit the complete old/new storage images with their player or
//! automation transaction, never publish a successful partial mutation alone.

use fastnbt::Value;
use std::collections::HashMap;

type Compound = HashMap<String, Value>;
pub(super) const DEFAULT_CAPACITY: usize = 640;
const MAX_SLOTS: usize = 65_536; // Release NBT encodes Slot as an unsigned short.
const ROW: usize = 9;
const VISIBLE: usize = 54;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Stack(Compound);

impl Stack {
    fn from_fields(fields: Compound) -> Option<Self> {
        if !matches!(fields.get("id"), Some(Value::String(id)) if !id.is_empty() && id != "minecraft:air")
        {
            return None;
        }
        let stack = Self(fields);
        (stack.count() > 0).then_some(stack)
    }

    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        Self::from_fields(fastnbt::from_bytes(bytes).ok()?)
    }

    pub(super) fn bytes(&self) -> Option<Vec<u8>> {
        fastnbt::to_bytes(&self.0).ok()
    }

    pub(super) fn count(&self) -> u32 {
        match self.0.get("count") {
            Some(Value::Int(count)) => u32::try_from(*count).unwrap_or(0),
            _ => 0,
        }
    }

    pub(super) fn id(&self) -> &str {
        match self.0.get("id") {
            Some(Value::String(id)) => id,
            _ => "",
        }
    }

    fn with_count(&self, count: u32) -> Self {
        let mut stack = self.clone();
        stack.0.insert("count".into(), Value::Int(count as i32));
        stack
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Storage {
    root: Compound,
    slots: Vec<Option<Stack>>,
    capacity: usize,
    total: u64,
}

impl Storage {
    /// Keep valid saved stacks even if the configured capacity has decreased.
    /// The inventory accepts no additional items while over capacity; taking
    /// items still works. Reject malformed/duplicate slot images instead of
    /// treating a damaged inventory as empty and overwriting it.
    pub(super) fn read(bytes: &[u8], capacity: usize) -> Option<Self> {
        if !(1..=MAX_SLOTS).contains(&capacity) {
            return None;
        }
        let mut root: Compound = fastnbt::from_bytes(bytes).ok()?;
        let mut slots = vec![None; capacity];
        if let Some(items) = root.remove("Items") {
            let Value::List(items) = items else {
                return None;
            };
            for item in items {
                let Value::Compound(mut fields) = item else {
                    return None;
                };
                let Value::Short(slot) = fields.remove("Slot")? else {
                    return None;
                };
                let slot = usize::from(slot as u16);
                if slot >= slots.len() {
                    slots.resize(slot + 1, None);
                }
                if slots[slot].is_some() {
                    return None;
                }
                slots[slot] = Some(Stack::from_fields(fields)?);
            }
        }
        let total = slots
            .iter()
            .flatten()
            .map(|item| u64::from(item.count()))
            .sum();
        Some(Self {
            root,
            slots,
            capacity,
            total,
        })
    }

    pub(super) fn bytes(&self) -> Option<Vec<u8>> {
        let mut root = self.root.clone();
        root.insert(
            "Items".into(),
            Value::List(
                self.slots
                    .iter()
                    .enumerate()
                    .filter_map(|(slot, item)| {
                        let mut fields = item.as_ref()?.0.clone();
                        fields.insert("Slot".into(), Value::Short(slot as u16 as i16));
                        Some(Value::Compound(fields))
                    })
                    .collect(),
            ),
        );
        fastnbt::to_bytes(&root).ok()
    }

    pub(super) fn total(&self) -> u64 {
        self.total
    }

    pub(super) fn occupied(&self) -> usize {
        self.slots.iter().flatten().count()
    }

    pub(super) fn slots(&self) -> &[Option<Stack>] {
        &self.slots
    }

    fn room(&self) -> u32 {
        (self.capacity as u64).saturating_sub(self.total()) as u32
    }

    /// The release recalculates every tick: remove holes without merging
    /// component-equal stacks or changing their relative order.
    pub(super) fn compact(&mut self) {
        self.slots.retain(Option::is_some);
        self.slots.resize(self.capacity.max(self.slots.len()), None);
    }

    pub(super) fn comparator(&self) -> u8 {
        let count = self.total();
        if count == 0 {
            0
        } else {
            (1 + count * 14 / self.capacity as u64).min(15) as u8
        }
    }

    pub(super) fn slot_limit(&self, slot: usize) -> Option<u32> {
        let count = self.slots.get(slot)?.as_ref().map_or(0, Stack::count);
        // Unlike insertion room, this expression must account for a loaded
        // inventory whose current total is greater than the configured cap.
        Some(
            (u64::from(count) + self.capacity as u64)
                .saturating_sub(self.total())
                .min(64) as u32,
        )
    }

    /// Apply a single insert to an explicit slot. `matches` must compare item
    /// identity AND all effective native components; `native_limit` comes from
    /// the host's actual item stack rather than a hard-coded item catalogue.
    pub(super) fn insert_at(
        &mut self,
        slot: usize,
        stack: &Stack,
        native_limit: u32,
        matches: impl Fn(&Stack, &Stack) -> bool,
    ) -> u32 {
        let Some(limit) = self.slot_limit(slot) else {
            return 0;
        };
        let count = self.slots[slot].as_ref().map_or(0, Stack::count);
        if self.slots[slot]
            .as_ref()
            .is_some_and(|existing| existing.id() != stack.id() || !matches(existing, stack))
        {
            return 0;
        }
        let amount = stack
            .count()
            .min(limit.min(native_limit).saturating_sub(count));
        if amount > 0 {
            self.slots[slot] = Some(
                self.slots[slot]
                    .as_ref()
                    .unwrap_or(stack)
                    .with_count(count + amount),
            );
            self.total += u64::from(amount);
        }
        amount
    }

    /// Quick move follows the release's merge pass followed by its empty-slot
    /// pass, including hidden slots. Each proposed insertion accounts for all
    /// earlier insertions from the same operation.
    pub(super) fn quick_insert(
        &mut self,
        stack: &Stack,
        native_limit: u32,
        matches: impl Fn(&Stack, &Stack) -> bool,
    ) -> u32 {
        let mut remaining = stack.count();
        if native_limit > 1 {
            for i in 0..self.slots.len() {
                if remaining == 0 || self.room() == 0 {
                    break;
                }
                if self.slots[i]
                    .as_ref()
                    .is_none_or(|existing| existing.id() != stack.id() || !matches(existing, stack))
                {
                    continue;
                }
                // CrateMenu additionally clamps the merge target's total size
                // to remaining global room (not existing count plus room).
                let limit = self.room().min(native_limit).min(64);
                remaining -= self.insert_at(i, &stack.with_count(remaining), limit, &matches);
            }
        }
        for i in 0..self.slots.len() {
            if remaining == 0 || self.room() == 0 {
                break;
            }
            if self.slots[i].is_none() {
                remaining -=
                    self.insert_at(i, &stack.with_count(remaining), native_limit, &matches);
            }
        }
        stack.count() - remaining
    }

    pub(super) fn extract(&mut self, slot: usize, count: u32) -> Option<Stack> {
        let item = self.slots.get_mut(slot)?;
        let stack = item.as_ref()?;
        let count = count.min(stack.count());
        if count == 0 {
            return None;
        }
        let taken = stack.with_count(count);
        *item = (count < stack.count()).then(|| stack.with_count(stack.count() - count));
        self.total -= u64::from(count);
        Some(taken)
    }

    /// The release allows scrolling to the row containing the last occupied
    /// stack, not merely until the last full 54-slot window.
    pub(super) fn max_offset(&self) -> usize {
        self.occupied().saturating_sub(1) / ROW * ROW
    }

    pub(super) fn viewport(&self, requested: usize) -> (usize, Vec<Option<Stack>>) {
        let offset = (requested / ROW * ROW).min(self.max_offset());
        let slots = (offset..offset + VISIBLE)
            .map(|i| self.slots.get(i).cloned().flatten())
            .collect();
        (offset, slots)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(id: &str, count: u32, mark: i32) -> Stack {
        Stack::read(
            &fastnbt::to_bytes(&fastnbt::nbt!({
                "id": id, "count": count as i32,
                "components": { "minecraft:custom_data": { "marker": mark } }
            }))
            .unwrap(),
        )
        .unwrap()
    }

    fn same(a: &Stack, b: &Stack) -> bool {
        a.with_count(1) == b.with_count(1)
    }

    fn storage(capacity: usize) -> Storage {
        Storage::read(
            &fastnbt::to_bytes(&fastnbt::nbt!({ "name": "Marked crate" })).unwrap(),
            capacity,
        )
        .unwrap()
    }

    #[test]
    fn hidden_slots_and_scroll_survive_exact_roundtrip() {
        let mut s = storage(DEFAULT_CAPACITY);
        for i in 0..80 {
            assert_eq!(
                s.quick_insert(&stack("minecraft:diamond", 1, i), 64, same),
                1
            );
        }
        assert_eq!(s.total(), 80);
        assert_eq!(s.occupied(), 80);
        assert_eq!(s.max_offset(), 72);
        assert_eq!(s.viewport(usize::MAX).0, 72);
        assert_eq!(s.viewport(54).1[0], Some(stack("minecraft:diamond", 1, 54)));
        assert_eq!(s.slots()[79], Some(stack("minecraft:diamond", 1, 79)));
        let hidden = s.slots()[79].as_ref().unwrap();
        assert_eq!(Stack::read(&hidden.bytes().unwrap()).as_ref(), Some(hidden));
        assert_eq!(
            Storage::read(&s.bytes().unwrap(), DEFAULT_CAPACITY),
            Some(s)
        );
    }

    #[test]
    fn aggregate_limit_and_exact_components() {
        let mut s = storage(70);
        let a = stack("minecraft:diamond", 64, 1);
        let b = stack("minecraft:diamond", 64, 2);
        assert_eq!(s.quick_insert(&a, 64, same), 64);
        assert_eq!(s.quick_insert(&b, 64, same), 6);
        assert_eq!(s.total(), 70);
        assert_eq!(s.comparator(), 15);
        assert_eq!(s.quick_insert(&a, 64, same), 0);
        assert_eq!(s.insert_at(1, &a, 64, same), 0);
        assert_eq!(s.extract(1, 4), Some(b.with_count(4)));
        assert_eq!(s.insert_at(1, &b, 64, same), 4);
        assert_eq!(s.slots()[1], Some(b.with_count(6)));
    }

    #[test]
    fn tick_compacts_without_merging_and_reduced_capacity_preserves_items() {
        let mut s = storage(640);
        let a = stack("minecraft:stone", 2, 1);
        assert_eq!(s.insert_at(5, &a, 64, same), 2);
        assert_eq!(s.insert_at(600, &a, 64, same), 2);
        let mut loaded = Storage::read(&s.bytes().unwrap(), 3).unwrap();
        assert_eq!(loaded.total(), 4);
        assert_eq!(loaded.quick_insert(&a, 64, same), 0);
        loaded.compact();
        assert_eq!(loaded.occupied(), 2);
        assert_eq!(loaded.slots().len(), 3);
        assert_eq!(loaded.slots()[0], Some(a.clone()));
        assert_eq!(loaded.slots()[1], Some(a));
        assert_eq!(loaded.comparator(), 15);
    }

    #[test]
    fn malformed_duplicate_slots_are_not_accepted_as_empty() {
        let bytes = fastnbt::to_bytes(&fastnbt::nbt!({ "Items": [
            { "Slot": 0i16, "id": "minecraft:stone", "count": 1i32 },
            { "Slot": 0i16, "id": "minecraft:diamond", "count": 1i32 }
        ] }))
        .unwrap();
        assert!(Storage::read(&bytes, DEFAULT_CAPACITY).is_none());
    }
}
