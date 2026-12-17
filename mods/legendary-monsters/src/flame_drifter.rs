//! Space Station Flame Drifter, Legendary Monsters 2.2.4. The Blaze is only
//! its carrier: replacing the vanilla goals must not leave it inert.
use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    entities::Entity,
    mob_ai::{Goal, goal_control, goal_phase},
    mobs,
};

use crate::{EFFECTS, ENTITIES, MOB_AI, MOBS, arena, endersent, wandering_eye, wilds};

pub const ID: &str = "legendary_monsters:flame_drifter";
const TARGET: u64 = 0x4c4d_9901;
const CHASE: u64 = 0x4c4d_9902;
const LOOK: u64 = 0x4c4d_9903;

static STATES: arena::Runtime<State> = arena::Runtime::new();

#[derive(Default)]
struct State {
    targeting: arena::TargetState,
    repath: u64,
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
    let Some(previous) = STATES.with(mob, |state| state.targeting) else {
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

pub const fn owns_goal(key: u64) -> bool {
    matches!(key, TARGET | CHASE | LOOK)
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
