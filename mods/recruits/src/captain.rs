//! Small Ships helm orders for an admitted captain.
use moddedmc_api::{
    abi::{PLAYER_INPUT_LEFT, PLAYER_INPUT_RIGHT},
    content::World,
    entities::Entity,
    native_entity,
    services::ship_operator::{self, Vessel},
};

use crate::{
    ENTITIES, ai,
    model::{Class, Order, Recruit},
};

pub(crate) fn vessel(actor: Entity<'_>) -> Option<Vessel> {
    ship_operator::vessel(actor)
}

pub(crate) fn mounted(world: World<'_>, rider: Entity<'_>, state: &Recruit) -> bool {
    with_helm(world, rider, state, |_, _| ()).is_some()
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
        let (keys, sails) = if let Some(yaw) = ai::face_yaw(rider.id()) {
            (turn(vessel.yaw, yaw), 0)
        } else if let Some(target) = destination(world, rider, state, origin) {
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
    fn captain_turns_across_the_short_arc() {
        assert_eq!(turn(350., 10.), PLAYER_INPUT_RIGHT);
        assert_eq!(turn(10., 350.), PLAYER_INPUT_LEFT);
        assert_eq!(turn(359., 1.), 0);
    }
}
