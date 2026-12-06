//! Operate a Siege Weapons carrier through its native driver input.
use std::{collections::BTreeMap, sync::Mutex};

use moddedmc_api::{
    abi::{
        PLAYER_INPUT_FORWARD, PLAYER_INPUT_JUMP, PLAYER_INPUT_LEFT, PLAYER_INPUT_RIGHT,
        PLAYER_INPUT_SPRINT,
    },
    content::World,
    entities::{ENTITY_ALIVE, Entity},
    native_entity::{self, PayloadEdit},
    services::siege_operator::{
        self, BALLISTA, CATAPULT, DRAW, LOADED, Machine, READY_FOR_AMMO, REPAIR,
    },
};

use crate::{
    ENTITIES, MOB_AI, MOBS,
    model::{Aggression, Class, Order, Recruit},
    orders::TargetOrder,
};

#[derive(Clone, Copy)]
struct SupplyOrder {
    rider: [u8; 16],
    actor: i32,
    carrier: [u8; 16],
    repair: bool,
    reload: bool,
}

static SUPPLIES: Mutex<BTreeMap<(usize, i32), SupplyOrder>> = Mutex::new(BTreeMap::new());

pub(crate) fn machine(actor: Entity<'_>) -> Option<Machine> {
    siege_operator::machine(actor).filter(|machine| matches!(machine.kind, CATAPULT | BALLISTA))
}

pub(crate) fn mounted(world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    state.class == Class::SiegeEngineer
        && mob.vehicle().and_then(|id| {
            ENTITIES.get()?.with_entity(world, id, |actor| {
                machine(actor).is_some_and(|machine| state.owner == Some(machine.owner))
            })
        }) == Some(true)
}

pub(crate) fn tick(world: World<'_>, mob: Entity<'_>, state: &Recruit) {
    let (Some(id), Some(entities), Some(ai), Ok(controls)) = (
        mob.vehicle(),
        ENTITIES.get(),
        MOB_AI.get(),
        native_entity::require_controls(),
    ) else {
        return;
    };
    let _ = entities.with_entity(world, id, |actor| {
        let Some(machine) = machine(actor).filter(|machine| state.owner == Some(machine.owner))
        else {
            return;
        };
        let Some(view) = actor.view() else {
            return;
        };
        if let Some(yaw) = crate::ai::face_yaw(mob.id()) {
            let delta = (yaw - machine.yaw + 180.).rem_euclid(360.) - 180.;
            let _ = controls.submit(actor, mob, turn(delta, 0.75));
            return;
        }
        let origin = view.position;
        let fire = match state.target_order {
            Some(TargetOrder::Fire(pos)) => Some(pos.map(|coordinate| f64::from(coordinate) + 0.5)),
            _ if state.aggression != Aggression::Passive => ai.target(mob).and_then(|target| {
                entities
                    .with_entity(world, target, |enemy| {
                        if enemy.flags() & ENTITY_ALIVE == 0 || !ai.can_see(mob, enemy) {
                            return None;
                        }
                        let [x, y, z] = enemy.view()?.position;
                        Some([x, y + enemy.eye_height()?, z])
                    })
                    .flatten()
            }),
            _ => None,
        };
        let in_range = fire.filter(|&target| in_range(machine.kind, origin, target));
        let repair_due = moddedmc_api::tick_count().is_multiple_of(40);
        let reload = machine.phase == READY_FOR_AMMO && in_range.is_some();
        if (repair_due || reload)
            && let Some(mobs) = MOBS.get()
            && let (Some(rider), Some(carrier)) = (mobs.uuid(mob), mobs.uuid(actor))
            && let Ok(mut requests) = SUPPLIES.lock()
        {
            requests.insert(
                (world.id(), mob.id()),
                SupplyOrder {
                    rider,
                    actor: id,
                    carrier,
                    repair: repair_due,
                    reload,
                },
            );
        }
        let keys = if let Some(target) = in_range {
            if machine.kind == BALLISTA {
                ai.look_at(mob, target);
            }
            firing_keys(machine, origin, target)
        } else {
            let destination = state
                .move_target
                .map(|pos| pos.map(|coordinate| f64::from(coordinate) + 0.5))
                .or_else(|| match (state.order, state.target_order) {
                    (Order::Protect, Some(TargetOrder::Protect(target))) => {
                        let id = crate::MOBS.get()?.by_uuid(world, &target)?;
                        entities
                            .with_entity(world, id, |target| {
                                target.view().map(|view| view.position)
                            })
                            .flatten()
                    }
                    (Order::Follow | Order::Protect, _) => state
                        .owner
                        .and_then(|owner| crate::ai::owner_position(world, owner)),
                    (Order::Hold | Order::HoldHere, _) => Some(state.anchor),
                    _ => None,
                });
            destination.map_or(0, |target| driving_keys(machine, origin, target))
        };
        let _ = controls.submit(actor, mob, keys);
    });
}

