//! Read-only effective enchantment registry, including datapack definitions.

use std::ffi::c_void;

use crate::{InterfaceUnavailable, abi, require_interface};

pub use abi::EnchantmentMetadata;

#[derive(Clone, Copy)]
pub struct Enchantments(&'static abi::EnchantmentsV1);

pub fn require() -> Result<Enchantments, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:enchantments v1.
    unsafe { require_interface(abi::ENCHANTMENTS, 1) }.map(Enchantments)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub metadata: EnchantmentMetadata,
    pub exclusive: Vec<String>,
}

impl Entry {
    pub const fn curse(&self) -> bool {
        self.metadata.flags & abi::ENCHANTMENT_CURSE != 0
    }

    pub const fn treasure(&self) -> bool {
        self.metadata.flags & abi::ENCHANTMENT_TREASURE != 0
    }

    pub const fn discoverable(&self) -> bool {
        self.metadata.flags & abi::ENCHANTMENT_DISCOVERABLE != 0
    }

    pub const fn supported(&self) -> bool {
        self.metadata.flags & abi::ENCHANTMENT_SUPPORTED != 0
    }

    pub const fn primary(&self) -> bool {
        self.metadata.flags & abi::ENCHANTMENT_PRIMARY != 0
    }
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    entries: Vec<Entry>,
}

impl Snapshot {
    /// Definitions in the host's stable registry order.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// A missing or malformed identifier returns None.
    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.entries
            .iter()
            .find(|entry| entry.id == id || entry.id.strip_prefix("minecraft:") == Some(id))
    }

    /// Compatibility is symmetric, and an enchantment is incompatible with itself.
    /// None means either identifier is unknown in this snapshot.
    pub fn compatible(&self, first: &str, second: &str) -> Option<bool> {
        let first = self.get(first)?;
        let second = self.get(second)?;
        Some(
            first.id != second.id
                && !first.exclusive.contains(&second.id)
                && !second.exclusive.contains(&first.id),
        )
    }
}

unsafe extern "C" fn visit(
    ctx: *mut c_void,
    id: abi::Str,
    metadata: EnchantmentMetadata,
    exclusive: *const abi::Str,
    count: usize,
) {
    // SAFETY: the context points to the local Vec; the host lends id and the slice for this call.
    let (entries, id, exclusive) = unsafe {
        (
            &mut *ctx.cast::<Vec<Entry>>(),
            id.str(),
            if count == 0 {
                &[]
            } else {
                std::slice::from_raw_parts(exclusive, count)
            },
        )
    };
    entries.push(Entry {
        id: id.to_owned(),
        metadata,
        exclusive: exclusive
            .iter()
            .map(|id| {
                // SAFETY: the host lends each ID until this callback returns.
                unsafe { id.str() }.to_owned()
            })
            .collect(),
    });
}

impl Enchantments {
    /// Copy the registry and resolved exclusivity sets. Pass an item ID to also
    /// evaluate supported/primary predicates (plain books are eligible for either).
    /// None is returned when the host cannot produce a complete snapshot.
    pub fn snapshot(self, item: Option<&str>) -> Option<Snapshot> {
        let mut entries = Vec::new();
        // SAFETY: the host borrows the item and context only for this call.
        unsafe {
            (self.0.snapshot)(
                item.unwrap_or_default().into(),
                (&raw mut entries).cast(),
                visit,
            )
        }
        .then_some(Snapshot { entries })
    }

    /// Default item enchantability. None means an unknown item ID.
    pub fn item_enchantability(self, item: &str) -> Option<i32> {
        // SAFETY: the host borrows the item ID only for this call.
        let value = unsafe { (self.0.item_enchantability)(item.into()) };
        (value >= 0).then_some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compatibility_is_symmetric_and_unknown_is_distinct() {
        let metadata = EnchantmentMetadata {
            min_level: 1,
            max_level: 1,
            weight: 1,
            min_cost_base: 1,
            min_cost_per_level: 0,
            max_cost_base: 5,
            max_cost_per_level: 0,
            anvil_cost: 1,
            flags: 0,
        };
        let snapshot = Snapshot {
            entries: vec![
                Entry {
                    id: "minecraft:first".into(),
                    metadata,
                    exclusive: vec!["test:second".into()],
                },
                Entry {
                    id: "test:second".into(),
                    metadata,
                    exclusive: vec![],
                },
                Entry {
                    id: "test:third".into(),
                    metadata,
                    exclusive: vec![],
                },
            ],
        };
        assert_eq!(snapshot.compatible("first", "test:second"), Some(false));
        assert_eq!(snapshot.compatible("test:second", "first"), Some(false));
        assert_eq!(snapshot.compatible("first", "minecraft:first"), Some(false));
        assert_eq!(snapshot.compatible("first", "test:third"), Some(true));
        assert_eq!(snapshot.compatible("first", "missing"), None);
    }
}
