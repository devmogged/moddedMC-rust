//! BeheadedKnightEntity$1 (state 2) and its SideAreaAttack in 2.2.4.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable,
    content::World,
    effects::SOUND_HOSTILE,
    entities::{
        ENTITY_ALIVE, ENTITY_PLAYER, Entity, EntityChange, EntityView, SET_BODY_YAW, SET_HEAD_YAW,
        SET_YAW,
    },
    equipment::{self, Equipment, PlayerUseCancel},
    mob_ai::goal_phase,
    stacks::{self, ItemStacks, StacksExtension},
};

use super::{ID, KNIGHTS, STATES, saved, show};
use crate::{
    EFFECTS, ENTITIES, MOB_AI, MOBS, ancient_guardian::combat, arena, fractured, haunted_guard,
};

pub(super) const KEY: u64 = 0x4c4d_9c05;
const RESISTANCE: &str = "minecraft:resistance";
// MathUtils.toTicks(2.38f) truncates to 47. The next full selector pass
// after frame 46 sees frame 48. Only the attack updates run every tick.
const ATTACK_MAX_TICK: u8 = 47;

struct FoodUse {
    equipment: Equipment,
    stacks: ItemStacks,
    cancel: PlayerUseCancel,
}

static FOOD: OnceLock<FoodUse> = OnceLock::new();

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let stacks = stacks::require()?;
    stacks.require_extension(StacksExtension::Component)?;
    let equipment = equipment::require()?;
    equipment.require_living_actions()?;
    equipment.require_living_hands()?;
    let _ = FOOD.set(FoodUse {
        equipment,
        stacks,
        cancel: equipment::require_player_use_cancel()?,
    });
    Ok(())
}

// EntityUtil.cancelBuffs checks active food and strong Resistance independently.
fn cancel_buffs(player: Entity<'_>) {
    if let Some(food) = FOOD.get()
        && let Some(hand) = food
            .equipment
            .living_use_state(player)
            .and_then(|s| s.main_hand)
        && let Some(stack) = food.equipment.living_held_stack(player, hand)
        && food.stacks.component(&stack, "minecraft:food").is_some()
    {
        food.cancel.cancel_matching(player, hand, &stack, 20);
    }
    if let Some(effect) = EFFECTS
        .get()
        .and_then(|fx| fx.effect_instance(player, RESISTANCE))
        && effect.amplifier > 1
        && player.remove_effect(RESISTANCE) == Some(true)
    {
        player.add_effect(RESISTANCE, effect.duration, 0, false, true);
    }
}

// detectDuoFight retains the last Resurrected Knight in the inflated box.
// Its initial synergy cooldown runs for 300 entity ticks, including sleep.
// shortcut: the partner's stab (state 3) and synergy reset are not yet ported.
fn synergy_ready(world: World<'_>, mob: Entity<'_>, from: [f64; 3]) -> bool {
    let (Some(entities), Some(mobs), Some(body)) = (ENTITIES.get(), MOBS.get(), mob.body()) else {
        return false;
    };
    entities
        .entities_matching(
            world,
            body.min.map(|v| v - 10.0),
            body.max.map(|v| v + 10.0),
            mob.id(),
            moddedmc_api::abi::ENTITY_NON_LIVING,
        )
        .into_iter()
        .rev()
        .find_map(|id| {
            entities.with_entity(world, id, |other| {
                if mobs.kind(other) != Some(ID) {
                    return None;
                }
                Some(
                    other.flags() & ENTITY_ALIVE != 0
                        && other.age()? >= 300
                        && arena::distance_squared(from, other.view()?.position).sqrt() as f32
                            <= 10.0,
                )
            })?
        })
        .unwrap_or(false)
}

fn rolls_uppercut(distance: f32, roll: impl FnOnce() -> Option<f32>) -> bool {
    distance < 5.5 && roll().is_some_and(|r| r * 100.0 < 16.0)
}

fn can_start(world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(view), Some((_, at))) = (mob.view(), haunted_guard::target(world, mob)) else {
        return false;
    };
    // Active goals own MOVE/LOOK/JUMP. Uppercut's own cooldown starts and ends at zero.
    saved(mob, KNIGHTS[1]).is_some_and(|state| !state.asleep)
        && rolls_uppercut(
            arena::distance_squared(view.position, at).sqrt() as f32,
            || mob.combat_random_float(),
        )
        && !synergy_ready(world, mob, view.position)
}

fn track(mob: Entity<'_>, view: EntityView, at: [f64; 3]) {
    let desired = ((at[2] - view.position[2])
        .atan2(at[0] - view.position[0])
        .to_degrees()
        - 90.0) as f32;
    let delta = (desired - view.yaw + 180.0).rem_euclid(360.0) - 180.0;
    let yaw = view.yaw + delta.clamp(-30.0, 30.0);
    mob.change(&EntityChange {
        mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
        yaw,
        body_yaw: yaw,
        head_yaw: yaw,
        ..EntityChange::default()
    });
    if let Some(ai) = MOB_AI.get() {
        ai.look_at(mob, at);
    }
}

