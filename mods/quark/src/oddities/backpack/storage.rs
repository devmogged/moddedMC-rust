//! Physical Quark 4.1-490 BackpackContents. The native chest-slot item,
//! not a detached archive or a copied GUI inventory, owns all 27 stacks.
use std::collections::HashMap;

use fastnbt::{Value, nbt};
use moddedmc_api::stacks::ItemStacks;

use super::ID;

pub(super) const SIZE: usize = 27;
// Actual current native Inventory::get_max_count_per_stack.
pub(super) const SLOT_LIMIT: u32 = 99;
pub(super) const BINDING: &str = "minecraft:binding_curse";
const CONTAINER: &str = "minecraft:container";
const ENCHANTS: &str = "minecraft:enchantments";
const TOOLTIP: &str = "minecraft:tooltip_display";
const LORE: &str = "minecraft:lore";
type Compound = HashMap<String, Value>;
pub(super) type Slots = [Option<Vec<u8>>; SIZE];

pub(super) struct Image {
    root: Compound,
    slots: Slots,
}

impl Image {
    pub(super) fn read(raw: &[u8]) -> Option<Self> {
        let root: Compound = fastnbt::from_bytes(raw).ok()?;
        if !matches!(root.get("id"), Some(Value::String(name)) if name == ID)
            || !matches!(root.get("count"), Some(Value::Int(1)))
        {
            return None;
        }
        let mut slots = std::array::from_fn(|_| None);
        match root.get("components") {
            None => (),
            Some(Value::Compound(parts))
                if parts.contains_key(CONTAINER) && parts.contains_key("!minecraft:container") =>
            {
                return None;
            }
            Some(Value::Compound(parts)) => match parts.get(CONTAINER) {
                None => (),
                Some(Value::List(entries)) => {
                    if entries.len() > SIZE {
                        return None;
                    }
                    for row in entries {
                        let Value::Compound(entry) = row else {
                            return None;
                        };
                        let Value::Int(index) = entry.get("slot")? else {
                            return None;
                        };
                        let target = slots.get_mut(usize::try_from(*index).ok()?)?;
                        let Value::Compound(item) = entry.get("item")? else {
                            return None;
                        };
                        if target.is_some() || !saved_item(item) {
                            return None;
                        }
                        *target = Some(fastnbt::to_bytes(item).ok()?);
                    }
                }
                Some(_) => return None,
            },
            Some(_) => return None,
        }
        Some(Self { root, slots })
    }

    pub(super) fn slots(&self) -> &Slots {
        &self.slots
    }

    pub(super) fn occupied(&self) -> bool {
        self.slots.iter().any(Option::is_some)
    }

    /// Do not discard an existing unsupported/oversized stored stack. Refuse
    /// the entire edit until the native codec admits all of its exact images.
    pub(super) fn validate(&self, stacks: ItemStacks) -> bool {
        self.slots.iter().flatten().all(|raw| {
            stacks
                .info(raw)
                .is_some_and(|v| v.count > 0 && v.count <= v.max_count.min(SLOT_LIMIT))
        })
    }

