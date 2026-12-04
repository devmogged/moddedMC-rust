//! Player-held ship leads (upstream Leashable.java:43-58, 85-157, 169-248, 313-325).
use crate::{API, Interfaces, LIVE, SHIP_ACTION_LOCK, current_seats, dockyard};
use moddedmc_api::{
    abi::SOUND_NEUTRAL,
    content::World,
    entities::Entity,
    interaction::{UseMob, UseResult},
    native_entity::LeashHolder,
};
use std::collections::HashMap;

const KEY: &str = "smallships:leash";

fn saved(ship: Entity<'_>) -> Option<Option<[u8; 16]>> {
    match ship.data(KEY) {
        None => Some(None),
        Some(bytes) => serde_json::from_slice::<Option<[u8; 16]>>(&bytes)
            .ok()
            .filter(|target| *target != Some([0; 16])),
    }
}

fn save(ship: Entity<'_>, target: Option<[u8; 16]>) -> bool {
    serde_json::to_vec(&target).is_ok_and(|bytes| ship.set_data(KEY, &bytes))
}

// Ship.java:1055-1056 and Leashable.java:234-242 check the resolved holder,
// not the UUID awaiting restoration. Still reject malformed saved data.
fn can_attach(observed: LeashHolder, target: Option<Option<[u8; 16]>>) -> bool {
    observed == LeashHolder::Unbound && target.is_some()
}

fn detach(api: &Interfaces, ship: Entity<'_>, observed: LeashHolder, drop: bool) -> bool {
    let Some(before) = saved(ship) else {
        return false;
    };
    if !save(ship, None) {
        return false;
    }
    if api.leashes.detach(ship, observed, drop) {
        true
    } else {
        save(ship, before);
        false
    }
}

fn sound(api: &Interfaces, world: World<'_>, ship: Entity<'_>, id: &str) {
    if let Some(view) = ship.view() {
        api.effects
            .play_sound(world, view.position, id, SOUND_NEUTRAL, 1., 1.);
    }
}

pub(crate) fn use_actor(ctx: &mut UseMob<'_>) -> UseResult {
    let (Some(api), Some(player), Some(ship)) = (API.get(), ctx.player, ctx.mob) else {
        return UseResult::Pass;
    };
    let _guard = SHIP_ACTION_LOCK.lock().unwrap();
    let Some(uuid) = LIVE.lock().unwrap().get(&ship.id()).map(|live| live.uuid) else {
        return UseResult::Pass;
    };
    if api.mobs.uuid(ship) != Some(uuid) || dockyard::working(ctx.world, ship) {
        return UseResult::Pass;
    }
    let Some(observed) = api.leashes.holder(ship) else {
        return UseResult::Pass;
    };
    let Some(player_uuid) = api.mobs.uuid(player).filter(|uuid| *uuid != [0; 16]) else {
        return UseResult::Pass;
    };
    // Leashable.java:228-248: the holder releases before considering the item.
    if observed == LeashHolder::Entity(player.id()) && saved(ship) == Some(Some(player_uuid)) {
        return if detach(api, ship, observed, !ctx.creative) {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    }
    let lead = ctx
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<HashMap<String, fastnbt::Value>>(&bytes).ok())
        .is_some_and(|nbt| nbt.get("id") == Some(&fastnbt::Value::String("minecraft:lead".into())));
    if !lead || ctx.stack.count() == 0 {
        match crate::name_tag::rename(api, ctx, ship) {
            UseResult::Pass => {}
            result => return result,
        }
        match crate::damage::request_hand_repair(api, ctx, ship) {
            UseResult::Pass => {}
            result => return result,
        }
        return match crate::damage::dye_sail(api, ctx, ship) {
            UseResult::Pass => crate::banner::fit(api, ctx, ship),
            result => result,
        };
    }
    if !can_attach(observed, saved(ship))
        || api.mobs.game_mode(player) == Some(3)
        || current_seats(api, ctx.world, ship, &api.mobs.passengers(ship))
            .is_none_or(|(_, driver)| driver.is_some())
    {
        return UseResult::Pass;
    }
    if !api.leashes.attach(ship, observed, player.id()) {
        return UseResult::Fail;
    }
    if !save(ship, Some(player_uuid)) {
        api.leashes
            .detach(ship, LeashHolder::Entity(player.id()), false);
        return UseResult::Fail;
    }
    if !ctx.creative {
        ctx.stack.shrink(1);
    }
    sound(api, ctx.world, ship, "minecraft:entity.leash_knot.place");
    UseResult::Success
}

