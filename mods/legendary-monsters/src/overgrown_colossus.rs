//! Overgrown Colossus 2.2.4: persisted sleep and the first wake transition.
//! This slice does not implement the release's subsequent attack states.
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    entities::Entity,
    mob_ai::{Goal, goal_control, goal_phase},
    mobs, tags,
};

use crate::{EFFECTS, MOB_AI, MOBS, arena, haunted_guard};

pub const ID: &str = "legendary_monsters:overgrown_colossus";
const TARGET: u64 = 0x4c4d_9a01;
const WAKE: u64 = 0x4c4d_9a04;
const SLEEP: u64 = 0x4c4d_9a05;
const MARKER: &[u8; 4] = b"LMC\x01";
const WAKE_TICKS: u8 = 20;
static STATES: arena::Runtime<State> = arena::Runtime::new();

#[derive(Default, Debug, PartialEq)]
struct Saved {
    asleep: bool,
    variant: i32,
    stun: i32,
}

impl Saved {
    fn from_structure(nbt: &[u8]) -> Option<Self> {
        let fields = fastnbt::from_bytes::<HashMap<String, Value>>(nbt).ok()?;
        let number = |key| match fields.get(key) {
            Some(Value::Int(value)) => *value,
            _ => 0,
        };
        Some(Self {
            asleep: fields.get("is_Sleep") == Some(&Value::Byte(1)),
            variant: number("TextureVariant"),
            stun: number("StunCooldown"),
        })
    }

    fn encode(&self) -> [u8; 13] {
        let mut bytes = [0; 13];
        bytes[..4].copy_from_slice(MARKER);
        bytes[4] = u8::from(self.asleep);
        bytes[5..9].copy_from_slice(&self.variant.to_le_bytes());
        bytes[9..].copy_from_slice(&self.stun.to_le_bytes());
        bytes
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != 13 || !bytes.starts_with(MARKER) || bytes[4] > 1 {
            return None;
        }
        Some(Self {
            asleep: bytes[4] != 0,
            variant: i32::from_le_bytes(bytes[5..9].try_into().ok()?),
            stun: i32::from_le_bytes(bytes[9..].try_into().ok()?),
        })
    }
}

pub(crate) fn spawned_from_structure(mob: Entity<'_>, nbt: &[u8]) {
    if let (Some(mobs), Some(saved)) = (MOBS.get(), Saved::from_structure(nbt)) {
        mobs.set_state(mob, &saved.encode());
    }
}

fn load(mob: Entity<'_>) -> Option<Saved> {
    Saved::decode(&MOBS.get()?.state(mob)?)
}

pub(crate) fn sleeping(mob: Entity<'_>) -> bool {
    load(mob).is_some_and(|saved| saved.asleep)
}

// Do not change awake damage filters or cap policy in this lifecycle slice.
pub(crate) fn damage_allowed(mob: Entity<'_>, damage: &str) -> bool {
    !sleeping(mob)
        || tags::require().is_ok_and(|tags| {
            tags.contains("damage_type", "minecraft:bypasses_invulnerability", damage)
        })
}

#[derive(Default)]
struct State {
    targeting: arena::TargetState,
    wake_frame: u8,
}

impl State {
    fn stop_wake(&mut self) -> bool {
        let complete = self.wake_frame >= WAKE_TICKS;
        self.wake_frame = 0;
        complete
    }
}

fn wake_distance(distance: f64) -> bool {
    (0.0..15.0).contains(&distance)
}

fn can_wake(world: World<'_>, mob: Entity<'_>) -> bool {
    sleeping(mob)
        && mob.view().is_some_and(|view| {
            haunted_guard::target(world, mob).is_some_and(|(_, at)| {
                wake_distance(arena::distance_squared(view.position, at).sqrt())
            })
        })
}

fn finish_wake(mob: Entity<'_>) {
    if let (Some(mobs), Some(mut saved)) = (MOBS.get(), load(mob)) {
        saved.asleep = false;
        mobs.set_state(mob, &saved.encode());
    }
}

fn wake_goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    match phase {
        goal_phase::CAN_START => can_wake(world, mob),
        goal_phase::CONTINUE => {
            sleeping(mob) && STATES.with(mob, |s| s.wake_frame < WAKE_TICKS) == Some(true)
        }
        goal_phase::START => {
            STATES.with(mob, |s| s.wake_frame = 0);
            arena::hold(mob);
            false
        }
        goal_phase::TICK => {
            STATES.with(mob, |s| s.wake_frame = s.wake_frame.saturating_add(1));
            arena::hold(mob);
            false
        }
        goal_phase::STOP => {
            if STATES.with(mob, State::stop_wake) == Some(true) {
                finish_wake(mob);
            }
            false
        }
        _ => false,
    }
}

pub const fn owns_goal(key: u64) -> bool {
    matches!(key, TARGET | WAKE | SLEEP)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    match key {
        TARGET => {
            if phase == goal_phase::START
                && let Some(mobs) = MOBS.get()
            {
                mobs.make_persistent(mob);
            }
            // The existing carrier's awake AI is outside this wake-only change.
            // Acquire the actual release-priority target solely while asleep.
            if phase == goal_phase::TICK
                && sleeping(mob)
                && let Some(previous) = STATES.with(mob, |state| state.targeting)
            {
                let next =
                    arena::select_target(world, mob, previous, 2, arena::player_and_golem_priority);
                STATES.with(mob, |state| state.targeting = next);
            }
            sleeping(mob) && matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        WAKE => wake_goal(phase, world, mob),
        SLEEP => {
            if matches!(phase, goal_phase::START | goal_phase::TICK) {
                arena::hold(mob);
            }
            sleeping(mob) && matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        _ => false,
    }
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let ai = MOB_AI.get().ok_or(missing)?;
    let effects = EFFECTS.get().ok_or(missing)?;
    let wake = goal_control::MOVE | goal_control::LOOK | goal_control::JUMP;
    for (key, priority, controls) in [
        (TARGET, 1, goal_control::TARGET),
        (WAKE, 0, wake),
        (SLEEP, 1, wake),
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
    fn structure_and_reload_preserve_only_the_saved_wake_fields()
    -> Result<(), Box<dyn std::error::Error>> {
        let nbt = fastnbt::to_bytes(&HashMap::from([
            ("is_Sleep", Value::Byte(1)),
            ("TextureVariant", Value::Int(1)),
            ("StunCooldown", Value::Int(45)),
        ]))?;
        let from_spawn = Saved::from_structure(&nbt).ok_or("missing structure sleep state")?;
        let mut on_reload = Saved::decode(&from_spawn.encode()).ok_or("missing saved state")?;
        assert!(on_reload.asleep);
        on_reload.asleep = false;
        assert_eq!(
            Saved::decode(&on_reload.encode()),
            Some(Saved {
                asleep: false,
                variant: 1,
                stun: 45,
            })
        );
        assert!(Saved::decode(&from_spawn.encode()[..12]).is_none());
        assert!(Saved::decode(&[0; 13]).is_none());
        Ok(())
    }

    #[test]
    fn wake_requires_strict_range_and_survives_no_partial_clock() {
        assert!(wake_distance(14.99));
        assert!(!wake_distance(15.0));
        assert!(!wake_distance(f64::NAN));
        let mut interrupted = State {
            wake_frame: WAKE_TICKS - 1,
            ..State::default()
        };
        assert!(!interrupted.stop_wake());
        assert_eq!(interrupted.wake_frame, 0);
        interrupted.wake_frame = WAKE_TICKS;
        assert!(interrupted.stop_wake());
        assert_eq!(State::default().wake_frame, 0);
    }
}
