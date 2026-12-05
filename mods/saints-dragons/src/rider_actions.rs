//! Physical key bindings from DragonRideInputHandler in Saint's Dragons 0.9.88.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    entities::Entity,
    player_actions::{self, ACTION_HELD, ACTION_PRESSED, ACTION_RELEASED, PlayerActions},
};

static ACTIONS: OnceLock<PlayerActions> = OnceLock::new();
// A companion sends repeated held phases. Expire a lost release, and keep
// input scoped to the actual controlling passenger and mount.
const MOVEMENT_LEASE: u64 = 12;
pub(crate) fn movement_slot(action: &str) -> Option<usize> {
    match action {
        "saintsdragons:ascend" => Some(0),
        "saintsdragons:descend" => Some(1),
        "saintsdragons:accelerate" => Some(2),
        player_actions::MOUNTED_USE => Some(3),
        _ => None,
    }
}

pub(crate) fn held_recently(seen: u64, now: u64) -> bool {
    now.checked_sub(seen)
        .is_some_and(|age| age < MOVEMENT_LEASE)
}
static FLIGHT_INPUT: LazyLock<Mutex<HashMap<i32, (i32, Movement)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Default)]
struct Movement {
    until: [Option<u64>; 3],
    pitch_until: Option<u64>,
}

impl Movement {
    fn update(&mut self, action: &str, phase: u8, now: u64) -> bool {
        if action == player_actions::MOUNTED_USE {
            self.pitch_until = (phase != ACTION_RELEASED).then_some(now + MOVEMENT_LEASE);
            return true;
        }
        let index = match action {
            "saintsdragons:ascend" => 0,
            "saintsdragons:descend" => 1,
            "saintsdragons:accelerate" => 2,
            _ => return false,
        };
        self.until[index] = (phase != ACTION_RELEASED).then_some(now + MOVEMENT_LEASE);
        true
    }

    fn active(&self, now: u64) -> [bool; 3] {
        self.until
            .map(|until| until.is_some_and(|until| now < until))
    }

    fn key_pitch(&self, now: u64) -> bool {
        self.pitch_until.is_some_and(|until| now < until)
    }
}

pub(crate) fn flight_movement(mount: Entity<'_>, rider: Entity<'_>) -> [bool; 3] {
    let now = moddedmc_api::tick_count();
    let input = FLIGHT_INPUT.lock().unwrap_or_else(PoisonError::into_inner);
    input
        .get(&mount.id())
        .filter(|(id, _)| *id == rider.id())
        .map_or([false; 3], |(_, movement)| movement.active(now))
}

pub(crate) fn clear_flight_movement(mount: Entity<'_>) {
    FLIGHT_INPUT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&mount.id());
}

pub(crate) fn cinder_accelerating(mount: Entity<'_>) -> bool {
    FLIGHT_INPUT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&mount.id())
        .is_some_and(|(_, movement)| movement.active(moddedmc_api::tick_count())[2])
}

pub(crate) fn cinder_key_pitch(mount: Entity<'_>, rider: Entity<'_>) -> bool {
    FLIGHT_INPUT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&mount.id())
        .is_some_and(|(id, movement)| {
            *id == rider.id() && movement.key_pitch(moddedmc_api::tick_count())
        })
}