#[derive(Debug, PartialEq)]
enum Rope {
    Slack,
    Pull([f64; 3]),
    Snap,
}

fn tension(delta: [f64; 3]) -> Rope {
    let distance = delta.iter().map(|v| v * v).sum::<f64>().sqrt();
    if distance > 10. {
        Rope::Snap
    } else if distance <= 6. || !distance.is_finite() {
        Rope::Slack
    } else {
        Rope::Pull(delta.map(|v| (0.4 * (v / distance).powi(2)).copysign(v)))
    }
}

pub(crate) fn held(api: &Interfaces, ship: Entity<'_>) -> bool {
    matches!(api.leashes.holder(ship), Some(LeashHolder::Entity(_)))
}

// Leashable.java:119-219: reconnect saved player UUIDs, expire after 100 ticks,
// break beyond ten blocks, and pull with the signed squared unit direction.
pub(crate) fn tick(api: &Interfaces, world: World<'_>, ship: Entity<'_>) -> (bool, [f64; 3]) {
    let idle = (false, [0.; 3]);
    let Some(observed) = api.leashes.holder(ship) else {
        return idle;
    };
    let Some(Some(uuid)) = saved(ship) else {
        return (held(api, ship), [0.; 3]);
    };
    if let LeashHolder::Entity(id) = observed
        && let Some(Some((pos, dead))) = api.entities.with_entity(world, id, |holder| {
            (api.mobs.uuid(holder) == Some(uuid))
                .then(|| {
                    holder.view().map(|view| {
                        (
                            view.position,
                            api.mobs
                                .health(holder)
                                .is_some_and(|(health, _)| health <= 0.),
                        )
                    })
                })
                .flatten()
        })
    {
        let Some(view) = ship.view() else {
            return (true, [0.; 3]);
        };
        if dead {
            return (!detach(api, ship, observed, true), [0.; 3]);
        }
        return match tension(std::array::from_fn(|i| pos[i] - view.position[i])) {
            Rope::Slack => (true, [0.; 3]),
            Rope::Pull(pull) => (true, pull),
            Rope::Snap => {
                let detached = detach(api, ship, observed, true);
                if detached {
                    sound(api, world, ship, "minecraft:entity.leash_knot.break");
                }
                (!detached, [0.; 3])
            }
        };
    }
    if let Some(id) = api.mobs.by_uuid(world, &uuid) {
        let free = observed == LeashHolder::Unbound || api.leashes.detach(ship, observed, false);
        if free && api.leashes.attach(ship, LeashHolder::Unbound, id) {
            return (true, [0.; 3]);
        }
    }
    if ship.age().is_some_and(|age| age > 100)
        && let Some(observed) = api.leashes.holder(ship)
    {
        if observed != LeashHolder::Unbound {
            detach(api, ship, observed, true);
        } else if let Some(view) = ship.view()
            && let Ok(bytes) = fastnbt::to_bytes(&HashMap::from([
                ("id", fastnbt::Value::String("minecraft:lead".into())),
                ("count", fastnbt::Value::Int(1)),
            ]))
            && save(ship, None)
            && api
                .stacks
                .spawn(world, view.position, [0., 0.1, 0.], &bytes)
                .is_none()
        {
            save(ship, Some(uuid));
        }
    }
    (held(api, ship), [0.; 3])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unbound_ship_accepts_new_lead_while_saved_holder_is_unresolved() {
        assert!(can_attach(LeashHolder::Unbound, Some(None)));
        assert!(can_attach(LeashHolder::Unbound, Some(Some([1; 16]))));
        assert!(!can_attach(LeashHolder::Entity(42), Some(Some([1; 16]))));
        assert!(!can_attach(LeashHolder::Unbound, None));
    }

    #[test]
    fn upstream_slack_and_snap_thresholds() {
        assert_eq!(tension([6., 0., 0.]), Rope::Slack);
        assert_eq!(tension([10., 0., 0.]), Rope::Pull([0.4, 0., 0.]));
        assert_eq!(tension([10.01, 0., 0.]), Rope::Snap);
        assert_eq!(tension([0., 0., 0.]), Rope::Slack);
    }

    #[test]
    fn pull_preserves_axis_sign_and_squares_normalized_direction() {
        let Rope::Pull(force) = tension([-6., 8., 0.]) else {
            panic!("ten blocks is still attached");
        };
        assert!((force[0] + 0.144).abs() < 1e-12);
        assert!((force[1] - 0.256).abs() < 1e-12);
        assert_eq!(force[2], 0.);
    }
}
