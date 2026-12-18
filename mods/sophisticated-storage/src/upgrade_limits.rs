//! Admission limits for individual upgrade items and shared upgrade groups.
use std::{collections::HashMap, sync::OnceLock};

use crate::{
    blocks::{Family, Storage},
    filters,
    inventory::Compound,
    stack_upgrades,
};

const STACK_GROUP: &str = "stack_upgrades";
type Slots = [Option<Compound>];

struct Limits(HashMap<String, HashMap<String, usize>>);

impl Default for Limits {
    fn default() -> Self {
        let mut limits = Self(HashMap::new());
        for storage in ["chest", "barrel", "shulker_box", "limited_barrel"] {
            let entries = limits.0.entry(storage.into()).or_default();
            if storage != "limited_barrel" {
                entries.insert(STACK_GROUP.into(), 2);
            }
            entries.insert("furnace_upgrades".into(), 1);
            entries.insert("jukebox_upgrades".into(), 1);
        }
        limits
    }
}

impl Limits {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let Some(entries) = json.as_object()?.get("maxUpgradesPerStorage") else {
            return Some(Self::default());
        };
        let mut limits = Self(HashMap::new());
        for entry in entries.as_array()? {
            let mut parts = entry.as_str()?.split('|');
            let (storage, key, number) = (parts.next()?, parts.next()?, parts.next()?);
            let base_char = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_';
            if parts.next().is_some()
                || storage.is_empty()
                || !storage.bytes().all(base_char)
                || key.is_empty()
                || !key.bytes().all(|b| base_char(b) || b"/.-".contains(&b))
                || number.is_empty()
                || !number.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
            let limit = number.parse::<i32>().ok()? as usize;
            limits
                .0
                .entry(storage.into())
                .or_default()
                .insert(key.into(), limit);
        }
        Some(limits)
    }

    fn limit(&self, storage: &str, key: &str) -> usize {
        self.0
            .get(storage)
            .and_then(|entries| entries.get(key))
            .copied()
            .unwrap_or(usize::MAX)
    }

    fn remaining(&self, storage: &str, item: &Compound, slots: &Slots) -> usize {
        let Some(key) = item_key(item) else { return 0 };
        let item_limit = self
            .limit(storage, key)
            .saturating_sub(item_count(slots, key));
        group(item).map_or(item_limit, |group| {
            item_limit.min(
                self.limit(storage, group)
                    .saturating_sub(group_count(slots, group)),
            )
        })
    }

    fn allows_transition(&self, storage: &str, before: &Slots, after: &Slots) -> bool {
        after.iter().flatten().all(|item| {
            let Some(key) = item_key(item) else {
                return false;
            };
            // Changing configuration must not discard existing upgrades or
            // prevent removing them. Only increases consume an admission limit.
            item_count(after, key) <= self.limit(storage, key).max(item_count(before, key))
                && group(item).is_none_or(|group| {
                    group_count(after, group)
                        <= self.limit(storage, group).max(group_count(before, group))
                })
        })
    }
}

fn item_key(item: &Compound) -> Option<&str> {
    filters::item_id(item)?
        .split_once(':')
        .map(|(_, path)| path)
}

fn group(item: &Compound) -> Option<&'static str> {
    if stack_upgrades::factor(item).is_some() {
        return Some(STACK_GROUP);
    }
    if crate::jukebox::Tier::of(filters::item_id(item)?).is_some() {
        return Some("jukebox_upgrades");
    }
    filters::item_id(item)
        .filter(|id| crate::cooking::kind(id).is_some())
        .map(|_| "furnace_upgrades")
}

fn item_count(slots: &Slots, key: &str) -> usize {
    slots
        .iter()
        .flatten()
        .filter(|item| item_key(item) == Some(key))
        .count()
}

fn group_count(slots: &Slots, key: &str) -> usize {
    slots
        .iter()
        .flatten()
        .filter(|item| group(item) == Some(key))
        .count()
}

static LIMITS: OnceLock<Limits> = OnceLock::new();

pub(crate) fn configure() {
    LIMITS.get_or_init(|| {
        match std::fs::read(moddedmc_api::data_dir().join("upgrade-limits.json")) {
            Ok(bytes) => Limits::parse(&bytes).unwrap_or_else(|| {
                moddedmc_api::warn("Storage: invalid upgrade-limits.json; using release defaults");
                Limits::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Limits::default(),
            Err(_) => {
                moddedmc_api::warn(
                    "Storage: cannot read upgrade-limits.json; using release defaults",
                );
                Limits::default()
            }
        }
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Barrel,
    Limited,
    Chest,
    Shulker,
    Tank,
}

impl Kind {
    pub(crate) fn of(storage: &Storage) -> Self {
        match storage.family {
            Family::Barrel if storage.is_limited() => Self::Limited,
            Family::Barrel => Self::Barrel,
            Family::Chest => Self::Chest,
            Family::Shulker => Self::Shulker,
        }
    }

    pub(crate) fn decode(index: u8) -> Option<Self> {
        [
            Self::Barrel,
            Self::Limited,
            Self::Chest,
            Self::Shulker,
            Self::Tank,
        ]
        .get(usize::from(index))
        .copied()
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Barrel => "barrel",
            Self::Limited => "limited_barrel",
            Self::Chest => "chest",
            Self::Shulker => "shulker_box",
            Self::Tank => "tank",
        }
    }
}

pub(crate) fn destinations(context: &[u8], source: &[u8], slots: &[Option<&[u8]>]) -> u64 {
    let Some(view) = crate::View::decode(context) else {
        return 0;
    };
    let Some(upgrades) = slots.get(view.upgrade_range()) else {
        return 0;
    };
    let Some(source) = crate::inventory::decode_stack(source) else {
        return 0;
    };
    let Some(installed) = stack_upgrades::decode_slots(upgrades.iter().copied()) else {
        return 0;
    };
    // A physical upgrade consumes one empty slot. Do not restrict ordinary storage.
    let items = (1 << view.upgrade_start) - 1;
    view.upgrade_range()
        .filter(|&slot| slots[slot].is_none())
        .take(remaining(view.kind.name(), &source, &installed))
        .fold(items, |mask, slot| mask | (1 << slot))
}

pub(crate) fn remaining(storage: &str, item: &Compound, slots: &Slots) -> usize {
    LIMITS
        .get_or_init(Limits::default)
        .remaining(storage, item, slots)
}

pub(crate) fn allows_transition(storage: &str, before: &Slots, after: &Slots) -> bool {
    LIMITS
        .get_or_init(Limits::default)
        .allows_transition(storage, before, after)
}
