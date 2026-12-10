//! Small Ships helm orders for an admitted captain.
use std::{
    collections::BTreeMap,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use moddedmc_api::{
    abi::{PLAYER_INPUT_LEFT, PLAYER_INPUT_RIGHT},
    content::World,
    entities::{ENTITY_ALIVE, Entity},
    native_entity::{self, PayloadEdit},
    services::ship_operator::{self, SupplyStatus, Vessel},
};

use crate::{
    ENTITIES, MOB_AI, MOBS, ai,
    model::{Class, Order, Recruit},
    orders::TargetOrder,
};

#[derive(Clone, Copy)]
struct FireRequest {
    uuid: [u8; 16],
    owner: [u8; 16],
    epoch: u64,
}

static HAS_FIRE: AtomicBool = AtomicBool::new(false);
static FIRE: Mutex<BTreeMap<(usize, i32), FireRequest>> = Mutex::new(BTreeMap::new());
pub(crate) const CONTACT_RANGE: f64 = 100.;

pub(crate) fn vessel(actor: Entity<'_>) -> Option<Vessel> {
    ship_operator::vessel(actor)
}

pub(crate) fn mounted(world: World<'_>, rider: Entity<'_>, state: &Recruit) -> bool {
    with_helm(world, rider, state, |_, _| ()).is_some()
}

pub(crate) fn supply_station(
    world: World<'_>,
    rider: Entity<'_>,
    state: &Recruit,
) -> Option<([u8; 16], SupplyStatus)> {
    let mobs = MOBS.get()?;
    with_helm(world, rider, state, |ship, _| {
        Some((mobs.uuid(ship)?, ship_operator::supply_status(ship)?))
    })?
}

// None means the helm or its checkpoint provider is unavailable. True means
// another supply pass is needed, including when the durable compare must retry.
pub(crate) fn resupply(world: World<'_>, rider: Entity<'_>, state: &Recruit) -> Option<bool> {
    let mobs = MOBS.get()?;
    with_helm(world, rider, state, |ship, _| {
        let status = ship_operator::supply_status(ship)?;
        let expected = mobs.state(rider)?;
        let current = Recruit::decode(&expected)?;
        if current != *state {
            return Some(true);
        }
        let apply = |next: &Recruit, cargo| {
            ship_operator::supply(
                world,
                ship,
                rider,
                cargo,
                PayloadEdit {
                    expected: &expected,
                    replacement: &next.encode(),
                },
            )
        };
        if status.hull_damage > 10. {
            let mut next = current.clone();
            if let Ok(stacks) = moddedmc_api::stacks::require()
                && crate::inventory::spend_supply(&mut next, |stack| {
                    crate::model::item_id(stack).as_deref() == Some("minecraft:iron_nugget")
                })
                .is_some()
                && crate::inventory::spend_supply(&mut next, |stack| {
                    stacks.in_tag(stack, "minecraft:planks") == Some(true)
                })
                .is_some()
            {
                let _ = apply(&next, None);
                return Some(true);
            }
        }
        if status.cannon_balls < 128 && status.cargo_space {
            let mut next = current;
            if let Some(index) = next.spare_equipment.iter().position(|stack| {
                crate::model::item_id(stack).as_deref() == Some("smallships:cannon_ball")
                    && crate::model::stack_count(stack).is_some_and(|count| count <= 64)
            }) {
                let ammunition = crate::inventory::take_supply_stack(&mut next, index)?;
                let _ = apply(&next, Some(&ammunition));
                return Some(true);
            }
        }
        Some(false)
    })?
}

fn with_helm<T>(
    world: World<'_>,
    rider: Entity<'_>,
    state: &Recruit,
    action: impl FnOnce(Entity<'_>, Vessel) -> T,
) -> Option<T> {
    if state.class != Class::Captain || state.owner.is_none() {
        return None;
    }
    ENTITIES
        .get()?
        .with_entity(world, rider.vehicle()?, |actor| {
            if actor.seat_occupant(0) != Some(rider.id()) {
                return None;
            }
            Some(action(actor, vessel(actor)?))
        })?
}

pub(crate) fn tick(world: World<'_>, rider: Entity<'_>, state: &Recruit) {
    let Ok(controls) = native_entity::require_controls() else {
        return;
    };
    let _ = with_helm(world, rider, state, |actor, vessel| {
        let Some(origin) = actor.view().map(|view| view.position) else {
            return;
        };
        let supplying = state
            .route
            .as_ref()
            .is_some_and(crate::routes::ActiveRoute::resupplying);
        let order = state
            .route
            .as_ref()
            .and_then(|_| crate::tactics::leader_order(world, rider, state));
        let target = (!supplying && !order.is_some_and(|order| order.ignore))
            .then(|| naval_target(world, rider, state, actor, origin))
            .flatten();
        let (keys, sails) = if supplying {
            (0, 0)
        } else if let Some(yaw) = ai::face_yaw(rider.id()) {
            (turn(vessel.yaw, yaw), 0)
        } else if let Some((bearing, _)) = target
            .filter(|target| distance(origin, *target) <= 4500_f64.sqrt())
            .map(|target| aim(origin, target))
        {
            let (heading, error) = broadside_heading(vessel.yaw, bearing);
            if error <= 15.
                && moddedmc_api::tick_count()
                    .wrapping_add(rider.id() as u64)
                    .is_multiple_of(10)
                && let (Some(uuid), Some(owner), Ok(mut requests)) = (
                    MOBS.get().and_then(|mobs| mobs.uuid(rider)),
                    state.owner,
                    FIRE.lock(),
                )
            {
                requests.insert(
                    (world.id(), rider.id()),
                    FireRequest {
                        uuid,
                        owner,
                        epoch: state.ownership_epoch,
                    },
                );
                HAS_FIRE.store(true, Ordering::Relaxed);
            }
            (turn(vessel.yaw, heading), 0)
        } else if order.is_some_and(|order| !order.patrol) {
            (0, 0)
        } else if let Some(target) = destination(world, rider, state, origin).or_else(|| {
            (state.order == Order::Wander && state.move_target.is_none())
                .then_some(target)
                .flatten()
        }) {
            let distance = (target[0] - origin[0]).hypot(target[2] - origin[2]);
            let reach = if matches!(state.order, Order::Follow | Order::Protect) {
                230_f64.sqrt()
            } else if state.route.is_some() {
                150_f64.sqrt()
            } else {
                115_f64.sqrt()
            };
            let radius = actor
                .body()
                .map_or(1, |body| {
                    (((body.max[0] - body.min[0]).min(body.max[2] - body.min[2])) / 2.).floor()
                        as i32
                })
                .clamp(1, 4);
            if distance <= reach {
                (0, 0)
            } else if let Some(waypoint) = crate::water_route::steering_target(
                world,
                actor.id(),
                origin,
                target,
                reach,
                radius,
            ) {
                let yaw = (origin[0] - waypoint[0])
                    .atan2(waypoint[2] - origin[2])
                    .to_degrees() as f32;
                let steer = turn(vessel.yaw, yaw);
                let delta = (yaw - vessel.yaw + 180.).rem_euclid(360.) - 180.;
                let segment = (waypoint[0] - origin[0]).hypot(waypoint[2] - origin[2]);
                let sail = if delta.abs() >= 35. {
                    0
                } else if segment < 5. {
                    1
                } else if distance < 500_f64.sqrt() {
                    2
                } else {
                    4
                };
                (steer, sail)
            } else {
                (0, 0)
            }
        } else {
            (0, 0)
        };
        if vessel.sail != sails {
            let _ = ship_operator::set_sail(actor, rider, sails);
        }
        let _ = controls.submit(actor, rider, keys);
    });
}

fn naval_target(
    world: World<'_>,
    rider: Entity<'_>,
    state: &Recruit,
    actor: Entity<'_>,
    origin: [f64; 3],
) -> Option<[f64; 3]> {
    if state.aggression == crate::model::Aggression::Passive
        || state
            .route
            .as_ref()
            .is_some_and(crate::routes::ActiveRoute::retreating)
    {
        return None;
    }
    if let Some(TargetOrder::Fire(pos)) = state.target_order {
        return Some(pos.map(|coord| f64::from(coord) + 0.5));
    }
    let anchor = ai::mounted_destination(world, state);
    let limit = if matches!(state.order, Order::Follow | Order::Protect) {
        600.
    } else {
        300.
    };
    if anchor.is_some_and(|anchor| distance(origin, anchor).powi(2) > limit) {
        return None;
    }
    let ai = MOB_AI.get()?;
    let target = ai.target(rider)?;
    if !crate::ai::can_attack(state, world, rider, target) {
        return None;
    }

    visible_contact(world, rider, actor.id(), target).map(|(_, position)| position)
}

pub(crate) fn visible_contact(
    world: World<'_>,
    rider: Entity<'_>,
    ship: i32,
    target: i32,
) -> Option<(bool, [f64; 3])> {
    let (entities, ai) = (ENTITIES.get()?, MOB_AI.get()?);
    entities.with_entity(world, target, |enemy| {
        if enemy.vehicle() == Some(ship)
            || enemy
                .water_contact()
                .is_some_and(|(_, submerged, _)| submerged)
            || !ai.can_see(rider, enemy)
        {
            return None;
        }
        if let Some(hull) = enemy.vehicle().and_then(|id| {
            entities
                .with_entity(world, id, |hull| {
                    vessel(hull)?;
                    hull.view().map(|view| view.position)
                })
                .flatten()
        }) {
            return Some((true, hull));
        }
        let [x, y, z] = enemy.view()?.position;
        Some((
            false,
            [x, y + enemy.eye_height().unwrap_or_default() / 2., z],
        ))
    })?
}

// AbstractLeaderEntity.checkForPotentialEnemies and
// SmallShipsController.checkForNextTarget prioritize the closest enemy ship.
pub(crate) fn target_candidate(
    world: World<'_>,
    rider: Entity<'_>,
    state: &Recruit,
    ship: i32,
) -> Option<i32> {
    let entities = ENTITIES.get()?;
    let body = rider.body()?;
    let origin = rider.view()?.position;
    let factions = std::cell::OnceCell::new();
    entities
        .entities_in(
            world,
            body.min.map(|v| v - CONTACT_RANGE),
            body.max.map(|v| v + CONTACT_RANGE),
            rider.id(),
        )
        .into_iter()
        .filter(|&id| crate::ai::target_allowed(state, world, rider, id, false, &factions))
        .filter_map(|id| {
            let (aboard_ship, position) = visible_contact(world, rider, ship, id)?;
            let separation = distance(origin, position);
            (separation <= CONTACT_RANGE).then_some((!aboard_ship, separation, id))
        })
        .min_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.total_cmp(&b.1))
                .then(a.2.cmp(&b.2))
        })
        .map(|(_, _, id)| id)
}

