use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    entities::{ENTITY_BLOCKING, ENTITY_PLAYER, Entity, EntityView},
    mob_ai::{Goal, goal_control, goal_phase},
};

use crate::{
    EFFECTS, ENTITIES, MOB_AI, MOBS, ancient_guardian::combat, arena, companions, haunted_guard,
    terrain_attacks,
};

pub const ROAR_ACTION: &str = "legendary_monsters:skeloraptor_roar";
pub const ATTACK_ACTION: &str = "legendary_monsters:skeloraptor_attack";
const TARGET: u64 = 0x4c4d_9720;
const ATTACK: u64 = 0x4c4d_9721;
const CHASE: u64 = 0x4c4d_9722;
const FLOAT: u64 = 0x4c4d_9723;
const ROAR_COOLDOWN: u16 = 300;
const ATTACK_RANGE: f64 = 4.0;
static STATE: arena::Runtime<State> = arena::Runtime::new();

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Attack {
    #[default]
    Idle,
    Roar,
    Tail,
    Shockwaves,
}

impl Attack {
    const fn duration(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Roar => 53,
            Self::Tail => 50,
            Self::Shockwaves => 55,
        }
    }
}

struct State {
    target: arena::TargetState,
    attack: Attack,
    pending: Attack,
    frame: u8,
    roar_cooldown: u16,
    mounted_attack: bool,
    repath: u64,
}

impl Default for State {
    fn default() -> Self {
        Self {
            target: arena::TargetState::default(),
            attack: Attack::Idle,
            pending: Attack::Idle,
            frame: 0,
            roar_cooldown: ROAR_COOLDOWN,
            mounted_attack: false,
            repath: 0,
        }
    }
}

pub fn allied(mob: Entity<'_>, other: Entity<'_>) -> bool {
    let (Some(mobs), Some(owner)) = (MOBS.get(), companions::owner(mob)) else {
        return false;
    };
    mobs.uuid(other) == Some(owner) || companions::owner(other) == Some(owner)
}

pub fn rider_action(world: World<'_>, rider: Entity<'_>, action: &str) {
    let (Some(entities), Some(mobs), Some(vehicle)) = (ENTITIES.get(), MOBS.get(), rider.vehicle())
    else {
        return;
    };
    entities.with_entity(world, vehicle, |mob| {
        if mobs.kind(mob) != Some(companions::SKELORAPTOR)
            || mobs.passengers(mob).first() != Some(&rider.id())
            || companions::command(mob) == Some(1)
        {
            return;
        }
        STATE.with(mob, |state| {
            if state.attack != Attack::Idle || state.mounted_attack {
                return;
            }
            state.pending = match action {
                ROAR_ACTION if state.roar_cooldown == 0 => {
                    state.roar_cooldown = ROAR_COOLDOWN;
                    Attack::Roar
                }
                ATTACK_ACTION => match mob.combat_random_int(2) {
                    Some(0) => Attack::Tail,
                    Some(1) => Attack::Shockwaves,
                    _ => return,
                },
                _ => return,
            };
            state.mounted_attack = true;
        });
    });
}

fn targeting(world: World<'_>, mob: Entity<'_>) {
    let (Some(ai), Some(mobs), Some(entities), Some(target)) = (
        MOB_AI.get(),
        MOBS.get(),
        ENTITIES.get(),
        STATE.with(mob, |state| {
            state.roar_cooldown = state.roar_cooldown.saturating_sub(1);
            state.target
        }),
    ) else {
        return;
    };
    if companions::command(mob) == Some(1) {
        return;
    }
    if mob.age().is_some_and(|age| age % 30 == 0)
        && mobs
            .health(mob)
            .is_some_and(|(health, maximum)| health < maximum)
    {
        mobs.heal(mob, 1.0);
    }
    if let Some((attacker, _)) = ai.last_hurt_by(mob)
        && entities.with_entity(world, attacker, |other| allied(mob, other)) == Some(true)
    {
        ai.clear_retaliation(mob);
    }
    let target = arena::select_target(world, mob, target, u8::MAX, |_, _| None);
    STATE.with(mob, |state| state.target = target);
}

fn attack(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let sitting = companions::command(mob) == Some(1);
    match phase {
        goal_phase::CAN_START if !sitting => {
            let target_in_range = mob
                .view()
                .zip(haunted_guard::target(world, mob))
                .is_some_and(|(view, (_, at))| {
                    arena::distance_squared(view.position, at) < ATTACK_RANGE * ATTACK_RANGE
                });
            let ridden = MOBS
                .get()
                .is_some_and(|mobs| !mobs.passengers(mob).is_empty());
            STATE.with(mob, |state| {
                if state.mounted_attack {
                    if ridden {
                        return true;
                    }
                    state.mounted_attack = false;
                    state.pending = Attack::Idle;
                }
                if ridden || !target_in_range {
                    return false;
                }
                let roll = || {
                    mob.combat_random_float()
                        .is_some_and(|roll| roll * 35.0 < 16.0)
                };
                state.pending = if roll() {
                    Attack::Shockwaves
                } else if roll() {
                    Attack::Tail
                } else if roll() && state.roar_cooldown == 0 {
                    Attack::Roar
                } else {
                    Attack::Idle
                };
                state.pending != Attack::Idle
            }) == Some(true)
        }
        goal_phase::CONTINUE => {
            !sitting && STATE.with(mob, |state| state.frame < state.attack.duration()) == Some(true)
        }
        goal_phase::START => {
            STATE.with(mob, |state| {
                state.attack = state.pending;
                state.frame = 0;
            });
            arena::hold(mob);
            false
        }
        goal_phase::TICK => {
            attack_frame(world, mob);
            false
        }
        goal_phase::STOP => {
            STATE.with(mob, |state| {
                if state.attack == Attack::Roar && !state.mounted_attack {
                    state.roar_cooldown = ROAR_COOLDOWN;
                }
                state.attack = Attack::Idle;
                state.pending = Attack::Idle;
                state.mounted_attack = false;
            });
            false
        }
        _ => false,
    }
}