/// Entity goals hold the rider's mutation fence. Settle their supply plans
/// from the world callback, where both participant fences can be acquired.
pub(crate) fn tick_supplies(world: World<'_>) {
    let (Some(entities), Some(mobs), Ok(mut pending)) =
        (ENTITIES.get(), MOBS.get(), SUPPLIES.lock())
    else {
        return;
    };
    let from = (world.id(), i32::MIN);
    let mut ready = pending.split_off(&from);
    if let Some(next_world) = world.id().checked_add(1) {
        pending.append(&mut ready.split_off(&(next_world, i32::MIN)));
    }
    drop(pending);
    for ((_, id), request) in ready {
        let _ = entities.with_entity(world, id, |rider| {
            if mobs.uuid(rider) != Some(request.rider) || rider.vehicle() != Some(request.actor) {
                return;
            }
            let _ = entities.with_entity(world, request.actor, |actor| {
                if mobs.uuid(actor) == Some(request.carrier)
                    && let Some(machine) = machine(actor)
                {
                    supply_machine(world, actor, rider, machine, request.repair, request.reload);
                }
            });
        });
    }
}

fn supply_machine(
    world: World<'_>,
    actor: Entity<'_>,
    rider: Entity<'_>,
    machine: Machine,
    repair: bool,
    enemy_in_range: bool,
) {
    let Some(expected) = crate::MOBS.get().and_then(|mobs| mobs.state(rider)) else {
        return;
    };
    let Some(current) = Recruit::decode(&expected)
        .filter(|state| state.class == Class::SiegeEngineer && state.owner == Some(machine.owner))
    else {
        return;
    };
    let apply = |material: &str, next: &Recruit| {
        siege_operator::supply(
            world,
            actor,
            rider,
            machine.owner,
            material,
            PayloadEdit {
                expected: &expected,
                replacement: &next.encode(),
            },
        )
    };
    if repair {
        let mut next = current.clone();
        if let Ok(stacks) = moddedmc_api::stacks::require()
            && crate::inventory::spend_supply(&mut next, |stack| {
                crate::model::item_id(stack).as_deref() == Some(REPAIR)
            })
            .is_some()
            && crate::inventory::spend_supply(&mut next, |stack| {
                stacks.in_tag(stack, "minecraft:planks") == Some(true)
            })
            .is_some()
            && apply(REPAIR, &next)
        {
            return;
        }
    }
    if machine.phase == READY_FOR_AMMO && enemy_in_range {
        let mut next = current;
        if let Some(material) = crate::inventory::spend_supply(&mut next, |stack| {
            crate::model::item_id(stack).is_some_and(|id| accepts_ammo(machine.kind, &id))
        }) {
            let _ = apply(&material, &next);
        }
    }
}

fn accepts_ammo(kind: u8, id: &str) -> bool {
    match kind {
        BALLISTA => id == "siegeweapons:ballista_projectile_item",
        CATAPULT => matches!(
            id,
            "minecraft:cobblestone"
                | "siegeweapons:cobble_cluster_item"
                | "siegeweapons:fire_pot_item"
                | "siegeweapons:explosion_pot_item"
        ),
        _ => false,
    }
}

