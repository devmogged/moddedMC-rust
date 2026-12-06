//! Release sail key: the driver toggles canvas with a rebindable R action.
use crate::{
    API, LIVE, SHIP_ACTION_LOCK, audio, cannon_controls, current_seats, dockyard, ship::Ship,
};
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    entities::Entity,
    player_actions::{self, ACTION_HELD, ACTION_PRESSED, ACTION_RELEASED, PlayerActions},
};
use std::sync::OnceLock;

static ACTIONS: OnceLock<PlayerActions> = OnceLock::new();
const TOGGLE: &str = "smallships:ship_sail";
const BARREL: &str = "smallships:cannon_barrel_enter";

pub fn start() -> Result<(), InterfaceUnavailable> {
    let _ = ACTIONS.set(player_actions::require()?);
    let _ = cannon_controls::PRESENTATION.set(moddedmc_api::client_presentation::require()?);
    Ok(())
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let actions = ACTIONS.get().ok_or(RegistrationError::InvalidDefinition)?;
    for (id, label, key, phases) in [
        (
            TOGGLE,
            "key.smallships.ship_sail",
            "key.keyboard.r",
            ACTION_PRESSED,
        ),
        (
            BARREL,
            "key.smallships.cannon_barrel_enter",
            "key.keyboard.f",
            ACTION_PRESSED,
        ),
        (
            cannon_controls::AIM,
            "Aim ship cannon",
            "moddedmc:mounted_use",
            ACTION_PRESSED | ACTION_HELD,
        ),
        (
            cannon_controls::FIRE,
            "Fire ship cannon",
            "moddedmc:mounted_jump",
            ACTION_PRESSED | ACTION_HELD,
        ),
    ] {
        if id == cannon_controls::AIM {
            actions.add_mounted_pointer(
                registry,
                id,
                label,
                key,
                phases | ACTION_RELEASED,
                action,
                pointer,
            )?;
        } else {
            actions.add(registry, id, label, key, phases, action)?;
        }
    }
    Ok(())
}

fn permitted_action(id: &str, phase: u8) -> bool {
    id == TOGGLE && phase == ACTION_PRESSED
}

fn pointer(world: World<'_>, player: Entity<'_>, id: &str, motion: [f32; 2], wheel: i8) {
    if id == cannon_controls::AIM
        && let Some(api) = API.get()
    {
        let input = Some(cannon_controls::Pointer { motion, wheel });
        if !crate::ground_cannon::action(api, world, player, true, true, input) {
            cannon_controls::act(api, world, player, true, true, input);
        }
    }
}

fn action(world: World<'_>, player: Entity<'_>, id: &str, phase: u8) {
    if id == BARREL && phase == ACTION_PRESSED {
        if let Some(api) = API.get() {
            crate::ground_cannon::enter_barrel(api, world, player);
        }
        return;
    }
    if id == cannon_controls::AIM && phase == ACTION_RELEASED {
        if let Some(api) = API.get() {
            crate::ground_cannon::release(api, world, player);
            cannon_controls::release(api, player);
        }
        return;
    }
    if matches!(id, cannon_controls::AIM | cannon_controls::FIRE)
        && matches!(phase, ACTION_PRESSED | ACTION_HELD)
    {
        if let Some(api) = API.get() {
            if crate::ground_cannon::action(
                api,
                world,
                player,
                id == cannon_controls::AIM,
                phase == ACTION_HELD,
                None,
            ) {
                return;
            }
            cannon_controls::act(
                api,
                world,
                player,
                id == cannon_controls::AIM,
                phase == ACTION_HELD,
                None,
            );
        }
        return;
    }
    if !permitted_action(id, phase) {
        return;
    }
    let (Some(api), Some(vehicle)) = (API.get(), player.vehicle()) else {
        return;
    };
    let _guard = SHIP_ACTION_LOCK.lock().unwrap();
    let Some((uuid, kind)) = LIVE
        .lock()
        .unwrap()
        .get(&vehicle)
        .map(|live| (live.uuid, live.kind))
    else {
        return;
    };
    api.entities.with_entity(world, vehicle, |entity| {
        if api.mobs.uuid(entity) != Some(uuid) || dockyard::working(world, entity) {
            return;
        }
        let passengers = api.mobs.passengers(entity);
        if !passengers.contains(&player.id())
            || player.vehicle() != Some(vehicle)
            || current_seats(api, world, entity)
                .is_none_or(|(_, driver)| driver != Some(player.id()))
        {
            return;
        }
        let Some(mut ship) = api
            .actors
            .data(entity)
            .and_then(|data| serde_json::from_slice::<Ship>(&data).ok())
            .filter(|ship| ship.valid() && ship.kind == kind && ship.wreck.afloat())
        else {
            return;
        };
        // Sailable.java:116-124: no sail toggle while tied.
        if crate::leash::held(api, entity) {
            return;
        }
        ship.toggle_sail();
        if serde_json::to_vec(&ship).is_ok_and(|bytes| api.actors.set_data(entity, &bytes)) {
            audio::sail(api.effects, world, entity, ship.sail);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_press_of_registered_sail_key_is_admitted() {
        assert!(permitted_action(TOGGLE, ACTION_PRESSED));
        assert!(!permitted_action(TOGGLE, player_actions::ACTION_HELD));
        assert!(!permitted_action(TOGGLE, player_actions::ACTION_RELEASED));
        assert!(!permitted_action("other:ship_sail", ACTION_PRESSED));
    }
}
