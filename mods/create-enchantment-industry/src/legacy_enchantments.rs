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
    let settings = crate::processing_config::settings();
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
            let extension = if special {
                settings.extension(enchant, false).min(255 - e.max)
            } else {
                0
            };
            let level = available_level(adjusted, e.min, e.max, extension, |l| cost_at(e, l))?;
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
fn cost_at(enchantment: &Enchantment, level: i32) -> (i32, i32) {
    let index = (level - 1) as usize;
    if let Some(&cost) = enchantment.costs.get(index) {
        return cost;
    }
    // The release's vanilla cost windows are linear; the captured table
    // includes one level past the ordinary cap to establish both slopes.
    let last = enchantment.costs[enchantment.costs.len() - 1];
    let previous = enchantment.costs[enchantment.costs.len() - 2];
    let steps = (index + 1 - enchantment.costs.len()) as i32;
    (
        last.0
            .wrapping_add((last.0 - previous.0).wrapping_mul(steps)),
        last.1
            .wrapping_add((last.1 - previous.1).wrapping_mul(steps)),
    )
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
            let level = e.max.min(crate::processing_config::settings().curse_max);
            Some(Candidate {
                id: enchant,
                level,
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
    if !(1..=255).contains(&level) {
        return None;
    }
    let (min_cost, max_cost) = cost_at(e, level);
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
pub(crate) fn test_registry(item: &str) -> std::sync::Arc<[moddedmc_api::enchantments::Entry]> {
    use moddedmc_api::{
        abi::{ENCHANTMENT_CURSE, ENCHANTMENT_SUPPORTED, EnchantmentMetadata},
        enchantments::Entry,
    };
    let mut entries: Vec<_> = REGISTRY
        .0
        .iter()
        .map(|(&id, e)| {
            let (min, max) = cost_at(e, 1);
            let (min2, max2) = cost_at(e, 2);
            let native = native_id(id);
            Entry {
                metadata: EnchantmentMetadata {
                    min_level: e.min,
                    max_level: e.max,
                    weight: e.weight,
                    anvil_cost: e.anvil,
                    min_cost_base: min,
                    min_cost_per_level: min2 - min,
                    max_cost_base: max,
                    max_cost_per_level: max2 - max,
                    flags: (if id.ends_with("_curse") {
                        ENCHANTMENT_CURSE
                    } else {
                        0
                    }) | (if item == "minecraft:book" || supports(item, &native) {
                        ENCHANTMENT_SUPPORTED
                    } else {
                        0
                    }),
                },
                exclusive: e
                    .conflicts
                    .iter()
                    .filter(|id| !id.is_empty())
                    .map(|id| native_id(id))
                    .collect(),
                id: native,
            }
        })
        .collect();
    entries.sort_by_key(|e| registry_order(&e.id).unwrap_or(usize::MAX));
    entries.into()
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
