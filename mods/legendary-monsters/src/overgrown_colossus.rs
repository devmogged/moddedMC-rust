//! Overgrown Colossus, Legendary Monsters 2.2.4. The release puts the
//! sleeping/wake pair ahead of the ordered melee, ranged and charge goals.
mod cycle;
mod defense;
mod lifecycle;
mod terrain;
pub(crate) mod waves;

use cycle::{Action, Cooldowns, Sweep};
pub(crate) use defense::{damage_allowed, sleeping, spawned_from_structure};
use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    effects::SOUND_HOSTILE,
    entities::{ENTITY_BLOCKING, Entity},
    mob_ai::{Goal, goal_control, goal_phase},
    mobs,
};

use crate::{EFFECTS, MOB_AI, MOBS, ancient_guardian::combat, arena, haunted_guard, wandering_eye};

pub const ID: &str = "legendary_monsters:overgrown_colossus";
const TARGET: u64 = 0x4c4d_9a01;
const CHASE: u64 = 0x4c4d_9a02;
const LOOK: u64 = 0x4c4d_9a03;
const WAKE: u64 = 0x4c4d_9a04;
const SLEEP: u64 = 0x4c4d_9a05;
const ATTACK: u64 = 0x4c4d_9a06;
const EXPLODE: &str = "minecraft:entity.dragon_fireball.explode";
static STATES: arena::Runtime<State> = arena::Runtime::new();

#[derive(Default)]
struct State {
    targeting: arena::TargetState,
    life: lifecycle::Lifecycle,
    hurt_count: u8,
    repath: u64,
    cycle: Cooldowns,
    pending: Action,
    action: Action,
    frame: u8,
}

impl State {
    // IAnimatedMiniBoss.hurt resets before incrementing. Like the attack
    // frame, this counter is transient and independent of the healing clock.
    fn record_hit(&mut self) -> bool {
        let clear = self.hurt_count >= 2;
        self.hurt_count = if clear { 1 } else { self.hurt_count + 1 };
        clear
    }

    fn advance(&mut self) -> (Action, u8) {
        self.frame = self.frame.saturating_add(1);
        let action = self.action;
        let frame = self.frame;
        // Chain through both IStateGoals without rerolling an attack.
        if frame == action.duration() && action.next() != Action::Idle {
            self.action = action.next();
            self.frame = 0;
        }
        (action, frame)
    }

    fn stop(&mut self) -> bool {
        let woke = self.action == Action::Wake && self.frame >= Action::Wake.duration();
        self.cycle.finish(self.action);
        self.action = Action::Idle;
        self.pending = Action::Idle;
        self.frame = 0;
        woke
    }
}

fn choose(world: World<'_>, mob: Entity<'_>, waking: bool) -> bool {
    if waking != sleeping(mob) {
        return false;
    }
    let (Some(view), Some((_, at)), Some(cycle)) = (
        mob.view(),
        haunted_guard::target(world, mob),
        STATES.with(mob, |s| s.cycle),
    ) else {
        return false;
    };
    let distance = arena::distance_squared(view.position, at).sqrt();
    let action = cycle.choose(waking, distance, || mob.combat_random_float());
    action != Action::Idle && STATES.with(mob, |s| s.pending = action).is_some()
}

fn attack(phase: u32, world: World<'_>, mob: Entity<'_>, waking: bool) -> bool {
    match phase {
        goal_phase::CAN_START => choose(world, mob, waking),
        goal_phase::CONTINUE => STATES.with(mob, |s| s.frame < s.action.duration()) == Some(true),
        goal_phase::START => {
            if let Some(action) = STATES.with(mob, |s| {
                s.action = s.pending;
                s.frame = 0;
                s.action
            }) {
                arena::show(world, mob, action.clip(), "");
            }
            arena::hold(mob);
            false
        }
        goal_phase::TICK => {
            if let Some((action, frame)) = STATES.with(mob, State::advance) {
                tick_action(world, mob, action, frame);
                if frame == action.duration() && action.next() != Action::Idle {
                    arena::show(world, mob, action.next().clip(), "");
                }
            }
            false
        }
        goal_phase::STOP => {
            if STATES.with(mob, State::stop) == Some(true) {
                defense::wake(mob);
            }
            arena::show(world, mob, "idle", "");
            false
        }
        _ => false,
    }
}

