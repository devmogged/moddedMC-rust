//! Released machine bank wire shapes. A bank owns no world or live inventory.
use fastnbt::Value as Nbt;

use crate::{ItemTemplate, MachineStack};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    Handler,
    VanillaSlots,
    Ordered,
}

#[derive(Clone, Copy)]
pub struct SavedItemBank {
    key: &'static str,
    layout: Layout,
}

impl SavedItemBank {
    /// NeoForge ItemStackHandler compound with Size and integer-indexed Items.
    pub const fn handler(key: &'static str) -> Self {
        Self {
            key,
            layout: Layout::Handler,
        }
    }

    /// Older ContainerHelper Items list with signed-byte slot indices.
    pub const fn vanilla_slots(key: &'static str) -> Self {
        Self {
            key,
            layout: Layout::VanillaSlots,
        }
    }

    /// SimpleContainer list. The native fixed-size bank retains interior holes.
    pub const fn ordered(key: &'static str) -> Self {
        Self {
            key,
            layout: Layout::Ordered,
        }
    }

    pub const fn key(self) -> &'static str {
        self.key
    }

    pub fn read<T, const N: usize>(
        self,
        data: &ItemTemplate,
        decode: impl FnMut(ItemTemplate) -> Option<T>,
    ) -> Option<[Option<T>; N]> {
        self.read_value(data.get(self.key), decode)
    }

    pub fn read_value<T, const N: usize>(
        self,
        data: Option<&Nbt>,
        mut decode: impl FnMut(ItemTemplate) -> Option<T>,
    ) -> Option<[Option<T>; N]> {
        let mut slots = std::array::from_fn(|_| None);
        let Some(data) = data else { return Some(slots) };
        match (self.layout, data) {
            (Layout::Handler, Nbt::Compound(data)) => match data.get("Items") {
                Some(Nbt::List(rows)) => Some(self.read_rows(rows.iter().cloned(), decode)),
                _ => Some(slots),
            },
            (Layout::VanillaSlots, Nbt::List(rows)) => {
                Some(self.read_rows(rows.iter().cloned(), decode))
            }
            (Layout::Ordered, Nbt::List(rows)) if rows.len() <= N => {
                for (slot, row) in slots.iter_mut().zip(rows) {
                    let Nbt::Compound(fields) = row else {
                        return None;
                    };
                    if !fields.is_empty() {
                        *slot = Some(decode(fields.clone())?);
                    }
                }
                Some(slots)
            }
            _ => None,
        }
    }

    /// Preserve duplicate resolution and invalid-row refusal in indexed ports.
    /// Validation and normalization still belong to the native stack owner.
    pub fn read_rows<T, const N: usize>(
        self,
        entries: impl IntoIterator<Item = Nbt>,
        mut decode: impl FnMut(ItemTemplate) -> Option<T>,
    ) -> [Option<T>; N] {
        let mut slots = std::array::from_fn(|_| None);
        for entry in entries {
            let Nbt::Compound(mut fields) = entry else {
                continue;
            };
            let index = match (self.layout, fields.remove("Slot")) {
                (Layout::Handler, Some(Nbt::Int(v))) => usize::try_from(v).ok(),
                (Layout::VanillaSlots, Some(Nbt::Byte(v))) => usize::try_from(v).ok(),
                _ => None,
            };
            if let Some(slot) = index.and_then(|index| slots.get_mut(index))
                && let Some(value) = decode(fields)
            {
                *slot = Some(value);
            }
        }
        slots
    }

    pub fn store<T: MachineStack>(self, data: &mut ItemTemplate, slots: &[Option<T>]) -> bool {
        let Some(value) = self.encode(slots, |stack| stack.fields().cloned()) else {
            return false;
        };
        data.insert(self.key.into(), value);
        true
    }

    pub fn encode<T>(
        self,
        slots: &[Option<T>],
        fields: impl Fn(&T) -> Option<ItemTemplate>,
    ) -> Option<Nbt> {
        let end = slots.iter().rposition(Option::is_some).map_or(0, |i| i + 1);
        let rows = self.encode_rows(&slots[..end], fields)?;
        match self.layout {
            Layout::Handler => Some(Nbt::Compound(ItemTemplate::from([
                ("Items".into(), Nbt::List(rows)),
                ("Size".into(), Nbt::Int(i32::try_from(slots.len()).ok()?)),
            ]))),
            _ => Some(Nbt::List(rows)),
        }
    }

    pub fn encode_rows<T>(
        self,
        slots: &[Option<T>],
        fields: impl Fn(&T) -> Option<ItemTemplate>,
    ) -> Option<Vec<Nbt>> {
        let mut rows = Vec::new();
        for (index, stack) in slots.iter().enumerate() {
            if self.layout == Layout::Ordered {
                rows.push(Nbt::Compound(match stack {
                    Some(stack) => fields(stack)?,
                    None => ItemTemplate::new(),
                }));
                continue;
            }
            let Some(mut fields) = stack.as_ref().and_then(&fields) else {
                continue;
            };
            let key = match self.layout {
                Layout::Handler => Nbt::Int(i32::try_from(index).ok()?),
                Layout::VanillaSlots => Nbt::Byte(i8::try_from(index).ok()?),
                Layout::Ordered => unreachable!(),
            };
            fields.insert("Slot".into(), key);
            rows.push(Nbt::Compound(fields));
        }
        Some(rows)
    }
}