pub(crate) fn tick_fire(world: World<'_>) {
    if !HAS_FIRE.load(Ordering::Relaxed) {
        return;
    }
    let (Some(entities), Some(mobs), Ok(mut requests)) = (ENTITIES.get(), MOBS.get(), FIRE.lock())
    else {
        return;
    };
    let mut queued = requests.split_off(&(world.id(), i32::MIN));
    if let Some(next) = world.id().checked_add(1) {
        requests.append(&mut queued.split_off(&(next, i32::MIN)));
    }
    if requests.is_empty() {
        HAS_FIRE.store(false, Ordering::Relaxed);
    }
    drop(requests);
    for ((_, id), request) in queued {
        let _ = entities.with_entity(world, id, |rider| {
            if mobs.uuid(rider) != Some(request.uuid)
                || rider.flags() & ENTITY_ALIVE == 0
                || ai::face_yaw(id).is_some()
            {
                return;
            }
            let Some(state) = ai::state(rider).filter(|state| {
                state.owner == Some(request.owner) && state.ownership_epoch == request.epoch
            }) else {
                return;
            };
            let _ = with_helm(world, rider, &state, |actor, vessel| {
                let origin = actor.view()?.position;
                let target = naval_target(world, rider, &state, actor, origin)?;
                let (yaw, pitch) = aim(origin, target);
                if distance(origin, target) <= 4500_f64.sqrt()
                    && broadside_heading(vessel.yaw, yaw).1 <= 15.
                {
                    let _ = ship_operator::fire(world, actor, rider, yaw, pitch);
                }
                Some(())
            });
        });
    }
}