fn launch(action: Action, [vx, vy, vz]: [f64; 3], [x, _, z]: [f64; 3]) -> [f64; 3] {
    let (force, up, min) = if action == Action::Charge {
        (f64::from(1.2_f32), 0.3, 0.001)
    } else {
        (2.0, 0.5, 0.0001)
    };
    let d = (x * x + z * z).max(min);
    [vx + x / d * force, vy + up, vz + z / d * force]
}

fn sweep(world: World<'_>, mob: Entity<'_>, action: Action, hit: Sweep) {
    let (Some(mobs), Some(effects), Some(view)) = (MOBS.get(), EFFECTS.get(), mob.view()) else {
        return;
    };
    arena::sweep(
        world,
        mob,
        hit.radius,
        hit.height,
        hit.arc,
        |victim, _, delta| {
            if defense::protected(mobs.kind(victim)) {
                return;
            }
            if victim.hurt_by(mob.id(), "minecraft:mob_attack", hit.damage) == Some(true) {
                if matches!(action, Action::Lunge | Action::Swing) {
                    effects.play_sound(
                        world,
                        view.position,
                        "legendary_monsters:posessed_paladin_attack3",
                        SOUND_HOSTILE,
                        1.0,
                        0.5,
                    );
                }
                if let Some(now) = victim.view() {
                    combat::motion(victim, launch(action, now.motion, delta));
                }
            }
            if victim.flags() & ENTITY_BLOCKING != 0 {
                combat::disable_shield(victim, hit.shield);
            }
        },
    );
}

fn tick_action(world: World<'_>, mob: Entity<'_>, action: Action, frame: u8) {
    let (Some(view), Some(effects)) = (mob.view(), EFFECTS.get()) else {
        return;
    };
    let target = haunted_guard::target(world, mob);
    if action.tracks(frame)
        && let Some((_, at)) = target
    {
        combat::face(mob, view.position, at);
    }
    let sound = |name: &str, volume| {
        effects.play_sound(world, view.position, name, SOUND_HOSTILE, volume, 1.0);
    };
    let [vx, vy, vz] = view.motion;
    terrain::clear_path(world, mob, view.position, action);
    match (action, frame) {
        (Action::Wake, _) => arena::hold(mob),
        (Action::Swing, 15) | (Action::Lunge, 17) | (Action::Smash, 12) => {
            sound("legendary_monsters:posessed_paladin_swing", 1.0);
            if action == Action::Lunge
                && view.on_ground
                && let Some((_, at)) = target
                && arena::distance_squared(view.position, at) > 4.0
            {
                let yaw = f64::from(mob.view().unwrap_or(view).yaw).to_radians();
                let speed = f64::from(1.1_f32);
                combat::motion(
                    mob,
                    [(vx - yaw.sin()) * speed, vy, (vz + yaw.cos()) * speed],
                );
            }
        }
        (Action::Smash, 17) => sound(EXPLODE, 1.0),
        (Action::Charge, _) => {
            if view.on_ground {
                let yaw = f64::from(mob.view().unwrap_or(view).yaw).to_radians();
                combat::motion(
                    mob,
                    [vx * 0.6 - yaw.sin() * 0.45, vy, vz * 0.6 + yaw.cos() * 0.45],
                );
            }
            if mob.age().is_some_and(|age| age % 5 == 0) {
                sound("legendary_monsters:step_sound", 1.0);
                waves::trail(world, mob, view.position);
            }
        }
        (Action::Waves, _) => {
            if matches!(frame, 14 | 42 | 70) {
                sound(EXPLODE, 2.0);
            }
            if target.is_some() {
                waves::rings(world, mob, view.position, frame);
            }
        }
        _ => {}
    }
    if let Some(hit) = action.sweep(frame) {
        sweep(world, mob, action, hit);
    }
}

