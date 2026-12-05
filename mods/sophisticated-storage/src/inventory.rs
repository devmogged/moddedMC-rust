use std::collections::HashMap;

use fastnbt::Value;

pub(crate) type Compound = HashMap<String, Value>;

pub(crate) struct Inventory {
    entity: Compound,
    slots: Vec<Option<Compound>>,
}

impl Inventory {
    pub(crate) fn read(bytes: &[u8], capacity: usize) -> Option<Self> {
        let mut entity: Compound = fastnbt::from_bytes(bytes).ok()?;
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
            if slot.replace(stack).is_some() {
                return None;
            }
        }
        Some(Self { entity, slots })
    }

    pub(crate) fn stacks(&self) -> Option<Vec<Option<Vec<u8>>>> {
        self.slots
            .iter()
            .map(|slot| match slot {
                Some(stack) => fastnbt::to_bytes(stack).ok().map(Some),
                None => Some(None),
            })
            .collect()
    }

    pub(crate) fn matches<'a>(
        &self,
        before: impl ExactSizeIterator<Item = Option<&'a [u8]>>,
    ) -> bool {
        before.len() == self.slots.len()
            && self
                .slots
                .iter()
                .zip(before)
                .all(|(saved, before)| match (saved, before) {
                    (None, None) => true,
                    (Some(saved), Some(before)) => fastnbt::from_bytes::<Compound>(before)
                        .as_ref()
                        .is_ok_and(|before| before == saved),
                    _ => false,
                })
    }

    pub(crate) fn replace<'a>(
        &mut self,
        slots: impl Iterator<Item = Option<&'a [u8]>>,
    ) -> Option<Vec<u8>> {
        self.slots = slots
            .map(|stack| match stack {
                Some(stack) => fastnbt::from_bytes(stack).ok().map(Some),
                None => Some(None),
            })
            .collect::<Option<_>>()?;
        self.encode()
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

    pub(crate) fn insert_one(&mut self, bytes: &[u8], limit: u32) -> Option<()> {
        if limit == 0 {
            return None;
        }
        let mut offered: Compound = fastnbt::from_bytes(bytes).ok()?;
        if offered.get("count") != Some(&Value::Int(1)) {
            return None;
        }
        if let Some((stack, count)) = self.slots.iter_mut().flatten().find_map(|stack| {
            let Value::Int(count) = *stack.get("count")? else {
                return None;
            };
            if count < 1 || count as u32 >= limit {
                return None;
            }
            offered.insert("count".into(), Value::Int(count));
            (*stack == offered).then_some((stack, count))
        }) {
            stack.insert("count".into(), Value::Int(count + 1));
        } else {
            offered.insert("count".into(), Value::Int(1));
            *self.slots.iter_mut().find(|slot| slot.is_none())? = Some(offered);
        }
        Some(())
    }

    pub(crate) fn take_one(&mut self, index: usize, expected: Option<&[u8]>) -> Option<Vec<u8>> {
        let slot = self.slots.get_mut(index)?;
        let mut stack = slot.clone()?;
        let Some(Value::Int(count)) = stack.insert("count".into(), Value::Int(1)) else {
            return None;
        };
        if count < 1 {
            return None;
        }
        let item = fastnbt::to_bytes(&stack).ok()?;
        if let Some(expected) = expected {
            if fastnbt::from_bytes::<Compound>(expected).ok()? != stack {
                return None;
            }
            *slot = if count == 1 {
                None
            } else {
                stack.insert("count".into(), Value::Int(count - 1));
                Some(stack)
            };
        }
        Some(item)
    }

    pub(crate) fn occupied(&self) -> impl Iterator<Item = u32> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| slot.as_ref().map(|_| index as u32))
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
        let updated = empty
            .replace((0..27).map(|slot| (slot == 26).then_some(stack_bytes.as_slice())))
            .expect("write barrel");
        let restored = Inventory::read(&updated, 27).expect("read updated barrel");

        assert!(
            restored.matches((0..27).map(|slot| (slot == 26).then_some(stack_bytes.as_slice())))
        );
        assert!(!restored.matches((0..27).map(|_| None)));
        assert!(Inventory::read(&updated, 26).is_none());
    }
}
