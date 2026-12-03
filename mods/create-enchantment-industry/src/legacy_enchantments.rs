//! Immutable legacy vanilla fallback while the effective registry API is pending.
//! Data extracted by querying the verified 1.20.1 executable registry.
use crate::enchanting::{Candidate, adjusted_level, available_level};
use std::{collections::HashMap, sync::LazyLock};

struct Enchantment {
    min: i32,
    max: i32,
    weight: i32,
    anvil: i32,
    costs: Vec<(i32, i32)>,
    conflicts: Vec<&'static str>,
}
struct Item {
    enchantability: i32,
    enchantable: bool,
    supported: Vec<&'static str>,
}
type Registry = (
    HashMap<&'static str, Enchantment>,
    HashMap<&'static str, Item>,
);
static REGISTRY: LazyLock<Registry> = LazyLock::new(|| {
    let mut enchantments = HashMap::new();
    let mut items = HashMap::new();
    for line in include_str!("legacy_enchantments.tsv")
        .lines()
        .filter(|s| !s.starts_with('#'))
    {
        let fields: Vec<_> = line.split('\t').collect();
        let number = |i: usize| fields[i].parse::<i32>().expect("verified legacy data");
        match fields[0] {
            "E" => {
                enchantments.insert(
                    fields[1],
                    Enchantment {
                        min: number(2),
                        max: number(3),
                        weight: number(4),
                        anvil: number(5),
                        costs: fields[6]
                            .split(',')
                            .map(|s| {
                                let (min, max) = s.split_once(':').unwrap();
                                (min.parse().unwrap(), max.parse().unwrap())
                            })
                            .collect(),
                        conflicts: fields[7].split(',').collect(),
                    },
                );
            }
            "I" => {
                items.insert(
                    fields[1],
                    Item {
                        enchantability: number(2),
                        enchantable: number(3) == 1,
                        supported: fields
                            .get(4)
                            .map_or_else(Vec::new, |field| field.split(',').collect()),
                    },
                );
            }
            _ => unreachable!("verified legacy data"),
        }
    }
    (enchantments, items)
});

// Fabric 2.5.4 normal tag order, with absent Create/Zenith registrations omitted.
const NORMAL: &[&str] = &[
    "aqua_affinity",
    "bane_of_arthropods",
    "blast_protection",
    "channeling",
    "depth_strider",
    "efficiency",
    "feather_falling",
    "fire_aspect",
    "fire_protection",
    "flame",
    "fortune",
    "impaling",
    "infinity",
    "knockback",
    "looting",
    "loyalty",
    "luck_of_the_sea",
    "lure",
    "multishot",
    "piercing",
    "power",
    "projectile_protection",
    "protection",
    "punch",
    "quick_charge",
    "respiration",
    "riptide",
    "sharpness",
    "silk_touch",
    "smite",
    "sweeping",
    "thorns",
    "unbreaking",
];
pub fn enchantable(id: &str) -> bool {
    id.strip_prefix("minecraft:")
        .and_then(|id| REGISTRY.1.get(id))
        .is_some_and(|i| i.enchantable)
}
pub fn available_mode(
    id: &str,
    level: i32,
    special: bool,
) -> Option<(i32, Vec<Candidate<'static>>)> {
    let id = id.strip_prefix("minecraft:")?;
    let item = REGISTRY.1.get(id)?;
    let adjusted = adjusted_level(level, item.enchantability);
    let candidates = NORMAL
        .iter()
        .chain(
            ["frost_walker", "mending", "soul_speed", "swift_sneak"]
                .iter()
                .filter(|_| special),
        )
        .filter_map(|&enchant| {
            if id != "book" && !item.supported.contains(&enchant) {
                return None;
            }
            let e = REGISTRY.0.get(enchant)?;
            // Released defaults extend every level by one except Infinity and Mending.
            let extension = i32::from(special && !matches!(enchant, "infinity" | "mending"));
            let level = available_level(adjusted, e.min, e.max, extension, |l| {
                e.costs[(l - 1) as usize]
            })?;
            Some(Candidate {
                id: enchant,
                level,
                weight: e.weight,
                anvil_cost: e.anvil,
            })
        })
        .collect();
    Some((adjusted, candidates))
}
pub fn penalty_curses(id: &str) -> Vec<Candidate<'static>> {
    let Some((id, item)) = id
        .strip_prefix("minecraft:")
        .and_then(|id| REGISTRY.1.get(id).map(|item| (id, item)))
    else {
        return Vec::new();
    };
    ["binding_curse", "vanishing_curse"]
        .into_iter()
        .filter_map(|enchant| {
            if id != "book" && !item.supported.contains(&enchant) {
                return None;
            }
            let e = REGISTRY.0.get(enchant)?;
            Some(Candidate {
                id: enchant,
                level: 1,
                weight: e.weight,
                anvil_cost: e.anvil,
            })
        })
        .collect()
}
pub fn compatible(a: &str, b: &str) -> bool {
    REGISTRY.0.get(a).is_some_and(|e| !e.conflicts.contains(&b))
}
pub(crate) fn legacy_id(id: &str) -> Option<&str> {
    let id = id.strip_prefix("minecraft:")?;
    let id = if id == "sweeping_edge" {
        "sweeping"
    } else {
        id
    };
    REGISTRY.0.contains_key(id).then_some(id)
}
pub(crate) fn forging_metadata(id: &str) -> Option<(i32, i32)> {
    let e = REGISTRY.0.get(legacy_id(id)?)?;
    Some((e.max, e.anvil))
}
pub(crate) fn classic_metadata(id: &str, level: i32) -> Option<(i32, i32, i32, i32)> {
    let e = REGISTRY.0.get(legacy_id(id)?)?;
    let index = usize::try_from(level.checked_sub(1)?).ok()?;
    let &(min_cost, max_cost) = e.costs.get(index)?;
    Some((e.max, e.weight, min_cost, max_cost))
}
pub(crate) fn supports(item: &str, enchantment: &str) -> bool {
    let Some(enchantment) = legacy_id(enchantment) else {
        return false;
    };
    item.strip_prefix("minecraft:")
        .and_then(|id| REGISTRY.1.get(id))
        .is_some_and(|item| item.supported.contains(&enchantment))
}
pub(crate) fn registry_order(id: &str) -> Option<usize> {
    let id = legacy_id(id)?;
    include_str!("legacy_enchantments.tsv")
        .lines()
        .filter(|line| line.starts_with("E\t"))
        .position(|line| line.split('\t').nth(1) == Some(id))
}
pub fn native_id(id: &str) -> String {
    format!(
        "minecraft:{}",
        if id == "sweeping" {
            "sweeping_edge"
        } else {
            id
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn released_legacy_item_and_cost_windows() {
        assert_eq!(REGISTRY.0.len(), 39);
        assert!(enchantable("minecraft:diamond_pickaxe"));
        assert!(!enchantable("minecraft:compass"));
        let (level, candidates) = available_mode("minecraft:diamond_pickaxe", 30, false).unwrap();
        assert_eq!(level, 38);
        assert!(
            candidates
                .iter()
                .any(|e| e.id == "efficiency" && e.level == 4)
        );
        assert!(!candidates.iter().any(|e| e.id == "mending"));
        assert!(!compatible("silk_touch", "fortune"));
        assert!(compatible("efficiency", "fortune"));
    }
}