fn remember_flight_movement(mount: Entity<'_>, rider: Entity<'_>, action: &str, phase: u8) -> bool {
    if !matches!(
        action,
        "saintsdragons:ascend"
            | "saintsdragons:descend"
            | "saintsdragons:accelerate"
            | player_actions::MOUNTED_USE
    ) {
        return false;
    }
    let mut input = FLIGHT_INPUT.lock().unwrap_or_else(PoisonError::into_inner);
    let now = moddedmc_api::tick_count();
    input.retain(|_, (_, movement)| {
        movement.key_pitch(now) || movement.active(now).into_iter().any(|active| active)
    });
    let (id, movement) = input.entry(mount.id()).or_default();
    if *id != rider.id() {
        *id = rider.id();
        *movement = Movement::default();
    }
    movement.update(action, phase, now)
}
const ALL: u8 = ACTION_PRESSED | ACTION_HELD | ACTION_RELEASED;
const KEYS: &[(&str, &str, u8)] = &[
    ("ascend", "key.keyboard.unknown", ALL),
    ("descend", "key.keyboard.left.alt", ALL),
    ("accelerate", "key.keyboard.unknown", ALL),
    ("ability_tertiary", "key.keyboard.g", ALL),
    ("ability_primary", "key.keyboard.r", ALL),
    ("ability_secondary", "key.keyboard.h", ALL),
    ("toggle_melee", "key.keyboard.x", ACTION_PRESSED),
    ("flex", "ctrl+key.keyboard.4", ACTION_PRESSED),
    ("open_inventory", "key.keyboard.i", ACTION_PRESSED),
    // Vanilla movement input already follows the player's Space/WASD bindings.
    // Optional alternate bindings must not shadow those vanilla mappings.
    ("dragonlord_jump", "key.keyboard.unknown", ACTION_PRESSED),
    (
        "blood_tempest_forward",
        "key.keyboard.unknown",
        ACTION_PRESSED,
    ),
    ("blood_tempest_back", "key.keyboard.unknown", ACTION_PRESSED),
    ("blood_tempest_left", "key.keyboard.unknown", ACTION_PRESSED),
    (
        "blood_tempest_right",
        "key.keyboard.unknown",
        ACTION_PRESSED,
    ),
];

pub fn start() -> Result<(), InterfaceUnavailable> {
    let actions = player_actions::require()?;
    actions.require_mounted()?;
    let _ = ACTIONS.set(actions);
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let actions = ACTIONS.get().ok_or(RegistrationError::InvalidDefinition)?;
    for &(name, key, phases) in KEYS {
        actions.add(
            reg,
            &format!("saintsdragons:{name}"),
            &format!("key.saintsdragons.{name}"),
            key,
            phases,
            rider_action,
        )?;
    }
    for id in [player_actions::MOUNTED_ATTACK, player_actions::MOUNTED_USE] {
        actions.subscribe(reg, id, ALL, rider_action)?;
    }
    for id in [
        player_actions::MOUNTED_INVENTORY,
        player_actions::DOUBLE_TAP_FORWARD,
        player_actions::DOUBLE_TAP_BACK,
        player_actions::DOUBLE_TAP_LEFT,
        player_actions::DOUBLE_TAP_RIGHT,
    ] {
        actions.subscribe(reg, id, ACTION_PRESSED, rider_action)?;
    }
    Ok(())
}