fn attack_frame(world: World<'_>, mob: Entity<'_>) {
    let (Some(mobs), Some(entities), Some(effects), Some(own), Some((attack, frame, mounted))) = (
        MOBS.get(),
        ENTITIES.get(),
        EFFECTS.get(),
        mob.view(),
        STATE.with(mob, |state| {
            state.frame += 1;
            (state.attack, state.frame, state.mounted_attack)
        }),
    ) else {
        return;
    };
    if mounted {
        if let Some(id) = mobs.passengers(mob).first().copied() {
            entities.with_entity(world, id, |rider| {
                if let Some(rider) = rider.view() {
                    let yaw = f64::from(rider.yaw).to_radians();
                    combat::face(
                        mob,
                        own.position,
                        [
                            own.position[0] - yaw.sin(),
                            own.position[1],
                            own.position[2] + yaw.cos(),
                        ],
                    );
                }
            });
        }
    } else if let Some((_, at)) = haunted_guard::target(world, mob) {
        combat::face(mob, own.position, at);
    }
    match (attack, frame) {
        (Attack::Roar, 1) => {
            effects.play_sound(
                world,
                own.position,
                "legendary_monsters:ancient_guardian_roar",
                5,
                4.0,
                0.75,
            );
        }
        (Attack::Tail, 7) => {
            effects.play_sound(
                world,
                own.position,
                "legendary_monsters:posessed_paladin_spin",
                5,
                2.0,
                1.0,
            );
        }
        (Attack::Tail, 16) => strike(world, mob, own, true),
        (Attack::Shockwaves, 12 | 37) => {
            effects.play_sound(
                world,
                own.position,
                "minecraft:entity.dragon_fireball.explode",
                5,
                2.0,
                1.0,
            );
            strike(world, mob, own, false);
            terrain_attacks::shockwave_ring(
                world,
                mob,
                own.position,
                2.5,
                6,
                std::f64::consts::TAU / 5.0,
            );
        }
        (Attack::Shockwaves, 13 | 40) => terrain_attacks::shockwave_ring(
            world,
            mob,
            own.position,
            3.5,
            11,
            std::f64::consts::PI / 5.0,
        ),
        (Attack::Shockwaves, 16 | 43) => terrain_attacks::shockwave_ring(
            world,
            mob,
            own.position,
            4.5,
            14,
            std::f64::consts::PI / 10.0,
        ),
        _ => {}
    }
}

fn strike(world: World<'_>, mob: Entity<'_>, own: EntityView, tail: bool) {
    let (Some(ai), Some(mobs), Some(effects)) = (MOB_AI.get(), MOBS.get(), EFFECTS.get()) else {
        return;
    };
    let (radius, arc, damage) = if tail {
        (5.0, 180.0, 10.0)
    } else {
        (2.0, 360.0, 7.0)
    };
    arena::sweep(world, mob, radius, 3.0, arc, |victim, view, [x, _, z]| {
        if allied(mob, victim) || mobs.passengers(mob).contains(&victim.id()) {
            return;
        }
        ai.attack(world, mob, victim.id(), damage);
        if tail {
            effects.play_sound(
                world,
                own.position,
                "legendary_monsters:posessed_paladin_attack",
                5,
                2.0,
                1.0,
            );
            let scale = 2.0 / (x * x + z * z).max(1.0e-4);
            combat::motion(
                victim,
                [
                    view.motion[0] + x * scale,
                    view.motion[1] + 0.5,
                    view.motion[2] + z * scale,
                ],
            );
        }
        if view.kind & ENTITY_PLAYER != 0 && victim.flags() & ENTITY_BLOCKING != 0 {
            combat::disable_shield(victim, 40);
        }
    });
}

pub const fn owns_goal(key: u64) -> bool {
    matches!(key, TARGET | ATTACK | CHASE | FLOAT)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    match key {
        TARGET => {
            if phase == goal_phase::TICK {
                targeting(world, mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        ATTACK => attack(phase, world, mob),
        FLOAT => crate::wilds::float_goal(phase, world, mob),
        CHASE => {
            let inactive = companions::command(mob) == Some(1)
                || MOBS
                    .get()
                    .is_some_and(|mobs| !mobs.passengers(mob).is_empty());
            if inactive && phase == goal_phase::CONTINUE {
                return false;
            }
            arena::chase(
                phase,
                world,
                mob,
                inactive,
                || STATE.with(mob, |state| state.repath).unwrap_or(u64::MAX),
                |repath| {
                    STATE.with(mob, |state| state.repath = repath);
                },
            )
        }
        _ => false,
    }
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let ai = MOB_AI.get().ok_or(RegistrationError::InvalidDefinition)?;
    let kind = companions::SKELORAPTOR;
    for (key, priority, controls) in [
        (FLOAT, 0, goal_control::JUMP),
        (TARGET, 1, goal_control::TARGET),
        (
            ATTACK,
            1,
            goal_control::MOVE | goal_control::LOOK | goal_control::JUMP,
        ),
        (CHASE, 2, goal_control::MOVE | goal_control::LOOK),
    ] {
        ai.add_goal(
            registry,
            &Goal {
                kind,
                key,
                priority,
                controls,
            },
        )?;
    }
    Ok(())
}
