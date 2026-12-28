//! Apply only the released selection, to an already accepted placement or rolled item.
//! No world access, loot rolls, item issuance, private inventory encoding or payment.
use fastnbt::Value;
use std::collections::HashMap;

pub mod stack_images;

type Compound = HashMap<String, Value>;

pub struct Projection<'a> {
    /// Sorted block/item IDs for unambiguous self drops in the exact release.
    pub blocks: &'a [&'a str],
    /// (component on the item, owning port's saved block field).
    pub fields: &'static [(&'static str, &'static str)],
}

impl Projection<'_> {
    pub fn contains(&self, id: &str) -> bool {
        self.blocks.binary_search(&id).is_ok()
    }

    fn matches(&self, block: &str, stack: &Compound) -> bool {
        self.contains(block) && matches!(stack.get("id"), Some(Value::String(id)) if id == block)
    }

    /// Skip live snapshots entirely when no projected item data is present.
    pub fn has_item_data(&self, block: &str, stack: &Compound) -> bool {
        self.matches(block, stack)
            && matches!(stack.get("components"), Some(Value::Compound(parts))
            if self.fields.iter().any(|(component, _)| parts.contains_key(*component)))
    }

    /// A missing component leaves the native saved default alone (including a packed name).
    pub fn place(&self, block: &str, stack: &Compound, saved: &mut Compound) -> bool {
        if !self.matches(block, stack) {
            return false;
        }
        let Some(Value::Compound(parts)) = stack.get("components") else {
            return false;
        };
        let mut changed = false;
        for &(component, field) in self.fields {
            if let Some(value) = parts.get(component)
                && saved.get(field) != Some(value)
            {
                saved.insert(field.into(), value.clone());
                changed = true;
            }
        }
        changed
    }

    /// Only compose onto the actual selected block's own item, never a byproduct or other drop.
    pub fn collect(&self, block: &str, saved: &Compound, stack: &mut Compound) -> bool {
        if !self.matches(block, stack) || !self.fields.iter().any(|(_, f)| saved.contains_key(*f)) {
            return false;
        }
        let Value::Compound(parts) = stack
            .entry("components".into())
            .or_insert_with(|| Value::Compound(Compound::new()))
        else {
            return false;
        };
        let mut changed = false;
        for &(component, field) in self.fields {
            if let Some(value) = saved.get(field)
                && parts.get(component) != Some(value)
            {
                parts.insert(component.into(), value.clone());
                changed = true;
            }
        }
        changed
    }

    pub fn rolled(&self, block: &str, item: &[u8], saved: &[u8], max: usize) -> Option<Vec<u8>> {
        if !self.contains(block) || item.len() > max {
            return None;
        }
        let mut stack = fastnbt::from_bytes(item).ok()?;
        let fields = fastnbt::from_bytes(saved).ok()?;
        self.collect(block, &fields, &mut stack).then_some(())?;
        let bytes = fastnbt::to_bytes(&stack).ok()?;
        (bytes.len() <= max).then_some(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_exact_drop_and_preserves_other_data_both_ways() {
        let op = Projection {
            blocks: &["test:chest"],
            fields: &[("minecraft:custom_name", "Name")],
        };
        let Value::Compound(mut item) = fastnbt::nbt!({"id":"test:chest","count":1i32,
            "components":{"example:charge":700i32}})
        else {
            unreachable!()
        };
        let mut saved = Compound::from([
            ("Name".into(), fastnbt::nbt!({"text":"Town", "bold":true})),
            ("inventory".into(), Value::Int(9)),
        ]);
        let original = saved.clone();
        assert!(!op.collect("test:other", &saved, &mut item));
        assert!(!op.place("test:chest", &item, &mut saved));
        assert_eq!(saved, original);
        assert!(op.collect("test:chest", &saved, &mut item));
        let Value::Compound(parts) = &item["components"] else {
            unreachable!()
        };
        assert_eq!(parts.len(), 2);
        assert_eq!(parts["example:charge"], Value::Int(700));
        assert!(!op.collect("test:chest", &saved, &mut item));
        saved.remove("Name");
        assert!(op.place("test:chest", &item, &mut saved));
        assert_eq!(saved, original);
        let bytes = fastnbt::to_bytes(&item).unwrap();
        assert!(
            op.rolled("test:chest", &bytes, &fastnbt::to_bytes(&saved).unwrap(), 1)
                .is_none()
        );
    }
}
