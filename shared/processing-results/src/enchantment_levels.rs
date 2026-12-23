//! Borrowed enchantment component levels for actual native or retained stacks.
//! The port still chooses which component to consume and owns payment, target admission and caps.
use crate::ItemTemplate;
use fastnbt::Value;

pub const APPLIED: &str = "minecraft:enchantments";
pub const STORED: &str = "minecraft:stored_enchantments";
pub const MAX_NATIVE_LEVEL: i32 = 255;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// The 26.3 host supplies a flat compound of Ints.
    Native,
    /// Retained stacks also support the old levels wrapper and integral NBT tags.
    Retained,
}

#[derive(Clone, Copy)]
pub struct Levels<'a> {
    entries: &'a ItemTemplate,
    format: Format,
}

impl<'a> Levels<'a> {
    pub fn read(value: &'a Value, format: Format) -> Option<Self> {
        let Value::Compound(entries) = value else {
            return None;
        };
        let mut entries = entries;
        if format == Format::Retained
            && let Some(wrapped) = entries.get("levels")
        {
            if entries
                .keys()
                .any(|key| key != "levels" && key != "show_in_tooltip")
            {
                return None;
            }
            let Value::Compound(levels) = wrapped else {
                return None;
            };
            entries = levels;
        }
        Some(Self { entries, format })
    }

    /// Looks only at the requested patch. Absent and removed components are not aliases
    /// for stored/applied enchantments and cannot supply an input.
    pub fn from_stack(stack: &'a ItemTemplate, key: &str, format: Format) -> Option<Self> {
        let removed = match key {
            APPLIED => "!minecraft:enchantments",
            STORED => "!minecraft:stored_enchantments",
            _ => return None,
        };
        let Value::Compound(components) = stack.get("components")? else {
            return None;
        };
        if components.contains_key(removed) {
            return None;
        }
        Self::read(components.get(key)?, format)
    }

    pub fn level(self, id: &str) -> Option<i32> {
        match self.entries.get(id)? {
            Value::Int(level) => Some(*level),
            Value::Byte(level) if self.format == Format::Retained => Some(i32::from(*level)),
            Value::Short(level) if self.format == Format::Retained => Some(i32::from(*level)),
            _ => None,
        }
    }

    /// Borrow a whole native map only if every selected level can be charged. Unknown registry
    /// entries, empty maps and their ordering still belong to the individual machine.
    pub fn positive_native(self, max: i32) -> Option<&'a ItemTemplate> {
        (self.format == Format::Native
            && self
                .entries
                .values()
                .all(|value| matches!(value, Value::Int(level) if (1..=max).contains(level))))
        .then_some(self.entries)
    }
}