pub const fn owns_goal(key: u64) -> bool {
    matches!(key, TARGET | CHASE | LOOK | WAKE | SLEEP | ATTACK)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    match key {
        TARGET => {
            if phase == goal_phase::START
                && let Some(mobs) = MOBS.get()
            {
                mobs.make_persistent(mob);
            }
            if phase == goal_phase::TICK
                && let Some(previous) = STATES.with(mob, |s| {
                    s.cycle.tick();
                    s.targeting
                })
            {
                let next =
                    arena::select_target(world, mob, previous, 2, arena::player_and_golem_priority);
                STATES.with(mob, |s| s.targeting = next);
                lifecycle::update(world, mob, haunted_guard::target(world, mob).is_some());
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        WAKE | ATTACK => attack(phase, world, mob, key == WAKE),
        SLEEP => arena::sleep(phase, world, mob, sleeping(mob), "SLEEP"),
        CHASE => arena::chase(
            phase,
            world,
            mob,
            sleeping(mob),
            || STATES.with(mob, |s| s.repath).unwrap_or(u64::MAX),
            |repath| {
                STATES.with(mob, |s| s.repath = repath);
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

fn death(world: World<'_>, mob: Entity<'_>) {
    arena::show(world, mob, "DEATH", "");
    if let Ok(health) = mobs::require_health() {
        health.set_death_animation_ticks(mob, 60);
    }
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let ai = MOB_AI.get().ok_or(missing)?;
    let effects = EFFECTS.get().ok_or(missing)?;
    crate::ENTITIES.get().ok_or(missing)?.on_damage_accepted(
        registry,
        ID,
        terrain::accepted_hit,
    )?;
    mobs::require_policies()
        .map_err(|_| missing)?
        .set_base_experience_reward(registry, ID, 100)?;
    MOBS.get().ok_or(missing)?.on_death(registry, ID, death)?;
    effects.mob_sounds(
        registry,
        ID,
        "",
        "legendary_monsters:overgrown_colossus_hurt",
        "legendary_monsters:overgrown_colossus_death",
        "",
    )?;
    let attack = goal_control::MOVE | goal_control::LOOK | goal_control::JUMP;
    for (key, priority, controls) in [
        (TARGET, 1, goal_control::TARGET),
        (WAKE, 0, attack),
        (SLEEP, 1, attack),
        (ATTACK, 1, attack),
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
    mobs::require_structure_mobs()
        .map_err(|_| missing)?
        .on_load(registry, ID, crate::encounters::structure_init)?;
    effects.on_effect(registry, ID, crate::encounters::effect_allowed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn third_hit_then_every_second_hit_clears_even_across_attack_changes() {
        let mut state = State {
            action: Action::Swing,
            ..State::default()
        };
        let mut other = State::default();
        assert!(!state.record_hit());
        assert!(!state.record_hit());
        assert!(!state.stop());
        assert_eq!(state.action, Action::Idle);
        assert!(!other.record_hit());
        assert!(state.record_hit());
        assert!(!state.record_hit());
        assert!(state.record_hit());
        assert!(!other.record_hit());
    }

    #[test]
    fn interrupted_wake_does_not_release_sleep_protection() {
        let mut state = State {
            action: Action::Wake,
            ..State::default()
        };
        for _ in 0..19 {
            state.advance();
        }
        assert!(!state.stop());
        state.action = Action::Wake;
        for _ in 0..20 {
            state.advance();
        }
        assert!(state.stop());
    }

    #[test]
    fn charge_chain_never_rerolls_or_uses_the_full_launch() {
        let mut state = State {
            action: Action::Windup,
            ..State::default()
        };
        for (action, duration) in [
            (Action::Windup, 20),
            (Action::Charge, 26),
            (Action::Recovery, 21),
        ] {
            for frame in 1..=duration {
                assert_eq!(state.advance(), (action, frame));
            }
        }
        assert!(!state.stop());
        assert_eq!(state.action, Action::Idle);
        let charge = launch(Action::Charge, [0.0; 3], [2.0, 1.0, 0.0]);
        let smash = launch(Action::Smash, [0.0; 3], [2.0, 1.0, 0.0]);
        assert!((charge[0] - 0.6).abs() < 1e-6 && charge[1] == 0.3);
        assert_eq!(smash, [1.0, 0.5, 0.0]);
        assert_eq!(launch(Action::Lunge, [0.0; 3], [0.0; 3]), [0.0, 0.5, 0.0]);
    }
}
