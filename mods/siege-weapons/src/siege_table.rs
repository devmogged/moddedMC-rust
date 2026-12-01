//! Release 0.2.5 table recipes and saved crafting state.
use std::collections::BTreeMap;

use fastnbt::Value;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Product {
    Catapult,
    Ballista,
    Bolt,
    Cluster,
    FirePot,
    ExplosionPot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recipe {
    pub ticks: u32,
    pub materials: &'static [(&'static str, u32)],
    pub amount: u32,
}

impl Product {
    pub const ALL: [Self; 6] = [
        Self::Catapult,
        Self::Ballista,
        Self::Bolt,
        Self::Cluster,
        Self::FirePot,
        Self::ExplosionPot,
    ];

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub const fn recipe(self) -> Recipe {
        let (ticks, amount, materials): (_, _, &[_]) = match self {
            Self::Catapult => (
                8500,
                1,
                &[
                    ("minecraft:oak_log", 16),
                    ("minecraft:oak_planks", 64),
                    ("minecraft:string", 32),
                    ("minecraft:leather", 16),
                    ("minecraft:lead", 4),
                    ("minecraft:iron_ingot", 16),
                    ("minecraft:iron_nugget", 8),
                ],
            ),
            Self::Ballista => (
                4000,
                1,
                &[
                    ("minecraft:oak_planks", 16),
                    ("minecraft:string", 16),
                    ("minecraft:lead", 4),
                    ("minecraft:iron_ingot", 16),
                    ("minecraft:iron_nugget", 8),
                ],
            ),
            Self::Bolt => (
                30,
                3,
                &[
                    ("minecraft:oak_planks", 3),
                    ("minecraft:feather", 1),
                    ("minecraft:iron_ingot", 1),
                ],
            ),
            Self::Cluster => (10, 1, &[("minecraft:cobblestone", 1)]),
            Self::FirePot => (
                30,
                1,
                &[
                    ("minecraft:decorated_pot", 1),
                    ("minecraft:gunpowder", 1),
                    ("minecraft:wheat", 3),
                    ("minecraft:fire_charge", 1),
                ],
            ),
            Self::ExplosionPot => (
                30,
                1,
                &[
                    ("minecraft:decorated_pot", 1),
                    ("minecraft:gunpowder", 5),
                    ("minecraft:sand", 4),
                ],
            ),
        };
        Recipe {
            ticks,
            materials,
            amount,
        }
    }
}

/// A fully planned debit; the caller must commit every preimage together with
/// the table's new NBT. Missing ingredients never produce a partial plan.
#[derive(Debug, PartialEq, Eq)]
pub struct Debit {
    pub slot: u32,
    pub before: Vec<u8>,
    pub after: Vec<u8>,
}

pub fn plan_debit(product: Product, slots: &[Option<Vec<u8>>]) -> Option<Vec<Debit>> {
    let mut needed: BTreeMap<_, _> = product.recipe().materials.iter().copied().collect();
    let mut edits = Vec::new();
    for (slot, before) in slots.iter().take(36).enumerate() {
        let Some(before) = before else { continue };
        let mut tag: BTreeMap<String, Value> = fastnbt::from_bytes(before).ok()?;
        let Some(Value::String(id)) = tag.get("id") else {
            return None;
        };
        let Some(remaining) = needed.get_mut(id.as_str()) else {
            continue;
        };
        if *remaining == 0 {
            continue;
        }
        let Some(Value::Int(count)) = tag.get_mut("count") else {
            return None;
        };
        let available = u32::try_from(*count).ok().filter(|n| *n > 0)?;
        let consumed = available.min(*remaining);
        *remaining -= consumed;
        *count -= consumed as i32;
        let after = if *count == 0 {
            Vec::new()
        } else {
            fastnbt::to_bytes(&tag).ok()?
        };
        edits.push(Debit {
            slot: slot as u32,
            before: before.clone(),
            after,
        });
    }
    needed.values().all(|&n| n == 0).then_some(edits)
}

/// Progress advances only while the table's chunk is loaded. A completed
/// job stays pending until a host transaction actually delivers its output.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    product: Product,
    progress: u32,
}

impl Job {
    pub fn start(product: Product) -> Self {
        Self {
            product,
            progress: 1,
        }
    }

    pub fn product(self) -> Product {
        self.product
    }

    pub fn progress(self) -> u32 {
        self.progress
    }

    pub fn valid(self) -> bool {
        (1..=self.product.recipe().ticks).contains(&self.progress)
    }

    pub fn tick(&mut self) -> bool {
        let finish = self.product.recipe().ticks;
        self.progress = self.progress.saturating_add(1).min(finish);
        self.progress == finish
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(id: &str, count: i32) -> Vec<u8> {
        fastnbt::to_bytes(&BTreeMap::from([
            ("id", Value::String(id.into())),
            ("count", Value::Int(count)),
            ("components", Value::Compound(Default::default())),
        ]))
        .unwrap()
    }

    #[test]
    fn source_menu_has_six_products_and_exact_durations() {
        assert_eq!(
            Product::ALL.map(|p| p.recipe().ticks),
            [8500, 4000, 30, 10, 30, 30]
        );
        assert_eq!(Product::from_index(6), None);
        assert_eq!(Product::Bolt.recipe().amount, 3);
        assert_eq!(
            Product::Cluster.recipe().materials,
            &[("minecraft:cobblestone", 1)]
        );
        assert_eq!(
            Product::FirePot.recipe().materials[0],
            ("minecraft:decorated_pot", 1)
        );
    }

    #[test]
    fn split_debit_preserves_components_and_never_uses_offhand() {
        let mut slots = vec![None; 41];
        slots[0] = Some(stack("minecraft:oak_planks", 1));
        slots[9] = Some(stack("minecraft:oak_planks", 5));
        slots[10] = Some(stack("minecraft:iron_ingot", 1));
        slots[40] = Some(stack("minecraft:feather", 1));
        assert!(plan_debit(Product::Bolt, &slots).is_none());
        slots[11] = slots[40].take();
        let edits = plan_debit(Product::Bolt, &slots).unwrap();
        assert_eq!(
            edits.iter().map(|e| e.slot).collect::<Vec<_>>(),
            [0, 9, 10, 11]
        );
        assert!(edits[0].after.is_empty());
        let tag: BTreeMap<String, Value> = fastnbt::from_bytes(&edits[1].after).unwrap();
        assert_eq!(tag["count"], Value::Int(3));
        assert!(tag.contains_key("components"));
        assert!(edits[2].after.is_empty() && edits[3].after.is_empty());
    }

    #[test]
    fn saved_job_resumes_and_completion_is_retryable() {
        let mut job = Job::start(Product::Cluster);
        for _ in 0..4 {
            assert!(!job.tick());
        }
        let bytes = fastnbt::to_bytes(&job).unwrap();
        let mut restored: Job = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(job, restored);
        assert!(restored.valid());
        for _ in 0..4 {
            assert!(!restored.tick());
        }
        assert!(restored.tick());
        assert!(restored.tick());
        assert_eq!(restored.progress(), 10);
    }
}
