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

pub(crate) fn storage_type(storage: &Storage) -> &'static str {
    match storage.family {
        Family::Barrel if storage.is_limited() => "limited_barrel",
        Family::Barrel => "barrel",
        Family::Chest => "chest",
        Family::Shulker => "shulker_box",
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use fastnbt::Value;

    fn upgrade(path: &str) -> Option<Compound> {
        Some(Compound::from([(
            "id".into(),
            Value::String(format!("sophisticatedstorage:{path}")),
        )]))
    }

    #[test]
    fn individual_and_group_limits_are_independent_and_replace_defaults() {
        let limits = Limits::parse(br#"{"maxUpgradesPerStorage":["barrel|magnet_upgrade|1","barrel|void_upgrade|0","barrel|stack_upgrades|1","tank|magnet_upgrade|2"]}"#).unwrap();
        let slots = [
            upgrade("magnet_upgrade"),
            upgrade("stack_upgrade_tier_1"),
            None,
        ];
        assert_eq!(
            limits.remaining("barrel", slots[0].as_ref().unwrap(), &slots),
            0
        );
        assert_eq!(
            limits.remaining(
                "barrel",
                upgrade("advanced_magnet_upgrade").as_ref().unwrap(),
                &slots
            ),
            usize::MAX
        );
        assert_eq!(
            limits.remaining("barrel", upgrade("void_upgrade").as_ref().unwrap(), &slots),
            0
        );
        assert_eq!(
            limits.remaining(
                "barrel",
                upgrade("stack_downgrade_tier_1").as_ref().unwrap(),
                &slots
            ),
            0
        );
        assert_eq!(
            limits.remaining("tank", slots[0].as_ref().unwrap(), &slots),
            1
        );
        assert_eq!(limits.limit("chest", STACK_GROUP), usize::MAX);
        assert_eq!(Limits::default().limit("chest", STACK_GROUP), 2);
        assert_eq!(
            Limits::default().limit("limited_barrel", STACK_GROUP),
            usize::MAX
        );
    }

    #[test]
    fn reductions_do_not_strand_old_upgrades_and_swaps_respect_item_caps() {
        let limits = Limits::parse(br#"{"maxUpgradesPerStorage":["barrel|stack_upgrades|1","barrel|stack_upgrade_tier_2|0"]}"#).unwrap();
        let before = [
            upgrade("stack_upgrade_tier_1"),
            upgrade("stack_upgrade_tier_1"),
            None,
        ];
        assert!(limits.allows_transition("barrel", &before, &[before[0].clone(), None, None]));
        assert!(limits.allows_transition(
            "barrel",
            &before,
            &[before[0].clone(), upgrade("stack_upgrade_tier_3"), None]
        ));
        assert!(!limits.allows_transition(
            "barrel",
            &before,
            &[before[0].clone(), upgrade("stack_upgrade_tier_2"), None]
        ));
        assert!(!limits.allows_transition(
            "barrel",
            &before,
            &[
                before[0].clone(),
                before[1].clone(),
                upgrade("stack_upgrade_tier_3")
            ]
        ));
        for invalid in [
            "barrel|stack_upgrades|-1",
            "barrel|stack_upgrades|2147483648",
            "barrel|a:b|1",
            "barrel|x|1|2",
        ] {
            assert!(
                Limits::parse(format!(r#"{{"maxUpgradesPerStorage":["{invalid}"]}}"#).as_bytes())
                    .is_none()
            );
        }
    }
}
