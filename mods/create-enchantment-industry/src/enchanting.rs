//! Fabric CEI 2.5.4 selection and pricing, independent of registry transport.
//! The caller supplies candidates in released tag/registry order, effective
//! cost curves, compatibility, and the per-enchantment processing multipliers.

use crate::experience::get_experience_for_next_level;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Candidate<'a> {
    pub id: &'a str,
    pub level: i32,
    pub weight: i32,
    pub anvil_cost: i32,
}

/// Highest level whose inclusive cost window contains the adjusted level.
pub fn available_level(
    adjusted: i32,
    minimum: i32,
    maximum: i32,
    extension: i32,
    cost: impl Fn(i32) -> (i32, i32),
) -> Option<i32> {
    let maximum = maximum.checked_add(extension)?;
    if minimum < 1 || maximum < minimum || maximum > 255 {
        return None;
    }
    (minimum..=maximum).rev().find(|&level| {
        let (min, max) = cost(level);
        (min..=max).contains(&adjusted)
    })
}

fn java_round(value: f32) -> i32 {
    (f64::from(value) + 0.5).floor() as i32
}

pub fn adjusted_level(level: i32, enchantability: i32) -> i32 {
    let level = if enchantability > 0 {
        level.wrapping_add(1 + enchantability / 4)
    } else {
        level
    };
    java_round(level as f32 + level as f32 * 0.15).max(1)
}

/// Minecraft 1.20.1 RandomSource.create(seed) uses the legacy 48-bit LCG.
pub struct LegacyRandom(u64);

impl LegacyRandom {
    const MASK: u64 = (1 << 48) - 1;
    pub fn new(seed: i64) -> Self {
        Self((seed as u64 ^ 0x5deece66d) & Self::MASK)
    }
    fn bits(&mut self, bits: u32) -> u32 {
        self.0 = self.0.wrapping_mul(0x5deece66d).wrapping_add(11) & Self::MASK;
        (self.0 >> (48 - bits)) as u32
    }
    pub fn bounded(&mut self, bound: i32) -> i32 {
        assert!(bound > 0);
        if bound & (bound - 1) == 0 {
            return ((i64::from(bound) * i64::from(self.bits(31))) >> 31) as i32;
        }
        loop {
            let bits = self.bits(31) as i32;
            let value = bits % bound;
            if bits.wrapping_sub(value).wrapping_add(bound - 1) >= 0 {
                return value;
            }
        }
    }
    pub fn float(&mut self) -> f32 {
        self.bits(24) as f32 / (1 << 24) as f32
    }
}

fn weighted<'a>(rng: &mut LegacyRandom, pool: &[Candidate<'a>]) -> Option<Candidate<'a>> {
    let total = pool.iter().try_fold(0i32, |sum, candidate| {
        if candidate.weight < 0 {
            None
        } else {
            sum.checked_add(candidate.weight)
        }
    })?;
    if total == 0 {
        return None;
    }
    let mut roll = rng.bounded(total);
    for &candidate in pool {
        roll -= candidate.weight;
        if roll < 0 {
            return Some(candidate);
        }
    }
    None
}

/// Released weighted selection. Filtering against the newest choice mutates
/// the remaining pool, so compatibility with earlier choices is retained.
pub fn select<'a>(
    rng: &mut LegacyRandom,
    mut level: i32,
    candidates: &[Candidate<'a>],
    ignore_compatibility: bool,
    compatible: impl Fn(&str, &str) -> bool,
) -> Vec<Candidate<'a>> {
    let mut pool = candidates.to_vec();
    let mut result = Vec::new();
    if let Some(first) = weighted(rng, &pool) {
        result.push(first);
    }
    while rng.bounded(50) <= level {
        if let Some(last) = result.last() {
            pool.retain(|c| c.id != last.id && (ignore_compatibility || compatible(c.id, last.id)));
        }
        let Some(next) = weighted(rng, &pool) else {
            break;
        };
        result.push(next);
        level /= 2;
    }
    result
}

/// Both book and template processing remove one random choice, not all but one.
pub fn remove_book_choice(rng: &mut LegacyRandom, result: &mut Vec<Candidate<'_>>) {
    if result.len() > 1 {
        result.remove(rng.bounded(result.len() as i32) as usize);
    }
}