fn in_range(kind: u8, origin: [f64; 3], target: [f64; 3]) -> bool {
    let distance = (target[0] - origin[0]).powi(2) + (target[2] - origin[2]).powi(2);
    let bounds = if kind == CATAPULT {
        900.0..=19000.0
    } else {
        200.0..=8000.0
    };
    bounds.contains(&distance)
}

fn signed_yaw(current: f32, origin: [f64; 3], target: [f64; 3]) -> f32 {
    let yaw = (origin[0] - target[0])
        .atan2(target[2] - origin[2])
        .to_degrees() as f32;
    (yaw - current + 180.0).rem_euclid(360.0) - 180.0
}

fn turn(delta: f32, tolerance: f32) -> i32 {
    if delta < -tolerance {
        PLAYER_INPUT_LEFT
    } else if delta > tolerance {
        PLAYER_INPUT_RIGHT
    } else {
        0
    }
}

fn driving_keys(machine: Machine, origin: [f64; 3], target: [f64; 3]) -> i32 {
    if (target[0] - origin[0]).powi(2) + (target[2] - origin[2]).powi(2) < 9.0 {
        return 0;
    }
    let delta = signed_yaw(machine.yaw, origin, target);
    let forward = if delta.abs() < 25.0 {
        PLAYER_INPUT_FORWARD
    } else {
        0
    };
    turn(delta, 3.0) | forward
}

fn firing_keys(machine: Machine, origin: [f64; 3], target: [f64; 3]) -> i32 {
    let rotation = turn(signed_yaw(machine.yaw, origin, target), 1.0);
    if machine.phase == DRAW {
        return rotation | PLAYER_INPUT_JUMP;
    }
    if rotation != 0 || machine.phase != LOADED {
        return rotation;
    }
    let distance = (target[0] - origin[0]).hypot(target[2] - origin[2]);
    let height = target[1] - origin[1];
    if machine.kind == CATAPULT {
        let desired = catapult_range(distance, height);
        let delta = desired - machine.range;
        if delta.abs() >= 2.0 {
            return PLAYER_INPUT_SPRINT | turn(delta, 0.0);
        }
    } else {
        let pitch = (-height + 1.3).atan2(distance).to_degrees() as f32;
        if (machine.pitch - pitch.clamp(-40.0, 40.0)).abs() > 6.0 {
            return 0;
        }
    }
    PLAYER_INPUT_JUMP
}

fn catapult_range(distance: f64, height: f64) -> f32 {
    let (mut low, mut high) = (1.5, 3.5);
    let mut best = (f64::INFINITY, 2.0);
    for _ in 0..15 {
        let speed = f64::midpoint(low, high);
        let drag = 0.99_f64;
        let remaining = 1.0 - (1.0 - drag) * distance / (speed * 0.753);
        if remaining <= 0.0 {
            low = speed;
            continue;
        }
        let elapsed = remaining.ln() / drag.ln();
        let travel = (1.0 - remaining) / (1.0 - drag);
        let rise = speed * 0.659 * travel;
        let gravity = 0.06 * (elapsed - travel) / (1.0 - drag);
        let error = rise - gravity - (height - 3.75);
        if error.abs() < best.0 {
            best = (error.abs(), speed);
        }
        if error > 0.0 {
            high = speed;
        } else {
            low = speed;
        }
    }
    ((best.1 - 1.5) / 0.02).clamp(0.0, 100.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catapult_waits_for_alignment_and_range_before_triggering() {
        let mut weapon = Machine {
            kind: CATAPULT,
            phase: LOADED,
            ..Machine::default()
        };
        let target = [0., 64., 60.];
        let origin = [0., 64., 0.];
        weapon.yaw = 90.;
        assert_eq!(firing_keys(weapon, origin, target), PLAYER_INPUT_LEFT);
        weapon.yaw = 0.;
        weapon.range = catapult_range(60., 0.);
        assert_eq!(firing_keys(weapon, origin, target), PLAYER_INPUT_JUMP);
        weapon.phase = siege_operator::READY_FOR_AMMO;
        assert_eq!(firing_keys(weapon, origin, target), 0);
    }
}
