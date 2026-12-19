//! Space Station Flame Drifter, Legendary Monsters 2.2.4. The Blaze is only
//! its carrier: replacing the vanilla goals must not leave it inert.
mod cycle;
pub(crate) mod orbs;

use cycle::{Action, Cycle};
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    effects::SOUND_HOSTILE,
    entities::{ENTITY_BLOCKING, Entity},
    equipment::Equipment,
    mob_ai::{Goal, goal_control, goal_phase},
    mobs,
};
use std::sync::OnceLock;

use crate::{
    EFFECTS, ENTITIES, MOB_AI, MOBS, ancient_guardian::combat, arena, endersent, flameborn_guard,
    haunted_guard, wandering_eye, wilds,
};

pub const ID: &str = "legendary_monsters:flame_drifter";
const TARGET: u64 = 0x4c4d_9901;
const CHASE: u64 = 0x4c4d_9902;
const LOOK: u64 = 0x4c4d_9903;
const ATTACK: u64 = 0x4c4d_9904;

static STATES: arena::Runtime<State> = arena::Runtime::new();
static EQUIPMENT: OnceLock<Equipment> = OnceLock::new();

pub fn require() -> Result<(), InterfaceUnavailable> {
    let equipment = moddedmc_api::equipment::require()?;
    equipment.require_disable_active_shield()?;
    let _ = EQUIPMENT.set(equipment);
    Ok(())
}

#[derive(Default)]
struct State {
    targeting: arena::TargetState,
    repath: u64,
    cycle: Cycle,
    pending: Action,
    action: Action,
    frame: u8,
    origin: Option<[f64; 3]>,
}

// The two End creatures share priority 4 with snow golems, but their
// carriers are not themselves valid substitutes.
fn priority(entity: Entity<'_>, kind: Option<&str>) -> Option<u8> {
    match kind {
        Some(wilds::CHORUSLING | endersent::ID) => Some(4),
        _ => arena::player_and_golem_priority(entity, kind),
    }
}

fn update_target(world: World<'_>, mob: Entity<'_>) {
    let Some(previous) = STATES.with(mob, |state| {
        state.cycle.tick();
        state.targeting
    }) else {
        return;
    };
    let next = arena::select_target_in_range(world, mob, previous, 2, 20.0, priority);
    STATES.with(mob, |state| state.targeting = next);
    // An ally can be reported as last_hurt_by even when it isn't a normal
    // target. Check the actual modded identity, not the Blaze carrier.
    if let (Some(ai), Some(entities), Some(mobs)) = (MOB_AI.get(), ENTITIES.get(), MOBS.get())
        && let Some(id) = ai.target(mob)
        && entities.with_entity(world, id, |target| {
            mobs.kind(target).is_some_and(wandering_eye::allied)
        }) == Some(true)
    {
        ai.set_target(world, mob, None);
    }
    if EFFECTS
        .get()
        .and_then(|effects| effects.fall_distance(mob))
        .is_some_and(|d| d > 10.0)
    {
        wandering_eye::escape_fall(world, mob);
    }
}

fn attack(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    match phase {
        goal_phase::CAN_START => {
            let (Some(view), Some((_, at)), Some(cycle)) = (
                mob.view(),
                haunted_guard::target(world, mob),
                STATES.with(mob, |s| s.cycle),
            ) else {
                return false;
            };
            let next = cycle.choose(arena::distance_squared(view.position, at).sqrt(), || {
                mob.combat_random_float()
            });
            next != Action::Idle && STATES.with(mob, |s| s.pending = next).is_some()
        }
        goal_phase::CONTINUE => STATES.with(mob, |s| s.frame < s.action.duration()) == Some(true),
        goal_phase::START => {
            STATES.with(mob, |s| {
                s.action = s.pending;
                s.frame = 0;
                s.origin = None;
            });
            arena::hold(mob);
            false
        }
        goal_phase::TICK => {
            frame(world, mob);
            false
        }
        goal_phase::STOP => {
            let right = mob.combat_random_int(2) == Some(1);
            STATES.with(mob, |s| {
                s.cycle.finish(s.action, right);
                s.action = Action::Idle;
                s.pending = Action::Idle;
                s.origin = None;
            });
            false
        }
        _ => false,
    }
}

