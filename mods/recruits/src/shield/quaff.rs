//! RecruitQuaffGoal (1.15.2). The mirrored offhand is presentation, never
//! another inventory slot. The native item use applies the effects, not us.

use fastnbt::Value;
use moddedmc_api::{
    content::World,
    entities::Entity,
    mob_ai::goal_phase,
    stacks::{self, PotionEffect},
};

use crate::{
    ENTITIES, MOB_AI, MOBS,
    model::{self, Recruit},
};

use super::consumption::{self, Use};

fn needs_potion(health: f32, maximum: f32, enemy: f32) -> bool {
    health > 0.0 && enemy > 0.0 && (f64::from(health) <= f64::from(maximum) * 0.6 || enemy > health)
}

fn has_only_known_nonharmful_effects(effects: &[PotionEffect]) -> bool {
    // Recruits 1.15.2 rejects HARMFUL, not NEUTRAL. Use the known non-harmful
    // IDs from its vanilla 1.21.1 MobEffects registry because ItemInspection
    // only exposes IDs. Unknown/modded effects remain unclassified here.
    !effects.is_empty()
        && effects.iter().all(|effect| {
            matches!(
                effect.id.as_str(),
                "minecraft:instant_health"
                    | "minecraft:regeneration"
                    | "minecraft:speed"
                    | "minecraft:strength"
                    | "minecraft:jump_boost"
                    | "minecraft:fire_resistance"
                    | "minecraft:water_breathing"
                    | "minecraft:invisibility"
                    | "minecraft:night_vision"
                    | "minecraft:slow_falling"
                    | "minecraft:luck"
                    | "minecraft:resistance"
                    | "minecraft:haste"
                    | "minecraft:health_boost"
                    | "minecraft:absorption"
                    | "minecraft:saturation"
                    | "minecraft:conduit_power"
                    | "minecraft:dolphins_grace"
                    | "minecraft:hero_of_the_village"
                    | "minecraft:glowing"
                    | "minecraft:bad_omen"
                    | "minecraft:trial_omen"
                    | "minecraft:raid_omen"
            )
        })
}

fn ordinary_potion(stack: &[u8]) -> bool {
    let Ok(Value::Compound(data)) = fastnbt::from_bytes::<Value>(stack) else {
        return false;
    };
    if !matches!(data.get("id"), Some(Value::String(id)) if id == "minecraft:potion")
        || !matches!(data.get("count"), Some(Value::Int(1) | Value::Byte(1)))
    {
        return false;
    }
    // A custom consumable or use-remainder could have different effects,
    // duration or output. Do not exchange it for a vanilla glass bottle.
    matches!(data.get("components"), Some(Value::Compound(patch))
        if patch.keys().all(|id| matches!(id.as_str(),
           "minecraft:potion_contents" | "minecraft:custom_data"
           | "minecraft:custom_name" | "minecraft:item_name" | "minecraft:lore")))
}

fn candidate(world: World<'_>, mob: Entity<'_>, state: &Recruit) -> Option<usize> {
    if state.spare_equipment.is_empty() {
        return None;
    }
    let target = MOB_AI.get()?.target(mob)?;
    let mobs = MOBS.get()?;
    let (health, maximum) = mobs.health(mob)?;
    let (enemy, _) = ENTITIES
        .get()?
        .with_entity(world, target, |other| mobs.health(other))??;
    if !needs_potion(health, maximum, enemy) || !super::idle_hands(mob) {
        return None;
    }
    let inspection = stacks::require_inspection().ok()?;
    state.spare_equipment.iter().position(|stack| {
        ordinary_potion(stack)
            && inspection
                .potion_effects(stack)
                .is_some_and(|effects| has_only_known_nonharmful_effects(&effects))
    })
}

fn start(world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    let (Some(slot), Some(bottle)) = (
        candidate(world, mob, state),
        model::stack("minecraft:glass_bottle"),
    ) else {
        return false;
    };
    // Preserve the exact reserve slot even when every other slot is full.
    let mut next = state.clone();
    let potion = std::mem::replace(&mut next.spare_equipment[slot], bottle);
    consumption::begin(mob, &next, &potion, Use::Potion)
}

pub(crate) fn goal(phase: u32, world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    match phase {
        goal_phase::CAN_START => candidate(world, mob, state).is_some(),
        goal_phase::START => start(world, mob, state),
        goal_phase::CONTINUE => {
            consumption::active(mob) == Some(Use::Potion) && consumption::using_offhand(mob)
        }
        goal_phase::STOP => {
            consumption::finish(mob, state, Use::Potion);
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn potion_threshold_includes_sixty_percent_and_strictly_stronger_opponents() {
        assert!(needs_potion(15., 25., 14.));
        assert!(!needs_potion(16., 25., 16.));
        assert!(needs_potion(16., 25., 17.));
        assert!(!needs_potion(15., 25., 0.));
    }

    #[test]
    fn only_nonempty_known_nonharmful_effect_lists_are_drinks() {
        let effect = |id: &str| PotionEffect {
            id: id.into(),
            duration: 20,
            amplifier: 0,
        };
        assert!(!has_only_known_nonharmful_effects(&[]));
        assert!(has_only_known_nonharmful_effects(&[effect(
            "minecraft:instant_health"
        )]));
        assert!(has_only_known_nonharmful_effects(&[effect(
            "minecraft:absorption"
        )]));
        assert!(has_only_known_nonharmful_effects(&[effect(
            "minecraft:glowing"
        )]));
        assert!(has_only_known_nonharmful_effects(&[
            effect("minecraft:haste"),
            effect("minecraft:trial_omen"),
        ]));
        for id in [
            "minecraft:slowness",
            "minecraft:poison",
            "minecraft:wind_charged",
            "minecraft:levitation",
            "modded:health",
        ] {
            assert!(!has_only_known_nonharmful_effects(&[
                effect("minecraft:glowing"),
                effect(id),
            ]));
        }
    }
}
