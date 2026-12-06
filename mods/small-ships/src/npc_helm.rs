//! Consume a short-lived NPC sail request through the normal helm tick.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use moddedmc_api::{entities::Entity, services::ship_operator::Vessel, tick_count};

use crate::{API, Ship, config};

struct Request {
    carrier: [u8; 16],
    driver: i32,
    rider: [u8; 16],
    setting: u8,
    tick: u64,
}

static PENDING: LazyLock<Mutex<HashMap<i32, Request>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn vessel(actor: Entity<'_>) -> Option<Vessel> {
    let data = API.get()?.actors.data(actor)?;
    let ship = serde_json::from_slice::<Ship>(&data)
        .ok()
        .filter(Ship::valid)?;
    Some(Vessel {
        yaw: ship.yaw,
        sail: ship.sail,
        hull: u8::try_from(ship.kind).ok()?,
    })
}

pub(crate) fn admitted_rider(actor: Entity<'_>, rider: Entity<'_>) -> bool {
    rider.as_player().is_none()
        && actor.seat_occupant(0) == Some(rider.id())
        && rider.vehicle() == Some(actor.id())
        && API
            .get()
            .and_then(|api| api.mobs.kind(rider))
            .is_some_and(|kind| config::get().can_drive(false, kind))
}

pub(crate) fn request(actor: Entity<'_>, rider: Entity<'_>, setting: u8) -> bool {
    let Some(api) = API.get() else { return false };
    if !admitted_rider(actor, rider) {
        return false;
    }
    let (Some(carrier), Some(rider_uuid), Ok(mut pending)) =
        (api.mobs.uuid(actor), api.mobs.uuid(rider), PENDING.lock())
    else {
        return false;
    };
    let tick = tick_count();
    if pending.len() >= 1024 {
        pending.retain(|_, input| tick.saturating_sub(input.tick) <= 2);
        if pending.len() >= 1024 && !pending.contains_key(&actor.id()) {
            return false;
        }
    }
    pending.insert(
        actor.id(),
        Request {
            carrier,
            driver: rider.id(),
            rider: rider_uuid,
            setting,
            tick,
        },
    );
    true
}

pub(crate) fn take(
    world: moddedmc_api::content::World<'_>,
    actor: moddedmc_api::native_entity::Actor<'_>,
    driver: Option<i32>,
) -> Option<u8> {
    let request = PENDING.lock().ok()?.remove(&actor.entity.id())?;
    if request.carrier != actor.uuid
        || driver != Some(request.driver)
        || tick_count().saturating_sub(request.tick) > 2
    {
        return None;
    }
    let api = API.get()?;
    api.entities
        .with_entity(world, request.driver, |rider| {
            (api.mobs.uuid(rider) == Some(request.rider)).then_some(request.setting)
        })
        .flatten()
}