pub fn apply_penalty_curses<'a>(
    rng: &mut LegacyRandom,
    result: &mut Vec<Candidate<'a>>,
    curses: &[Candidate<'a>],
    chance: f64,
    count: i32,
    ignore_compatibility: bool,
    compatible: impl Fn(&str, &str) -> bool,
) {
    if chance <= 0. || count <= 0 || curses.is_empty() {
        return;
    }
    for _ in 0..count {
        if f64::from(rng.float()) >= chance {
            continue;
        }
        let pool: Vec<_> = curses
            .iter()
            .copied()
            .filter(|c| {
                result.iter().all(|selected| {
                    c.id != selected.id && (ignore_compatibility || compatible(c.id, selected.id))
                })
            })
            .collect();
        let Some(next) = weighted(rng, &pool) else {
            return;
        };
        result.push(next);
    }
}

/// EnchantingBehaviour's base charge and EnchantmentProcessingRules' weighted
/// multiplier. The selected results take precedence over preview candidates.
pub fn experience_cost(
    level: i32,
    candidates: &[Candidate<'_>],
    selected: &[Candidate<'_>],
    multiplier: impl Fn(&str) -> f32,
) -> i32 {
    if candidates.is_empty() || !(1..=255).contains(&level) {
        return 0;
    }
    let base: i32 = (0..(level + 9) / 10)
        .map(|i| get_experience_for_next_level(level - i))
        .sum();
    let priced = if selected.is_empty() {
        candidates
    } else {
        selected
    };
    let mut total_weight = 0i32;
    let mut weighted = 0f32;
    for candidate in priced {
        let weight = candidate.anvil_cost.wrapping_mul(candidate.level.max(1));
        total_weight = total_weight.wrapping_add(weight);
        weighted += weight as f32 * multiplier(candidate.id);
    }
    let factor = if total_weight == 0 {
        1.
    } else {
        weighted / total_weight as f32
    };
    java_round(base as f32 * factor).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: Candidate<'static> = Candidate {
        id: "a",
        level: 2,
        weight: 10,
        anvil_cost: 1,
    };
    const B: Candidate<'static> = Candidate {
        id: "b",
        level: 3,
        weight: 5,
        anvil_cost: 2,
    };
    const C: Candidate<'static> = Candidate {
        id: "c",
        level: 1,
        weight: 1,
        anvil_cost: 8,
    };

    #[test]
    fn java_seed_and_cost_windows() {
        let mut rng = LegacyRandom::new(0);
        assert_eq!(rng.bounded(100), 60);
        assert_eq!(rng.bounded(100), 48);
        assert_eq!(rng.bounded(100), 29);
        assert_eq!(adjusted_level(30, 10), 38);
        assert_eq!(adjusted_level(0, 0), 1);
        let costs = |level| (1 + (level - 1) * 10, 51 + (level - 1) * 10);
        assert_eq!(available_level(51, 1, 5, 0, costs), Some(5));
        assert_eq!(available_level(51, 1, 5, 1, costs), Some(6));
        assert_eq!(available_level(0, 1, 5, 0, costs), None);
    }

    #[test]
    fn seeded_selection_never_duplicates_and_respects_compatibility() {
        for seed in 0..100 {
            let mut rng = LegacyRandom::new(seed);
            let result = select(&mut rng, 100, &[A, B, C], false, |a, b| {
                !matches!((a, b), ("a", "b") | ("b", "a"))
            });
            assert!(!result.is_empty());
            assert!(!(result.contains(&A) && result.contains(&B)));
            for (i, choice) in result.iter().enumerate() {
                assert!(!result[..i].contains(choice));
            }
        }
        let mut result = vec![A, B, C];
        remove_book_choice(&mut LegacyRandom::new(0), &mut result);
        assert_eq!(result, vec![B, C]);
    }

    #[test]
    fn curse_and_weighted_cost() {
        let mut result = vec![A];
        apply_penalty_curses(
            &mut LegacyRandom::new(0),
            &mut result,
            &[A, B, C],
            1.,
            3,
            false,
            |_, _| true,
        );
        assert_eq!(result.len(), 3);
        assert_eq!(experience_cost(30, &[A, B], &[A], |_| 1.), 321);
        assert_eq!(
            experience_cost(10, &[A, B], &[A, B], |id| if id == "a" { 1. } else { 2. }),
            47
        );
        assert_eq!(experience_cost(30, &[], &[], |_| 1.), 0);
    }
}