fn frame(world: World<'_>, mob: Entity<'_>) {
    let (Some(view), Some(effects)) = (mob.view(), EFFECTS.get()) else {
        return;
    };
    let Some((action, frame, origin)) = STATES.with(mob, |s| {
        s.frame = s.frame.saturating_add(1);
        if s.action == Action::Dash && s.frame == 10 {
            s.origin = Some(view.position);
        }
        (s.action, s.frame, s.origin)
    }) else {
        return;
    };
    let target = haunted_guard::target(world, mob);
    if action.faces_target(frame)
        && let Some((_, at)) = target
    {
        combat::face(mob, view.position, at);
    }
    let sound = |name: &str, volume, pitch| {
        effects.play_sound(world, view.position, name, SOUND_HOSTILE, volume, pitch);
    };
    match (action, frame) {
        (Action::Left | Action::Right, 4) => {
            sound("legendary_monsters:flame_drifter_charge_shoot", 1.0, 1.25)
        }
        (Action::Left | Action::Right, 20) => {
            sound("legendary_monsters:obliterator_arm_shoot", 1.0, 1.25);
            orbs::cast(world, mob, action == Action::Right, target);
        }
        (Action::Dash, 15) => {
            sound("legendary_monsters:cannon_shoot_1", 2.0, 0.75);
            if let Some((_, [x, _, z])) = target {
                let speed = f64::from(0.55_f32);
                combat::motion(
                    mob,
                    [
                        (x - view.position[0]) * speed,
                        0.0,
                        (z - view.position[2]) * speed,
                    ],
                );
            }
        }
        (Action::Dash, 34) => {
            if let Some(at) = origin
                && clear_origin(world, mob, at)
            {
                effects.emit_game_event(world, "minecraft:teleport", view.position, Some(mob.id()));
                mob.set_position(at);
                mob.reset_fall_distance();
                effects.play_sound(
                    world,
                    at,
                    "minecraft:entity.shulker.teleport",
                    SOUND_HOSTILE,
                    4.0,
                    1.0,
                );
            }
        }
        (Action::Spin, 21..=49) => {
            if view.on_ground && target.is_some() {
                let yaw = f64::from(mob.view().unwrap_or(view).body_yaw).to_radians();
                let speed = f64::from(0.275_f32);
                let [x, y, z] = view.motion;
                combat::motion(mob, [(x - yaw.sin()) * speed, y, (z + yaw.cos()) * speed]);
            }
            if mob.age().is_some_and(|age| age % 5 == 0) {
                sound("minecraft:entity.player.attack.sweep", 1.0, 0.5);
            }
        }
        _ => {}
    }
    if let (Some(hit), Some(ai), Some(mobs)) = (action.sweep(frame), MOB_AI.get(), MOBS.get()) {
        arena::sweep(world, mob, hit.radius, hit.height, 360.0, |victim, _, _| {
            if mobs.kind(victim).is_some_and(wandering_eye::allied) {
                return;
            }
            if ai.attack(world, mob, victim.id(), hit.damage) {
                sound("minecraft:entity.zombie.attack_iron_door", 1.0, 0.5);
                if let Some(now) = victim.view() {
                    let [x, y, z] = now.motion;
                    combat::motion(victim, [x * 2.0, y + 0.5, z * 2.0]);
                }
                if hit.ignite {
                    // setRemainingFireTicks replaces rather than extends a burn.
                    mobs.set_on_fire(victim, 0);
                    mobs.set_on_fire(victim, 60);
                }
            }
            // The release drops the raised shield after the hit. A cooldown
            // alone leaves the hand active and lets every sweep renew it.
            if victim.flags() & ENTITY_BLOCKING != 0
                && let Some(equipment) = EQUIPMENT.get()
            {
                equipment.disable_active_shield(victim, hit.shield);
            }
        });
    }
}

// An occupied or unloaded point is not a valid return destination. Check
// the 1.5 x 1.5 Drifter, not the narrower vanilla Blaze carrying it.
fn clear_origin(world: World<'_>, mob: Entity<'_>, at: [f64; 3]) -> bool {
    at.iter().all(|c| c.is_finite() && c.abs() < 30_000_000.)
        && flameborn_guard::body_clear(world, at, 0.75, 1.5, 0.75)
        && flameborn_guard::entity_clear(world, mob, at, 0.75, 1.5, 0.75)
}

pub const fn owns_goal(key: u64) -> bool {
    matches!(key, TARGET | CHASE | LOOK | ATTACK)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    match key {
        TARGET => {
            if phase == goal_phase::START
                && let Some(mobs) = MOBS.get()
            {
                mobs.make_persistent(mob);
            }
            if phase == goal_phase::TICK {
                update_target(world, mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        ATTACK => attack(phase, world, mob),
        CHASE => arena::chase(
            phase,
            world,
            mob,
            false,
            || STATES.with(mob, |state| state.repath).unwrap_or(u64::MAX),
            |next| {
                STATES.with(mob, |state| state.repath = next);
            },
        ),
        LOOK => {
            if phase == goal_phase::TICK {
                wandering_eye::look(world, mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        _ => false,
    }
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(health) = mobs::require_health() {
        health.set_death_animation_ticks(mob, 45);
    }
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let ai = MOB_AI.get().ok_or(missing)?;
    mobs::require_policies()
        .map_err(|_| missing)?
        .set_base_experience_reward(registry, ID, 5)?;
    MOBS.get().ok_or(missing)?.on_death(registry, ID, death)?;
    for (key, priority, controls) in [
        (TARGET, 1, goal_control::TARGET),
        (
            ATTACK,
            1,
            goal_control::MOVE | goal_control::LOOK | goal_control::JUMP,
        ),
        (CHASE, 2, goal_control::MOVE | goal_control::LOOK),
        (LOOK, 7, goal_control::LOOK),
    ] {
        ai.add_goal(
            registry,
            &Goal {
                kind: ID,
                key,
                priority,
                controls,
            },
        )?;
    }
    Ok(())
}
