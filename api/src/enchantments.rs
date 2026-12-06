//! Effective enchantment registry, including datapack definitions and native admission.

use std::ffi::c_void;

use crate::{InterfacePrefix, InterfaceUnavailable, RegistrationError, Registry, abi};
use std::mem::offset_of;

pub use abi::EnchantmentMetadata;

#[derive(Clone, Copy)]
pub struct Enchantments(InterfacePrefix<abi::EnchantmentsV1>);

pub fn require() -> Result<Enchantments, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:enchantments v1.
    unsafe {
        InterfacePrefix::require(
            abi::ENCHANTMENTS,
            1,
            offset_of!(abi::EnchantmentsV1, add_enchantment_support),
        )
    }
    .map(Enchantments)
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
    /// Require the appended admission registration operation at startup.
    pub fn require_admission(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EnchantmentsV1, add_enchantment_support))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::ENCHANTMENTS,
                version: 1,
            })
    }

    /// Add admission for an item already staged by this mod. Primary implies supported.
    pub fn add_enchantment_support(
        self,
        registry: &mut Registry<'_>,
        enchantment: &str,
        item: &str,
        primary: bool,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(offset_of!(abi::EnchantmentsV1, add_enchantment_support))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the field is size-checked and registration and strings live for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).add_enchantment_support).read())(
                registry.reg,
                enchantment.into(),
                item.into(),
                primary,
            )
        })
    }

    pub fn require_tag_rules(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EnchantmentsV1, add_enchantment_tag_rule))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::ENCHANTMENTS,
                version: 1,
            })
    }

    /// For this mod's staged item, add admission from the effective item tag
    /// formed by appending the enchantment path to the namespaced tag prefix.
    /// Set supported_as_primary to also accept supported-only items at the enchanting table.
    pub fn add_enchantment_tag_rule(
        self,
        registry: &mut Registry<'_>,
        item: &str,
        namespace: &str,
        tag_prefix: &str,
        supported_as_primary: bool,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(offset_of!(abi::EnchantmentsV1, add_enchantment_tag_rule))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the field is size-checked and all inputs are borrowed for registration.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).add_enchantment_tag_rule).read())(
                registry.reg,
                item.into(),
                namespace.into(),
                tag_prefix.into(),
                supported_as_primary,
            )
        })
    }

    /// Copy the registry and resolved exclusivity sets. Pass an item ID to also
    /// evaluate supported/primary predicates (plain books are eligible for either).
    /// None is returned when the host cannot produce a complete snapshot.
    pub fn snapshot(self, item: Option<&str>) -> Option<Snapshot> {
        let mut entries = Vec::new();
        // SAFETY: the host borrows the item and context only for this call.
        unsafe {
            ((&raw const (*self.0.ptr).snapshot).read())(
                item.unwrap_or_default().into(),
                (&raw mut entries).cast(),
                visit,
            )
        }
        .then_some(Snapshot { entries })
    }

    /// Generate a stack using the host's cost-based enchantment selector.
    /// The input stack is untouched. None denotes an unavailable tag or host.
    pub fn apply_tagged(self, stack: &[u8], tag: &str, cost: i32) -> Option<Vec<u8>> {
        if !(1..=255).contains(&cost) || stack.is_empty() || stack.len() > abi::MAX_STACK_BYTES {
            return None;
        }
        let api = self.0.upto(offset_of!(abi::EnchantmentsV1, apply_tagged))?;
        let mut out = Vec::new();
        // SAFETY: the size-checked field, inputs and output are live for the call.
        unsafe {
            ((&raw const (*api).apply_tagged).read())(
                abi::Str::new(stack),
                tag.into(),
                cost,
                crate::content::sink(&mut out),
            )
        }
        .then_some(out)
    }

    /// Default item enchantability. None means an unknown item ID.
    pub fn item_enchantability(self, item: &str) -> Option<i32> {
        // SAFETY: the host borrows the item ID only for this call.
        let value = unsafe { ((&raw const (*self.0.ptr).item_enchantability).read())(item.into()) };
        (value >= 0).then_some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admission_requires_appended_field() {
        let old = Enchantments(InterfacePrefix {
            ptr: std::ptr::null(),
            size: offset_of!(abi::EnchantmentsV1, add_enchantment_support),
        });
        assert!(old.require_admission().is_err());
        let current = Enchantments(InterfacePrefix {
            ptr: std::ptr::null(),
            size: size_of::<abi::EnchantmentsV1>(),
        });
        assert!(current.require_admission().is_ok());
    }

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