fn in_arc(body_yaw: f32, [x, _, z]: [f64; 3]) -> bool {
    // SideAreaAttack subtracts -90 from the body yaw, not from the victim angle.
    let angle = (z.atan2(x).to_degrees() - 90.0) as f32;
    let relative = (angle - (body_yaw + 90.0) + 180.0).rem_euclid(360.0) - 180.0;
    x.hypot(z) as f32 <= 3.5 && relative.abs() <= 110.0
}

fn launch([vx, vy, vz]: [f64; 3], [x, _, z]: [f64; 3]) -> [f64; 3] {
    let d = (x * x + z * z).max(0.0001);
    [vx + x / d * 0.5, vy + 0.75, vz + z / d * 0.5]
}

fn hit(world: World<'_>, mob: Entity<'_>, view: EntityView) {
    let (Some(mobs), Some(fx)) = (MOBS.get(), EFFECTS.get()) else {
        return;
    };
    fx.camera_impulse(world, mob.id(), view.position, 20.0, 0.075, 10);
    arena::sweep(world, mob, 3.5, 5.0, 360.0, |victim, actor, delta| {
        if mobs.kind(victim).is_some_and(fractured::allies) || !in_arc(view.body_yaw, delta) {
            return;
        }
        let player = actor.kind & ENTITY_PLAYER != 0;
        if victim.hurt_by(mob.id(), "minecraft:mob_attack", 17.0) == Some(true) {
            if player {
                cancel_buffs(victim);
            }
            mobs.reset_hurt_cooldown(victim);
            if let Some(now) = victim.view() {
                combat::motion(victim, launch(now.motion, delta));
            }
            fx.play_sound(
                world,
                view.position,
                "minecraft:entity.zombie.attack_iron_door",
                SOUND_HOSTILE,
                1.0,
                0.75,
            );
        }
        if player {
            arena::disable_shield(victim, 100);
        }
    });
}

fn tick(world: World<'_>, mob: Entity<'_>, frame: u8) {
    if frame == 18 {
        if let Some(view) = mob.view() {
            hit(world, mob, view);
        }
        return;
    }
    // IAttackGoal.tick samples the pre-increment frame on full selector ticks.
    if frame <= 15
        && frame % 2 == 1
        && let Some(view) = mob.view()
    {
        let target = haunted_guard::target(world, mob);
        if let Some((_, at)) = target {
            track(mob, view, at);
        }
        if frame == 15 {
            if let Some(fx) = EFFECTS.get() {
                fx.play_sound(
                    world,
                    view.position,
                    "legendary_monsters:heavy_swing",
                    SOUND_HOSTILE,
                    1.0,
                    1.0,
                );
            }
            if let Some((_, at)) = target {
                combat::motion(
                    mob,
                    [
                        (at[0] - view.position[0]) * 0.25,
                        0.0,
                        (at[2] - view.position[2]) * 0.25,
                    ],
                );
            }
        }
    }
}

pub(super) fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    match phase {
        goal_phase::CAN_START => return can_start(world, mob),
        goal_phase::CONTINUE => {
            return STATES.with(mob, |s| s.uppercut.is_some_and(|f| f < ATTACK_MAX_TICK))
                == Some(true);
        }
        goal_phase::START => {
            STATES.with(mob, |s| s.uppercut = Some(0));
            show(KNIGHTS[1], world, mob, Some("upperCut3"));
        }
        goal_phase::TICK => {
            if let Some(Some(frame)) = STATES.with(mob, |s| {
                let frame = s.uppercut.as_mut()?;
                *frame += 1;
                Some(*frame)
            }) {
                tick(world, mob, frame);
            }
        }
        goal_phase::STOP => {
            STATES.with(mob, |s| s.uppercut = None);
            show(KNIGHTS[1], world, mob, None);
        }
        _ => {}
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_range_precedes_the_sixteen_percent_roll() {
        assert!(!rolls_uppercut(5.5, || panic!("out of range")));
        assert!(rolls_uppercut(5.499, || Some(0.1599)));
        assert!(!rolls_uppercut(3.0, || Some(0.16)));
        assert!(!rolls_uppercut(3.0, || None));
    }

    #[test]
    fn sweep_is_offset_and_launch_adds_to_existing_velocity() {
        assert!(in_arc(0.0, [-3.5, 0.0, 0.0]));
        assert!(!in_arc(0.0, [-3.51, 0.0, 0.0]));
        assert!(!in_arc(0.0, [1.0, 0.0, 0.0]));
        assert!(in_arc(270.0, [1.0, 0.0, 0.0]));
        assert!(in_arc(-90.0, [0.0, 0.0, 1.0]));
        assert_eq!(launch([0.25, -0.25, 1.0], [2.0, 0.0, 0.0]), [0.5, 0.5, 1.0]);
        assert_eq!(launch([0.0; 3], [0.0; 3]), [0.0, 0.75, 0.0]);
    }
}