    /// The native container representation is a sparse list sorted by logical
    /// index. Keep all unrelated owner components (dye, real name, etc.).
    /// The live menu admission callback owns the blocked-item and limit rules.
    pub(super) fn set_slots<'a>(
        &mut self,
        actual: impl ExactSizeIterator<Item = Option<&'a [u8]>>,
    ) -> Option<()> {
        if actual.len() != SIZE {
            return None;
        }
        let mut slots = std::array::from_fn(|_| None);
        for (i, value) in actual.enumerate() {
            if let Some(raw) = value {
                let item: Compound = fastnbt::from_bytes(raw).ok()?;
                if !saved_item(&item) {
                    return None;
                }
                slots[i] = Some(raw.to_vec());
            }
        }
        let rows = slots
            .iter()
            .enumerate()
            .filter_map(|(i, raw)| {
                let raw = raw.as_ref()?;
                let item = fastnbt::from_bytes::<Compound>(raw).ok()?;
                Some(nbt!({"slot": i as i32, "item": item}))
            })
            .collect::<Vec<_>>();
        if rows.len() != slots.iter().flatten().count() {
            return None;
        }
        let parts = self.parts()?;
        parts.remove("!minecraft:container");
        parts.insert(CONTAINER.into(), Value::List(rows));
        self.slots = slots;
        Some(())
    }

    /// Ordinary inventory spill sets empty contents; a dropped item removes
    /// the component entirely, as BackpackItem.onEntityItemUpdate does.
    pub(super) fn clear_contents(&mut self, ground: bool) -> Option<()> {
        if ground {
            if let Some(parts) = self.root.get_mut("components") {
                let Value::Compound(parts) = parts else {
                    return None;
                };
                parts.remove("!minecraft:container");
                parts.remove(CONTAINER);
            }
        } else {
            let parts = self.parts()?;
            parts.remove("!minecraft:container");
            parts.insert(CONTAINER.into(), Value::List(Vec::new()));
        }
        self.slots = std::array::from_fn(|_| None);
        Some(())
    }

    /// Ground spill removes only literal vanilla Binding. Worn/empty branches
    /// use the host's actual effective prevent-armor-change query below.
    pub(super) fn binding(&self) -> Option<bool> {
        let Some(parts) = self.root.get("components") else {
            return Some(false);
        };
        let Value::Compound(parts) = parts else {
            return None;
        };
        if parts.contains_key(ENCHANTS) && parts.contains_key("!minecraft:enchantments") {
            return None;
        }
        let Some(enchants) = parts.get(ENCHANTS) else {
            return Some(false);
        };
        let Value::Compound(enchants) = enchants else {
            return None;
        };
        Some(matches!(enchants.get(BINDING), Some(Value::Int(level)) if *level > 0))
    }

    pub(super) fn set_binding(&mut self, on: bool, hide: bool) -> Option<()> {
        if self.binding()? == on {
            return Some(());
        }
        let parts = self.parts()?;
        parts.remove("!minecraft:enchantments");
        let enchantments = parts
            .entry(ENCHANTS.into())
            .or_insert_with(|| Value::Compound(HashMap::new()));
        let Value::Compound(enchants) = enchantments else {
            return None;
        };
        if on {
            enchants.insert(BINDING.into(), Value::Int(1));
        } else {
            enchants.remove(BINDING);
        }
        if hide {
            self.hide_enchantments()?;
        }
        Some(())
    }

    /// The release removes ALL enchantments with the native prevention effect
    /// only when empty. Quote each exact singleton using the current registered
    /// native enchantment data, not a hard-coded list of custom enchant IDs.
    pub(super) fn clear_preventing(
        &mut self,
        mut prevents: impl FnMut(&[u8]) -> Option<bool>,
    ) -> Option<()> {
        let Some(Value::Compound(parts)) = self.root.get("components") else {
            return Some(());
        };
        let Some(Value::Compound(enchants)) = parts.get(ENCHANTS) else {
            return Some(());
        };
        let mut keep = enchants.clone();
        for (name, level) in enchants {
            let mut probe = self.root.clone();
            let Value::Compound(parts) = probe.get_mut("components")? else {
                return None;
            };
            parts.remove("!minecraft:enchantments");
            parts.insert(
                ENCHANTS.into(),
                Value::Compound(Compound::from([(name.clone(), level.clone())])),
            );
            let raw = fastnbt::to_bytes(&probe).ok()?;
            if prevents(&raw)? {
                keep.remove(name);
            }
        }
        if &keep == enchants {
            return Some(());
        }
        let parts = self.parts()?;
        parts.remove("!minecraft:enchantments");
        parts.insert(ENCHANTS.into(), Value::Compound(keep));
        self.hide_enchantments()
    }

    fn hide_enchantments(&mut self) -> Option<()> {
        let parts = self.parts()?;
        parts.remove("!minecraft:tooltip_display");
        let tooltip = parts.entry(TOOLTIP.into()).or_insert_with(|| {
            Value::Compound(Compound::from([
                ("hide_tooltip".into(), Value::Byte(0)),
                ("hidden_components".into(), Value::List(Vec::new())),
            ]))
        });
        let Value::Compound(tooltip) = tooltip else {
            return None;
        };
        let hidden = tooltip
            .entry("hidden_components".into())
            .or_insert_with(|| Value::List(Vec::new()));
        let Value::List(hidden) = hidden else {
            return None;
        };
        if !hidden
            .iter()
            .any(|v| matches!(v, Value::String(name) if name == ENCHANTS))
        {
            hidden.push(Value::String(ENCHANTS.into()));
        }
        Some(())
    }

    pub(super) fn warning(&mut self, on: bool) -> Option<()> {
        // Original clears the whole Lore component when not in the warning
        // state; no fabricated extra warning or permanent tag.
        if on {
            let parts = self.parts()?;
            parts.remove("!minecraft:lore");
            parts.insert(
                LORE.into(),
                Value::List(vec![
                    nbt!({"translate":"item.quark.backpack.warning.line_1","color":"red"}),
                    nbt!({"translate":"item.quark.backpack.warning.line_2"}),
                ]),
            );
        } else if self.root.contains_key("components") {
            let parts = self.parts()?;
            parts.remove(LORE);
            parts.remove("!minecraft:lore");
        }
        Some(())
    }

    pub(super) fn encode(&self) -> Option<Vec<u8>> {
        fastnbt::to_bytes(&self.root).ok()
    }

    fn parts(&mut self) -> Option<&mut Compound> {
        let Value::Compound(parts) = self
            .root
            .entry("components".into())
            .or_insert_with(|| Value::Compound(HashMap::new()))
        else {
            return None;
        };
        Some(parts)
    }
}

