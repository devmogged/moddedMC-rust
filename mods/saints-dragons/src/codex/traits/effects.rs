//! 1.0.0c DragonStatModifiers, DragonEntity and DragonTraitStatProfile.
//! Only use committed rolls. Looking up combat stats must never roll slots,
//! charge a flower or rewrite an archive from a damage callback.
use super::{Archive, Family::*, Id, Slots};
use crate::MOBS;
use moddedmc_api::{content::World, entities::Entity};
use std::{
    collections::HashMap,
    sync::{LazyLock, PoisonError, RwLock},
};

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(crate) struct Bonuses {
    ravager: f64,
    resonance: f64,
    predator: f64,
    tenacious: f32,
}

impl Bonuses {
    fn from_slots(slots: &Slots) -> Self {
        if slots.rolled.len() > 3
            || slots
                .rolled
                .iter()
                .any(|t| !(1..=t.family.max_tier()).contains(&t.tier))
            || slots
                .rolled
                .iter()
                .filter(|t| t.family == Tenacious)
                .count()
                > 1
        {
            return Self::default();
        }
        Self {
            ravager: 0.04 * slots.tier_sum(Ravager),
            resonance: 0.06 * slots.tier_sum(Resonance),
            predator: 0.03 * slots.tier_sum(Predator),
            tenacious: (0.05 * slots.tier_sum(Tenacious)) as f32,
        }
    }

    pub(crate) fn ability(self, damage: f32) -> f32 {
        (f64::from(damage) * (1.0 + self.ravager)) as f32
    }

    /// getConfiguredAbilityDamage returns a float before hunger is applied.
    /// Rounding later can put the next hit on the wrong side of Predator's threshold.
    pub(crate) fn melee(self, base: f32, multiplier: f32) -> f32 {
        self.ability(base) * multiplier
    }

    pub(crate) fn elemental(self, damage: f32) -> f32 {
        (f64::from(damage) * (1.0 + self.ravager) * (1.0 + self.resonance)) as f32
    }

    pub(crate) fn melee_hit(self, target: Entity<'_>, base: f32, multiplier: f32) -> f32 {
        self.physical_hit(target, self.melee(base, multiplier))
    }

    pub(crate) fn physical(self, target: Entity<'_>, damage: f32) -> f32 {
        self.physical_hit(target, self.ability(damage))
    }

    /// Projectiles can carry the already scaled ability damage. Predator
    /// checks the victim's current health at impact, before armor penetration.
    pub(crate) fn physical_hit(self, target: Entity<'_>, damage: f32) -> f32 {
        if self.predator != 0.0
            && let Some(health) = MOBS.get().and_then(|m| m.health(target))
        {
            self.predator_damage(health, damage)
        } else {
            damage
        }
    }

    fn predator_damage(self, (hp, max): (f32, f32), damage: f32) -> f32 {
        if f64::from(hp) < f64::from(max) * 0.30 {
            (f64::from(damage) * (1.0 + self.predator)) as f32
        } else {
            damage
        }
    }

    pub(crate) fn incoming(self, (hp, max): (f32, f32), damage: f32, bypass: bool) -> f32 {
        if !bypass && hp > 0.0 && hp <= max * 0.25 {
            damage * (1.0 - self.tenacious)
        } else {
            damage
        }
    }
}

// One lookup per hit, without decoding every dragon's slots on each attack.
// Save-global writes invalidate every dimension. Don't hold this lock across
// calls into the host or publish a snapshot overtaken by a committed reroll.
#[derive(Default)]
struct Index {
    revision: u64,
    worlds: HashMap<usize, HashMap<Id, Bonuses>>,
}

static INDEX: LazyLock<RwLock<Index>> = LazyLock::new(RwLock::default);

pub(super) fn invalidate() {
    let mut index = INDEX.write().unwrap_or_else(PoisonError::into_inner);
    index.revision = index.revision.wrapping_add(1);
    index.worlds.clear();
}

