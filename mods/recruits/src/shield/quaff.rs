//! RecruitQuaffGoal (1.15.2). The mirrored offhand is presentation, never
//! another inventory slot. The native item use applies the effects, not us.

use fastnbt::Value;
use moddedmc_api::{
    content::World,
    entities::Entity,
    equipment::Slot,
    mob_ai::goal_phase,
    stacks::{self, PotionEffect},
};

use crate::{
    ENTITIES, MOB_AI, MOBS,
    model::{self, Recruit},
};

use super::{EQUIPMENT, held_stack, shields};

fn needs_potion(health: f32, maximum: f32, enemy: f32) -> bool {
    health > 0.0 && enemy > 0.0 && (f64::from(health) <= f64::from(maximum) * 0.6 || enemy > health)
}

fn beneficial(effects: &[PotionEffect]) -> bool {
    // ItemInspection exposes effect IDs, not NeoForge effect categories.
    // Only admit known beneficial vanilla effects; never infer modded ones.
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
    if !needs_potion(health, maximum, enemy)
        || EQUIPMENT.get()?.living_use_state(mob)?.main_hand.is_some()
    {
        return None;
    }
    let inspection = stacks::require_inspection().ok()?;
    state.spare_equipment.iter().position(|stack| {
        ordinary_potion(stack)
            && inspection
                .potion_effects(stack)
                .is_some_and(|effects| beneficial(&effects))
    })
}

fn start(world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    let (Some(slot), Some(bottle), Some(equipment), Some(mobs)) = (
        candidate(world, mob, state),
        model::stack("minecraft:glass_bottle"),
        EQUIPMENT.get(),
        MOBS.get(),
    ) else {
        return false;
    };
    let durable = state.equipment[1].as_deref();
    // Let the shield goal publish any pending native wear before borrowing it.
    if !crate::inventory::same_stack(held_stack(mob, false).as_deref(), durable) {
        return false;
    }
    let mut next = state.clone();
    let potion = std::mem::replace(&mut next.spare_equipment[slot], bottle);
    if !equipment.set_living_equipment(mob, Slot::OffHand, Some(&potion), true) {
        return false;
    }
    // Like the source, charge the potion and return its bottle at START.
    // Preserve the exact reserve slot, even when every other slot is full.
    if !equipment.start_living_use(mob, false, 0) || !mobs.set_state(mob, &next.encode()) {
        equipment.set_living_equipment(mob, Slot::OffHand, durable, true);
        return false;
    }
    let mut map = shields();
    let shield = map.entry(mob.id()).or_default();
    shield.quaffing = true;
    shield.saved = None; // Death must drop the saved shield, not the drinking pose.
    shield.raised = false;
    true
}

fn restore(mob: Entity<'_>, state: &Recruit) -> bool {
    EQUIPMENT.get().is_some_and(|equipment| {
        equipment.set_living_equipment(mob, Slot::OffHand, state.equipment[1].as_deref(), true)
    })
}

pub(crate) fn recover(mob: Entity<'_>, state: &Recruit) {
    // A save can contain the temporary potion (or its native remainder).
    // The durable reserve already contains the only withdrawable bottle.
    if !shields().get(&mob.id()).is_some_and(|s| s.quaffing)
        && let Some(stack) = held_stack(mob, false)
        && matches!(
            model::item_id(&stack).as_deref(),
            Some("minecraft:potion" | "minecraft:glass_bottle")
        )
    {
        restore(mob, state);
    }
}

pub(crate) fn goal(phase: u32, world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    match phase {
        goal_phase::CAN_START => candidate(world, mob, state).is_some(),
        goal_phase::START => start(world, mob, state),
        goal_phase::CONTINUE => {
            shields().get(&mob.id()).is_some_and(|s| s.quaffing)
                && EQUIPMENT
                    .get()
                    .and_then(|equipment| equipment.living_use_state(mob))
                    .is_some_and(|usage| usage.main_hand == Some(false))
        }
        goal_phase::STOP => {
            if shields().get(&mob.id()).is_some_and(|s| s.quaffing)
                && restore(mob, state)
                && let Some(shield) = shields().get_mut(&mob.id())
            {
                shield.quaffing = false;
            }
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
    fn empty_harmful_mixed_and_unrecognized_potions_are_not_drinks() {
        let effect = |id: &str| PotionEffect {
            id: id.into(),
            duration: 20,
            amplifier: 0,
        };
        assert!(!beneficial(&[]));
        assert!(beneficial(&[effect("minecraft:instant_health")]));
        for id in ["minecraft:slowness", "minecraft:poison", "modded:health"] {
            assert!(!beneficial(&[effect("minecraft:resistance"), effect(id)]));
        }
    }
}