fn distance(origin: [f64; 3], target: [f64; 3]) -> f64 {
    let [dx, dy, dz] = std::array::from_fn(|i| target[i] - origin[i]);
    dx.hypot(dy).hypot(dz)
}

fn aim(origin: [f64; 3], target: [f64; 3]) -> (f32, f32) {
    let [dx, dy, dz] = std::array::from_fn(|i| target[i] - origin[i]);
    (
        (-dx).atan2(dz).to_degrees() as f32,
        (-dy).atan2(dx.hypot(dz)).to_degrees() as f32,
    )
}

fn broadside_heading(current: f32, bearing: f32) -> (f32, f32) {
    let relative = (bearing - current + 180.).rem_euclid(360.) - 180.;
    let side = if relative > 0. { 90. } else { -90. };
    (bearing - side, (relative - side).abs())
}

fn destination(
    world: World<'_>,
    rider: Entity<'_>,
    state: &Recruit,
    origin: [f64; 3],
) -> Option<[f64; 3]> {
    if let Some(route) = &state.route {
        return crate::routes::captain_waypoint(world, rider, state, route, origin);
    }
    ai::mounted_destination(world, state)
}

fn turn(current: f32, desired: f32) -> i32 {
    let delta = (desired - current + 180.).rem_euclid(360.) - 180.;
    if delta < -5. {
        PLAYER_INPUT_LEFT
    } else if delta > 5. {
        PLAYER_INPUT_RIGHT
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captain_presents_the_closer_broadside() {
        assert_eq!(broadside_heading(350., 80.), (-10., 0.));
        assert_eq!(broadside_heading(15., 300.), (390., 15.));
        assert_eq!(broadside_heading(0., 0.), (90., 90.));
    }

    #[test]
    fn captain_turns_across_the_short_arc() {
        assert_eq!(turn(350., 10.), PLAYER_INPUT_RIGHT);
        assert_eq!(turn(10., 350.), PLAYER_INPUT_LEFT);
        assert_eq!(turn(359., 1.), 0);
    }
}