pub(crate) fn bonuses(world: World<'_>, mob: Entity<'_>) -> Bonuses {
    let dimension = world.id();
    let Some(id) = MOBS.get().and_then(|m| m.uuid(mob)) else {
        return Bonuses::default();
    };
    let revision = {
        let index = INDEX.read().unwrap_or_else(PoisonError::into_inner);
        if let Some(entries) = index.worlds.get(&dimension) {
            return entries.get(&id).copied().unwrap_or_default();
        }
        index.revision
    };
    let Ok(archive) = Archive::read(world) else {
        return Bonuses::default();
    };
    let mut entries = HashMap::new();
    for slots in archive.entries {
        entries
            .entry(slots.dragon)
            .and_modify(|b| *b = Bonuses::default())
            .or_insert_with(|| Bonuses::from_slots(&slots));
    }
    let mut index = INDEX.write().unwrap_or_else(PoisonError::into_inner);
    if revision != index.revision {
        return Bonuses::default();
    }
    index
        .worlds
        .entry(dimension)
        .or_insert(entries)
        .get(&id)
        .copied()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::super::{Family, Profile, Trait};
    use super::*;

    fn rolls(rolled: [(Family, u8); 3]) -> Bonuses {
        Bonuses::from_slots(&Slots {
            dragon: [42; 16],
            rolled: rolled.map(|(family, tier)| Trait { family, tier }).to_vec(),
        })
    }

    #[test]
    fn same_family_adds_and_elemental_families_multiply() {
        let b = rolls([(Ravager, 2), (Ravager, 3), (Resonance, 4)]);
        assert_eq!(b.ability(100.0), 120.0);
        assert_eq!(b.elemental(100.0), 148.8);
        let b = rolls([(Resonance, 2), (Resonance, 5), (Predator, 3)]);
        assert_eq!(b.ability(100.0), 100.0);
        assert_eq!(b.elemental(100.0), 142.0);
    }

    #[test]
    fn predator_uses_strict_target_threshold_and_only_the_physical_component() {
        let b = rolls([(Predator, 3), (Predator, 2), (Ravager, 5)]);
        let base = b.ability(100.0);
        assert_eq!(b.predator_damage((30.0, 100.0), base), 120.0);
        assert_eq!(b.predator_damage((29.99, 100.0), base), 138.0);
        assert_eq!(b.elemental(100.0), 120.0);
        let b = rolls([(Ravager, 5), (Predator, 5), (Resonance, 5)]);
        let hit = b.predator_damage((5.0, 20.0), b.ability(5.0)) + b.elemental(5.0);
        assert_eq!(hit, 6.9_f32 + 7.8_f32);
    }

    #[test]
    fn claw_at_hunger_33_leaves_exactly_thirty_percent_before_the_second_hit() {
        let b = rolls([(Tenacious, 3), (Ravager, 5), (Predator, 5)]);
        let damage = b.melee(10.0, 0.325);
        let remaining = 9.9 - damage;
        assert_eq!(remaining, 6.0);
        assert_eq!(b.predator_damage((remaining, 20.0), damage), damage);
    }

    #[test]
    fn tenacious_uses_pre_hit_health_and_never_reduces_bypassing_damage() {
        for tier in 1..=3 {
            let b = rolls([(Tenacious, tier), (Predator, 4), (Ironhide, 3)]);
            assert_eq!(
                b.incoming((25.0, 100.0), 20.0, false),
                20.0 - f32::from(tier)
            );
            assert_eq!(b.incoming((25.01, 100.0), 20.0, false), 20.0);
            assert_eq!(b.incoming((0.0, 100.0), 20.0, false), 20.0);
            assert_eq!(b.incoming((1.0, 100.0), 20.0, true), 20.0);
        }
    }

    #[test]
    fn replacing_one_stacked_roll_keeps_the_other_and_its_target_bonus() {
        let mut slots = Slots {
            dragon: [7; 16],
            rolled: vec![
                Trait {
                    family: Ravager,
                    tier: 3,
                },
                Trait {
                    family: Ravager,
                    tier: 2,
                },
                Trait {
                    family: Predator,
                    tier: 4,
                },
            ],
        };
        assert_eq!(Bonuses::from_slots(&slots).ability(100.0), 120.0);
        let old = slots.rolled[0];
        let profile = Profile::new("stegonaut", "saintsdragons:default");
        assert_eq!(
            slots.reroll(profile, 1, old, |_| 0).unwrap().family,
            Ferocity
        );
        let after = Bonuses::from_slots(&slots);
        assert_eq!(after.ability(100.0), 108.0);
        assert_eq!(after.predator_damage((1.0, 20.0), 100.0), 112.0);
    }

    #[test]
    fn invalid_rolls_grant_no_bonuses() {
        for b in [
            rolls([(Tenacious, 4), (Ravager, 5), (Ironhide, 3)]),
            rolls([(Predator, 0), (Ravager, 5), (Ironhide, 3)]),
            rolls([(Tenacious, 2), (Tenacious, 1), (Resonance, 5)]),
        ] {
            assert_eq!(b, Bonuses::default());
        }
    }
}
