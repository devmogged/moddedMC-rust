use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    entities::Entity,
    mob_ai::{self, Goal, goal_control, goal_phase},
    mobs,
};

use crate::{EFFECTS, ENTITIES, MOB_AI, MOBS, ancient_guardian::combat, arena, haunted_guard};

pub const ID: &str = "legendary_monsters:stratling";
const CLOUD_GOLEM: &str = "legendary_monsters:cloud_golem";
const TARGET: u64 = 0x4c4d_9710;
const ATTACK: u64 = 0x4c4d_9711;
const CHASE: u64 = 0x4c4d_9712;
const STROLL: u64 = 0x4c4d_9713;
const FOLLOW_RANGE: f64 = 20.0;
const ALERT_INTERVAL: u8 = 100;
static STATE: arena::Runtime<State> = arena::Runtime::new();

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Attack {
    #[default]
    Idle,
    Slap,
    Uppercut,
}

impl Attack {
    const fn duration(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Slap => 25,
            Self::Uppercut => 35,
        }
    }
}

#[derive(Default)]
struct State {
    targeting: arena::TargetState,
    repath: u64,
    alert: u8,
    pending: Attack,
    attack: Attack,
    frame: u8,
    destination: Option<[f64; 3]>,
}

fn attack(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    match phase {
        goal_phase::CAN_START => {
            let (Some(view), Some((_, at))) = (mob.view(), haunted_guard::target(world, mob))
            else {
                return false;
            };
            let distance = arena::distance_squared(view.position, at).sqrt();
            let roll = || {
                mob.combat_random_float()
                    .is_some_and(|roll| roll * 40.0 < 16.0)
            };
            let attack = if distance < 3.5 && roll() {
                Attack::Slap
            } else if distance < 5.0 && roll() {
                Attack::Uppercut
            } else {
                Attack::Idle
            };
            STATE.with(mob, |state| state.pending = attack);
            attack != Attack::Idle
        }
        goal_phase::CONTINUE => {
            STATE.with(mob, |state| state.frame < state.attack.duration()) == Some(true)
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
            STATE.with(mob, |state| state.attack = Attack::Idle);
            false
        }
        _ => false,
    }
}

fn attack_frame(world: World<'_>, mob: Entity<'_>) {
    let (Some(ai), Some(mobs), Some(effects), Some(own), Some((attack, frame))) = (
        MOB_AI.get(),
        MOBS.get(),
        EFFECTS.get(),
        mob.view(),
        STATE.with(mob, |state| {
            state.frame += 1;
            (state.attack, state.frame)
        }),
    ) else {
        return;
    };
    let target = haunted_guard::target(world, mob);
    if let Some((_, at)) = target {
        combat::face(mob, own.position, at);
    }
    let (radius, damage) = match (attack, frame) {
        (Attack::Slap, 7) | (Attack::Uppercut, 8) => {
            effects.play_sound(
                world,
                own.position,
                "legendary_monsters:posessed_paladin_swing",
                5,
                1.0,
                2.0,
            );
            if attack == Attack::Uppercut
                && target.is_some_and(|(_, at)| arena::distance_squared(own.position, at) > 3.0)
            {
                let yaw = f64::from(mob.view().map_or(own.yaw, |view| view.yaw)).to_radians();
                combat::motion(
                    mob,
                    [
                        own.motion[0] - yaw.sin() * 1.3,
                        own.motion[1],
                        own.motion[2] + yaw.cos() * 1.3,
                    ],
                );
            }
            return;
        }
        (Attack::Slap, 10) => (3.5, 5.0),
        (Attack::Uppercut, 13) => (3.2, 8.0),
        _ => return,
    };
    arena::sweep(world, mob, radius, 3.0, 180.0, |victim, _, _| {
        if !matches!(mobs.kind(victim), Some(ID | CLOUD_GOLEM)) {
            ai.attack(world, mob, victim.id(), damage);
        }
    });
}

