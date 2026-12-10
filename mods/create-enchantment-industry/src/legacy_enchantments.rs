//! Pure test fixture extracted from the verified 1.20.1 executable registry.
//! Runtime selection requires the effective host registry.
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
pub fn test_enchantability(id: &str) -> Option<i32> {
    let item = REGISTRY.1.get(id.strip_prefix("minecraft:")?)?;
    Some(if item.enchantable {
        item.enchantability
    } else {
        0
    })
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
pub fn compatible(a: &str, b: &str) -> bool {
    REGISTRY.0.get(a).is_some_and(|e| !e.conflicts.contains(&b))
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


