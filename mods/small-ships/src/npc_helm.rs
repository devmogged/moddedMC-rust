//! Consume a short-lived NPC sail request through the normal helm tick.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use moddedmc_api::{
    content::World,
    entities::Entity,
    native_entity::{self, DataEdit, PayloadEdit},
    services::ship_operator::{SupplyStatus, Vessel},
    tick_count,
};

use crate::{API, LIVE, SHIP_ACTION_LOCK, Ship, cargo, config, supplies};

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

const CANNON_BALL: &str = "smallships:cannon_ball";

fn cannon_balls(pages: &[cargo::CargoPage]) -> u32 {
    pages
        .iter()
        .flat_map(cargo::CargoPage::slots)
        .filter_map(|stack| match stack.get("count")? {
            fastnbt::Value::Int(count)
                if supplies::id(stack) == Some(CANNON_BALL) && (1..=99).contains(count) =>
            {
                Some(*count as u32)
            }
            _ => None,
        })
        .sum()
}

fn hull_damage(ship: &Ship) -> f32 {
    ship.hull_damage
        .unwrap_or_else(|| ship.saved_hull_max() - ship.health)
}

pub(crate) fn supply_status(actor: Entity<'_>) -> Option<SupplyStatus> {
    let raw = API.get()?.actors.data(actor)?;
    let ship = serde_json::from_slice::<Ship>(&raw)
        .ok()
        .filter(Ship::valid)?;
    if !ship.wreck.afloat() {
        return None;
    }
    let pages = cargo::pages(actor, ship.kind)?;
    Some(SupplyStatus {
        hull_damage: hull_damage(&ship),
        speed: ship.speed,
        cannon_balls: cannon_balls(&pages),
        has_cannons: !crate::cannons(actor)?.guns.is_empty(),
        cargo_space: pages
            .iter()
            .flat_map(cargo::CargoPage::slots)
            .any(supplies::Stack::is_empty),
    })
}

pub(crate) fn supply(
    world: World<'_>,
    actor: Entity<'_>,
    rider: Entity<'_>,
    ammo: Option<&[u8]>,
    debit: PayloadEdit<'_>,
) -> bool {
    let apply = || -> Option<bool> {
        let _guard = SHIP_ACTION_LOCK.lock().ok()?;
        if !admitted_rider(actor, rider) || crate::dockyard::working(world, actor) {
            return None;
        }
        let api = API.get()?;
        let transaction = native_entity::require_rider_data_transaction().ok()?;
        let before = api.actors.data(actor)?;
        let mut ship = serde_json::from_slice::<Ship>(&before)
            .ok()
            .filter(Ship::valid)?;
        if !ship.wreck.afloat() {
            return None;
        }
        if let Some(ammo) = ammo {
            let stack: supplies::Stack = fastnbt::from_bytes(ammo).ok()?;
            if supplies::id(&stack) != Some(CANNON_BALL)
                || !matches!(stack.get("count"), Some(fastnbt::Value::Int(1..=64)))
            {
                return None;
            }
            let mut pages = cargo::pages(actor, ship.kind)?;
            if cannon_balls(&pages) >= 128 {
                return None;
            }
            for page in &mut pages {
                if page.insert_first_empty(&stack) {
                    let replacement = page.replacement()??;
                    return Some(transaction.compare(
                        world,
                        actor,
                        rider,
                        None,
                        debit,
                        &[DataEdit {
                            key: &page.key,
                            expected: page.before.as_deref(),
                            replacement: Some(&replacement),
                        }],
                    ));
                }
            }
            return None;
        }
        let damage = hull_damage(&ship);
        if damage <= 10. {
            return None;
        }
        let repaired = (damage - (10 + world.random_int(5)?) as f32).max(0.);
        ship.hull_damage = Some(repaired);
        ship.health = ship.saved_hull_max() - repaired;
        let after = serde_json::to_vec(&ship).ok()?;
        if !transaction.compare(
            world,
            actor,
            rider,
            Some(PayloadEdit {
                expected: &before,
                replacement: &after,
            }),
            debit,
            &[],
        ) {
            return Some(false);
        }
        if let Ok(mut live) = LIVE.lock()
            && let Some(live) = live.get_mut(&actor.id())
        {
            live.health = ship.health;
        }
        if let Some(view) = actor.view() {
            let [x, y, z] = view.position;
            for (offset, sound) in [
                (1., "minecraft:block.wood.hit"),
                (2., "minecraft:block.wood.place"),
            ] {
                api.effects.play_sound(
                    world,
                    [x, y + offset, z],
                    sound,
                    moddedmc_api::abi::SOUND_BLOCKS,
                    1.,
                    rand::random_range(0.9..1.1),
                );
            }
        }
        Some(true)
    };
    apply().unwrap_or(false)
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