fn saved_item(item: &Compound) -> bool {
    matches!(item.get("id"), Some(Value::String(id)) if !id.is_empty())
        && matches!(item.get("count"), Some(Value::Int(count)) if *count > 0)
}

#[cfg(test)]
fn same(a: Option<&[u8]>, b: Option<&[u8]>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            let parsed = fastnbt::from_bytes::<Compound>(a).ok();
            parsed.is_some_and(|value| fastnbt::from_bytes::<Compound>(b).ok() == Some(value))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(value: &Value) -> Vec<u8> {
        fastnbt::to_bytes(value).unwrap()
    }

    #[test]
    fn physical_sparse_contents_preserve_complete_saved_stacks_and_dye() {
        let marked = nbt!({"id":"minecraft:diamond","count":3i32,
            "components":{"minecraft:custom_data":{"BagMark":490i32}}});
        let bag = raw(&nbt!({"id": ID,"count":1i32,"components":{
            "minecraft:dyed_color":123456i32,
            "minecraft:container":[{"slot":26i32,"item":marked.clone()}]
        }}));
        let mut image = Image::read(&bag).unwrap();
        assert!(image.occupied());
        let saved = raw(&marked);
        assert!(same(image.slots()[26].as_deref(), Some(&saved)));
        let changed: Slots = std::array::from_fn(|i| (i == 0).then(|| saved.clone()));
        image
            .set_slots(changed.iter().map(Option::as_deref))
            .unwrap();
        let parsed = Image::read(&image.encode().unwrap()).unwrap();
        assert!(same(parsed.slots()[0].as_deref(), Some(&saved)));
        assert!(parsed.slots()[26].is_none());
        assert_eq!(
            parsed.root.get("components").and_then(|v| match v {
                Value::Compound(c) => c.get("minecraft:dyed_color"),
                _ => None,
            }),
            Some(&Value::Int(123456))
        );
    }

    #[test]
    fn duplicate_or_out_of_range_sparse_entries_are_not_destroyed() {
        let item = nbt!({"id":"minecraft:diamond","count":1i32});
        for index in [0, 27, -1] {
            let bag = raw(
                &nbt!({"id":ID,"count":1i32,"components":{"minecraft:container":[
                    {"slot":0i32,"item":item.clone()},{"slot":index,"item":item.clone()}
                ]}}),
            );
            assert!(Image::read(&bag).is_none());
        }
    }

    #[test]
    fn empty_removal_queries_each_exact_effect_and_preserves_other_enchantments() {
        let mut image = Image::read(&raw(&nbt!({"id":ID,"count":1i32,"components":{
            "minecraft:enchantments":{
                "minecraft:binding_curse":1i32,
                "fixture:other_prevention":2i32,
                "minecraft:vanishing_curse":1i32
            },
            "minecraft:dyed_color":42i32
        }})))
        .unwrap();
        image
            .clear_preventing(|single| {
                let root: Compound = fastnbt::from_bytes(single).ok()?;
                let Value::Compound(parts) = root.get("components")? else {
                    return None;
                };
                let Value::Compound(enchants) = parts.get(ENCHANTS)? else {
                    return None;
                };
                assert_eq!(enchants.len(), 1);
                Some(
                    enchants.contains_key(BINDING)
                        || enchants.contains_key("fixture:other_prevention"),
                )
            })
            .unwrap();
        let parts = image.parts().unwrap();
        assert_eq!(
            parts.get(ENCHANTS),
            Some(&nbt!({"minecraft:vanishing_curse":1i32}))
        );
        assert_eq!(parts.get("minecraft:dyed_color"), Some(&Value::Int(42)));
    }

    #[test]
    fn ground_removes_only_binding_and_container_but_not_unrelated_enchantment() {
        let mut image = Image::read(&raw(&nbt!({"id":ID,"count":1i32,"components":{
            "minecraft:container": [],
            "minecraft:enchantments":{"minecraft:binding_curse":1i32,"minecraft:vanishing_curse":1i32},
            "minecraft:dyed_color":42i32
        }}))).unwrap();
        image.clear_contents(true).unwrap();
        image.set_binding(false, false).unwrap();
        let parts = image.parts().unwrap();
        assert!(!parts.contains_key(CONTAINER));
        assert_eq!(
            parts.get(ENCHANTS),
            Some(&nbt!({"minecraft:vanishing_curse":1i32}))
        );
        assert_eq!(parts.get("minecraft:dyed_color"), Some(&Value::Int(42)));
    }
}