fn rider_action(world: World<'_>, player: Entity<'_>, action: &str, phase: u8) {
    let Some(vehicle) = player.vehicle() else {
        if phase == ACTION_PRESSED {
            crate::player_moves::action(world, player, action);
        }
        return;
    };
    let Some(entities) = crate::ENTITIES.get() else {
        return;
    };
    let Some(mobs) = crate::MOBS.get() else {
        return;
    };
    let _ = entities.with_entity(world, vehicle, |dragon| {
        if matches!(
            action,
            "saintsdragons:open_inventory" | player_actions::MOUNTED_INVENTORY
        ) {
            if phase == ACTION_PRESSED {
                crate::taming::cargo::open(world, player, dragon);
            }
            return;
        }
        // DragonRideInputHandler uses the sword binding whenever the player
        // is not controlling a rideable dragon (including other mounts).
        if action == "saintsdragons:ability_primary" && phase == ACTION_PRESSED {
            let controlled = mobs
                .kind(dragon)
                .is_some_and(|kind| crate::spawns::DRAGONS.contains(&kind))
                && if crate::taming::is_tamed(dragon) {
                    crate::taming::is_owner(dragon, player)
                } else {
                    matches!(mobs.game_mode(player), Some(1 | 3))
                };
            if !controlled {
                crate::player_moves::action(world, player, action);
                // Preserve the wild Varasuchus rodeo controls and other existing mounted dispatch.
                if !mobs
                    .kind(dragon)
                    .is_some_and(|kind| crate::spawns::DRAGONS.contains(&kind))
                {
                    return;
                }
            }
        }
        if mobs.kind(dragon) == Some("saintsdragons:raevyx") {
            crate::combat_raevyx::rider_action(world, dragon, player, action, phase);
            return;
        }
        if mobs.kind(dragon) == Some("saintsdragons:volitans") {
            crate::combat_volitans::rider_input(world, dragon, player, action, phase);
            return;
        }
        if mobs.kind(dragon) == Some("saintsdragons:varasuchus") {
            crate::combat_varasuchus::rider_action(world, dragon, player, action, phase);
            return;
        }
        if mobs.kind(dragon) == Some("saintsdragons:nulljaw") {
            if action != player_actions::MOUNTED_USE
                && mobs.passengers(dragon).first() == Some(&player.id())
                && crate::taming::is_owner(dragon, player)
                && !crate::eggs::is_juvenile(dragon)
                && remember_flight_movement(dragon, player, action, phase)
            {
                return;
            }
            crate::combat_nulljaw::rider_action(world, dragon, player, action, phase);
            return;
        }
        if mobs.kind(dragon) == Some("saintsdragons:stegonaut") {
            crate::combat_stegonaut::rider_action(world, dragon, player, action, phase);
            return;
        }
        if mobs.kind(dragon) == Some("saintsdragons:atroxiia") {
            crate::combat_atroxiia::rider_action(world, player, dragon, action, phase);
            return;
        }
        if mobs.kind(dragon) == Some("saintsdragons:ignivorus") {
            crate::combat_ignivorus::rider_action(world, dragon, player, action, phase);
            return;
        }
        if mobs.kind(dragon) == Some(crate::CINDERVANE) {
            if mobs.passengers(dragon).first() == Some(&player.id())
                && crate::taming::is_owner(dragon, player)
                && !crate::eggs::is_juvenile(dragon)
                && remember_flight_movement(dragon, player, action, phase)
            {
                return;
            }
            crate::combat::rider_action(world, dragon, player, action, phase);
            return;
        }
        if phase != ACTION_HELD
            && mobs
                .kind(dragon)
                .is_some_and(|kind| kind.starts_with("saintsdragons:"))
        {
            moddedmc_api::info(&format!(
                "saintsdragons: rider action {action} phase {phase}"
            ));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cindervane_pitch_lock_tracks_held_use_independently() {
        let mut input = Movement::default();
        assert!(input.update(player_actions::MOUNTED_USE, ACTION_PRESSED, 10));
        assert!(input.key_pitch(10));
        assert_eq!(input.active(10), [false; 3]);
        assert!(input.update(player_actions::MOUNTED_USE, ACTION_HELD, 20));
        assert!(input.key_pitch(30));
        assert!(!input.key_pitch(32));
        input.update(player_actions::MOUNTED_USE, ACTION_RELEASED, 31);
        assert!(!input.key_pitch(31));
    }

    #[test]
    fn movement_phases_are_independent_and_lost_releases_expire() {
        let mut input = Movement::default();
        assert!(input.update("saintsdragons:descend", ACTION_PRESSED, 10));
        assert!(input.update("saintsdragons:accelerate", ACTION_HELD, 12));
        assert_eq!(input.active(12), [false, true, true]);
        assert!(input.update("saintsdragons:descend", ACTION_RELEASED, 13));
        assert_eq!(input.active(13), [false, false, true]);
        assert!(input.update("saintsdragons:accelerate", ACTION_HELD, 20));
        assert_eq!(input.active(24), [false, false, true]);
        assert_eq!(input.active(32), [false; 3]);
        assert!(!input.update("saintsdragons:ability_primary", ACTION_PRESSED, 25));
        assert!(held_recently(20, 31));
        assert!(!held_recently(20, 32));
        assert!(!held_recently(20, 1));
    }
}