fn targeting(world: World<'_>, mob: Entity<'_>) {
    let (Some(ai), Some(mobs), Some(entities), Some(own), Some(targeting)) = (
        MOB_AI.get(),
        MOBS.get(),
        ENTITIES.get(),
        mob.view(),
        STATE.with(mob, |state| {
            state.alert = state.alert.saturating_sub(1);
            state.targeting
        }),
    ) else {
        return;
    };
    if let Some((id, _)) = haunted_guard::target(world, mob)
        && entities.with_entity(world, id, |target| mobs.kind(target) == Some(CLOUD_GOLEM))
            == Some(true)
    {
        ai.set_target(world, mob, None);
    }
    let targeting =
        arena::select_target_in_range(world, mob, targeting, 3, FOLLOW_RANGE, |actor, kind| {
            arena::player_and_golem_priority(actor, kind).filter(|&rank| rank != 2)
        });
    let Some((id, _)) = haunted_guard::target(world, mob) else {
        STATE.with(mob, |state| state.targeting = targeting);
        return;
    };
    let alert = STATE.with(mob, |state| {
        state.targeting = targeting;
        if state.alert != 0 {
            return false;
        }
        state.alert = ALERT_INTERVAL;
        true
    });
    if alert != Some(true) {
        return;
    }
    let reach = [FOLLOW_RANGE, 10.0, FOLLOW_RANGE];
    let min = std::array::from_fn(|axis| own.position[axis] - reach[axis]);
    let max = std::array::from_fn(|axis| own.position[axis] + 1.0 + reach[axis]);
    entities.with_entity(world, id, |target| {
        for nearby in entities.entities_matching(
            world,
            min,
            max,
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING
                | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                | moddedmc_api::abi::ENTITY_NON_LIVING
                | moddedmc_api::abi::ENTITY_IS_PLAYER,
        ) {
            entities.with_entity(world, nearby, |peer| {
                if mobs.kind(peer) == Some(ID)
                    && ai.target(peer).is_none()
                    && !mobs.allied(peer, target)
                {
                    ai.set_target(world, peer, Some(id));
                }
            });
        }
    });
}

fn stroll(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    match phase {
        goal_phase::CAN_START => {
            if ai.target(mob).is_some() || mob.combat_random_int(80) != Some(0) {
                return false;
            }
            let destination = ai.random_ground_position(mob, 10, 7, false);
            STATE.with(mob, |state| state.destination = destination);
            destination.is_some()
        }
        goal_phase::CONTINUE => haunted_guard::target(world, mob).is_none() && ai.navigating(mob),
        goal_phase::START => {
            if let Some(at) = STATE.with(mob, |state| state.destination.take()).flatten() {
                ai.walk_to(mob, at, 3.0);
            }
            false
        }
        goal_phase::STOP => {
            ai.stop(mob);
            false
        }
        _ => false,
    }
}

pub const fn owns_goal(key: u64) -> bool {
    matches!(key, TARGET | ATTACK | CHASE | STROLL)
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
        CHASE => arena::chase(
            phase,
            world,
            mob,
            false,
            || STATE.with(mob, |state| state.repath).unwrap_or(u64::MAX),
            |repath| {
                STATE.with(mob, |state| state.repath = repath);
            },
        ),
        STROLL => stroll(phase, world, mob),
        _ => false,
    }
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let ai = MOB_AI.get().ok_or(missing)?;
    // StratlingEntity.registerGoals targets golems and retaliates when hurt.
    // The Breeze brain can also acquire the nearest player outside the goal selectors.
    mob_ai::require_target_veto()
        .map_err(|_| missing)?
        .register(registry, |_, mob, _, reason| {
            reason != moddedmc_api::abi::target_reason::CLOSEST_PLAYER
                || MOBS.get().and_then(|mobs| mobs.kind(mob)) != Some(ID)
        })?;
    EFFECTS.get().ok_or(missing)?.mob_sounds(
        registry,
        ID,
        "legendary_monsters:cloud_golem_ambient",
        "legendary_monsters:cloud_golem_hurt",
        "legendary_monsters:cloud_golem_death",
        "minecraft:block.stone.step",
    )?;
    mobs::require_policies()
        .map_err(|_| missing)?
        .set_base_experience_reward(registry, ID, 5)?;
    for (key, priority, controls) in [
        (TARGET, 1, goal_control::TARGET),
        (
            ATTACK,
            1,
            goal_control::MOVE | goal_control::LOOK | goal_control::JUMP,
        ),
        (CHASE, 2, goal_control::MOVE | goal_control::LOOK),
        (STROLL, 5, goal_control::MOVE),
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
