//! Player-held ship leads and fence moorings.
use crate::{API, Interfaces, LIVE, SHIP_ACTION_LOCK, current_seats, dockyard};
use moddedmc_api::{
    Pos,
    abi::{SOUND_NEUTRAL, UNLOADED_STATE},
    content::World,
    entities::Entity,
    interaction::{PreUseRay, UseMob, UseOnBlock, UseResult},
    native_entity::LeashHolder,
};
use std::collections::HashMap;

const KEY: &str = "smallships:leash";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Player([u8; 16]),
    Fence([i32; 3], i64),
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Record {
    #[serde(default)]
    player: Option<[i32; 4]>,
    #[serde(default)]
    fence: Option<[i32; 3]>,
    #[serde(default)]
    tied: i64,
}

fn decode(bytes: &[u8]) -> Option<Option<Target>> {
    if let Ok(record) = fastnbt::from_bytes::<Record>(bytes) {
        return match (record.player, record.fence) {
            (None, None) => Some(None),
            (Some(words), None) if words != [0; 4] => {
                let uuid: [u8; 16] = std::array::from_fn(|i| words[i / 4].to_be_bytes()[i % 4]);
                Some(Some(Target::Player(uuid)))
            }
            (None, Some(pos)) => Some(Some(Target::Fence(pos, record.tied))),
            _ => None,
        };
    }
    serde_json::from_slice::<Option<[u8; 16]>>(bytes)
        .ok()
        .filter(|target| *target != Some([0; 16]))
        .map(|target| target.map(Target::Player))
}

fn encode(target: Option<Target>) -> Option<Vec<u8>> {
    let record = match target {
        None => Record::default(),
        Some(Target::Player(uuid)) => Record {
            player: Some(std::array::from_fn(|i| {
                i32::from_be_bytes(uuid[i * 4..i * 4 + 4].try_into().unwrap())
            })),
            ..Default::default()
        },
        Some(Target::Fence(pos, tied)) => Record {
            fence: Some(pos),
            tied,
            ..Default::default()
        },
    };
    fastnbt::to_bytes(&record).ok()
}

fn saved(ship: Entity<'_>) -> Option<Option<Target>> {
    match ship.data(KEY) {
        None => Some(None),
        Some(bytes) => decode(&bytes),
    }
}

fn save(ship: Entity<'_>, target: Option<Target>) -> bool {
    encode(target).is_some_and(|bytes| ship.set_data(KEY, &bytes))
}

// Leashable.java:85-92,189-199: creating or restoring a fence knot
// starts a fresh cast-off delay. Keep the previous record on rejection.
fn record_fence_attachment(
    previous: Target,
    coords: [i32; 3],
    now: i64,
    mut persist: impl FnMut(Target) -> bool,
    attach: impl FnOnce() -> bool,
) -> bool {
    if !persist(Target::Fence(coords, now)) {
        return false;
    }
    if attach() {
        return true;
    }
    persist(previous);
    false
}

// Ship.java:1055-1056 and Leashable.java:234-242 check the resolved holder,
// not the UUID awaiting restoration. Still reject malformed saved data.
fn can_attach(observed: LeashHolder, target: Option<Option<Target>>) -> bool {
    observed == LeashHolder::Unbound && matches!(target, Some(None))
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
    if observed == LeashHolder::Entity(player.id())
        && saved(ship) == Some(Some(Target::Player(player_uuid)))
    {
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
    if !save(ship, Some(Target::Player(player_uuid))) {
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

fn is_fence(api: &Interfaces, world: World<'_>, pos: Pos) -> Option<bool> {
    let mut states = [UNLOADED_STATE];
    if !world.read(&[pos], &mut states) || states[0] == UNLOADED_STATE {
        return None;
    }
    let selector = api.content.describe_state(states[0])?;
    let id = selector.split('[').next()?;
    Some(
        moddedmc_api::tags::require()
            .ok()?
            .contains("block", "minecraft:fences", id),
    )
}

fn drop_saved(api: &Interfaces, world: World<'_>, ship: Entity<'_>, target: Target) -> bool {
    let Some(view) = ship.view() else {
        return false;
    };
    let Ok(bytes) = fastnbt::to_bytes(&HashMap::from([
        ("id", fastnbt::Value::String("minecraft:lead".into())),
        ("count", fastnbt::Value::Int(1)),
    ])) else {
        return false;
    };
    if !save(ship, None) {
        return false;
    }
    if api
        .stacks
        .spawn(world, view.position, [0., 0.1, 0.], &bytes)
        .is_some()
    {
        true
    } else {
        save(ship, Some(target));
        false
    }
}

pub(crate) fn use_fence(ctx: &mut UseOnBlock<'_>) -> UseResult {
    let (Some(api), Some(player)) = (API.get(), ctx.player) else {
        return UseResult::Pass;
    };
    if ctx.item == "minecraft:lead"
        && interact_fence(api, ctx.world, player, ctx.position, ctx.creative, false)
    {
        UseResult::Success
    } else {
        UseResult::Pass
    }
}

pub(crate) fn use_empty_hand_on_fence(ctx: &PreUseRay<'_>) -> bool {
    let (Some(api), Some((pos, _))) = (API.get(), ctx.block) else {
        return false;
    };
    ctx.main_hand
        && ctx.stack_nbt.is_empty()
        && interact_fence(
            api,
            ctx.world,
            ctx.player,
            pos,
            api.mobs.game_mode(ctx.player) == Some(1),
            true,
        )
}

fn player_holds_mob_near_fence(
    api: &Interfaces,
    world: World<'_>,
    pos: Pos,
    player_id: i32,
) -> bool {
    // Leashable.java checks Mob bounds against the fence block inflated by seven.
    let corner = [pos.x, pos.y, pos.z].map(f64::from);
    api.entities
        .entities_matching(
            world,
            corner.map(|v| v - 7.),
            corner.map(|v| v + 8.),
            player_id,
            0,
        )
        .into_iter()
        .any(|id| {
            api.entities.with_entity(world, id, |mob| {
                api.mobs.leash_holder(mob) == Some(LeashHolder::Entity(player_id))
            }) == Some(true)
        })
}

fn interact_fence(
    api: &Interfaces,
    world: World<'_>,
    player: Entity<'_>,
    pos: Pos,
    creative: bool,
    empty_hand: bool,
) -> bool {
    if api.mobs.game_mode(player) == Some(3) || is_fence(api, world, pos) != Some(true) {
        return false;
    }
    let Some(uuid) = api.mobs.uuid(player) else {
        return false;
    };
    let Some(now) = world.game_time() else {
        return false;
    };
    let _guard = SHIP_ACTION_LOCK.lock().unwrap();
    let center = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ];
    let coords = [pos.x, pos.y, pos.z];
    let ids = api.entities.entities_matching(
        world,
        center.map(|v| v - 10.),
        center.map(|v| v + 10.),
        player.id(),
        0,
    );
    let mut moored = Vec::new();
    let mut tied = false;
    for id in ids {
        let known = LIVE.lock().unwrap().get(&id).map(|live| live.uuid);
        if known.is_none() {
            continue;
        }
        api.entities.with_entity(world, id, |ship| {
            if api.mobs.uuid(ship) != known {
                return;
            }
            let Some(Some(target)) = saved(ship) else {
                return;
            };
            let Some(observed) = api.leashes.holder(ship) else {
                return;
            };
            if matches!(target, Target::Fence(..)) {
                if let Some(time) = moored_at(api, world, target, observed, coords) {
                    moored.push((id, known, time));
                }
                return;
            }
            if target != Target::Player(uuid) || observed != LeashHolder::Entity(player.id()) {
                return;
            }
            if !ship.view().is_some_and(|view| {
                view.position
                    .into_iter()
                    .zip(center)
                    .map(|(a, b)| (a - b).powi(2))
                    .sum::<f64>()
                    <= 100.
            }) {
                return;
            }
            if record_fence_attachment(
                target,
                coords,
                now,
                |target| save(ship, Some(target)),
                || api.leashes.attach_fence(ship, observed, pos),
            ) {
                tied = true;
                sound(api, world, ship, "minecraft:entity.leash_knot.place");
            }
        });
    }
    if !tied && moored.is_empty() {
        return false;
    }
    // Let the native fence bind the player's mob before casting off a ship.
    // If this click tied a ship, vanilla can still bind the mob to the same knot.
    if empty_hand && player_holds_mob_near_fence(api, world, pos, player.id()) {
        return false;
    }
    // Leashable.java:295-298 consumes even the repeated click during
    // the cast-off delay. Passing it to vanilla can remove the native knot.
    if tied {
        return true;
    }
    for (id, uuid, time) in moored {
        if !can_cast_off(now, time) {
            continue;
        }
        api.entities.with_entity(world, id, |ship| {
            if api.mobs.uuid(ship) != uuid {
                return;
            }
            if let Some(Some(target)) = saved(ship)
                && let Some(observed) = api.leashes.holder(ship)
                && moored_at(api, world, target, observed, coords) == Some(time)
            {
                detach(api, ship, observed, !creative);
            }
        });
    }
    true
}

fn can_cast_off(now: i64, tied: i64) -> bool {
    now.saturating_sub(tied) >= 10
}

fn knot_at(pos: [i32; 3], location: [f64; 3]) -> bool {
    pos.into_iter()
        .zip(location)
        .all(|(block, axis)| axis.floor() == f64::from(block))
}

fn fence_knot_at(holder: Entity<'_>, coords: [i32; 3]) -> bool {
    matches!(holder.type_id(), "minecraft:leash_knot" | "leash_knot")
        && holder.view().is_some_and(|v| knot_at(coords, v.position))
}

// Leashable.java:290-300 selects only live knots at the clicked post.
// A persisted target awaiting recovery is not a resolved mooring.
fn cast_off_time(
    target: Target,
    observed: LeashHolder,
    coords: [i32; 3],
    knot_matches: impl FnOnce(i32) -> bool,
) -> Option<i64> {
    match (target, observed) {
        (Target::Fence(at, time), LeashHolder::Entity(id)) if at == coords && knot_matches(id) => {
            Some(time)
        }
        _ => None,
    }
}

fn moored_at(
    api: &Interfaces,
    world: World<'_>,
    target: Target,
    observed: LeashHolder,
    coords: [i32; 3],
) -> Option<i64> {
    cast_off_time(target, observed, coords, |id| {
        api.entities
            .with_entity(world, id, |holder| fence_knot_at(holder, coords))
            .unwrap_or(false)
    })
}

fn restored_fence_tension(pos: Pos, ship_position: [f64; 3]) -> Rope {
    // Native knots are placed at the block's X/Z center and Y + 0.375.
    let knot = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.375,
        f64::from(pos.z) + 0.5,
    ];
    tension(std::array::from_fn(|i| knot[i] - ship_position[i]))
}

// Leashable.java:119-219: reconnect saved player UUIDs, expire after 100 ticks,
// break beyond ten blocks, and pull with the signed squared unit direction.
pub(crate) fn tick(api: &Interfaces, world: World<'_>, ship: Entity<'_>) -> (bool, [f64; 3]) {
    let idle = (false, [0.; 3]);
    let Some(observed) = api.leashes.holder(ship) else {
        return idle;
    };
    let Some(Some(target)) = saved(ship) else {
        return (held(api, ship), [0.; 3]);
    };
    let fence = match target {
        Target::Fence([x, y, z], _) => Some(Pos { x, y, z }),
        _ => None,
    };
    if let Some(pos) = fence {
        match is_fence(api, world, pos) {
            None => return (true, [0.; 3]),
            Some(false) => {
                let dropped = if observed == LeashHolder::Unbound {
                    drop_saved(api, world, ship, target)
                } else {
                    detach(api, ship, observed, true)
                };
                return (!dropped, [0.; 3]);
            }
            Some(true) => {}
        }
    }
    if let LeashHolder::Entity(id) = observed
        && let Some(Some((pos, dead))) = api.entities.with_entity(world, id, |holder| {
            (match target {
                Target::Player(uuid) => api.mobs.uuid(holder) == Some(uuid),
                Target::Fence(coords, _) => fence_knot_at(holder, coords),
            })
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
    if let Some(pos) = fence {
        // The post is loaded and valid, but the host cannot recreate a
        // distant knot. Upstream would restore it and then snap the rope.
        if ship
            .view()
            .is_some_and(|view| restored_fence_tension(pos, view.position) == Rope::Snap)
        {
            let detached = if observed == LeashHolder::Unbound {
                drop_saved(api, world, ship, target)
            } else {
                detach(api, ship, observed, true)
            };
            if detached {
                sound(api, world, ship, "minecraft:entity.leash_knot.break");
            }
            return (!detached, [0.; 3]);
        }
        if let Some(now) = world.game_time()
            && (observed == LeashHolder::Unbound || api.leashes.detach(ship, observed, false))
        {
            record_fence_attachment(
                target,
                [pos.x, pos.y, pos.z],
                now,
                |target| save(ship, Some(target)),
                || api.leashes.attach_fence(ship, LeashHolder::Unbound, pos),
            );
        }
        return (true, [0.; 3]);
    }
    let Target::Player(uuid) = target else {
        return idle;
    };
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
        } else {
            drop_saved(api, world, ship, target);
        }
    }
    (held(api, ship), [0.; 3])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unbound_ship_does_not_overwrite_unresolved_saved_lead() {
        assert!(can_attach(LeashHolder::Unbound, Some(None)));
        assert!(!can_attach(
            LeashHolder::Unbound,
            Some(Some(Target::Player([1; 16])))
        ));
        assert!(!can_attach(
            LeashHolder::Entity(42),
            Some(Some(Target::Player([1; 16])))
        ));
        assert!(!can_attach(LeashHolder::Unbound, None));
    }

    #[test]
    fn player_and_fence_leashes_round_trip_as_named_compounds() {
        for target in [
            None,
            Some(Target::Player([7; 16])),
            Some(Target::Fence([-2, 64, 8], 190)),
        ] {
            let bytes = encode(target).unwrap();
            assert!(fastnbt::from_bytes::<HashMap<String, fastnbt::Value>>(&bytes).is_ok());
            assert_eq!(decode(&bytes), Some(target));
        }
    }

    #[test]
    fn upstream_slack_and_snap_thresholds() {
        assert_eq!(tension([6., 0., 0.]), Rope::Slack);
        assert_eq!(tension([10., 0., 0.]), Rope::Pull([0.4, 0., 0.]));
        assert_eq!(tension([10.01, 0., 0.]), Rope::Snap);
        assert_eq!(tension([0., 0., 0.]), Rope::Slack);
    }

    #[test]
    fn cast_off_waits_ten_ticks_even_after_clock_rollback() {
        assert!(!can_cast_off(99, 100));
        assert!(!can_cast_off(100, 100));
        assert!(!can_cast_off(109, 100));
        assert!(can_cast_off(110, 100));
        assert!(can_cast_off(111, 100));
    }

    #[test]
    fn restored_fence_knot_restarts_cast_off_delay_only_on_attachment() {
        let coords = [-2, 64, 8];
        let previous = Target::Fence(coords, 10);
        let mut saved = previous;
        let mut persist = |target| {
            saved = target;
            true
        };
        assert!(!record_fence_attachment(
            previous,
            coords,
            200,
            &mut persist,
            || false
        ));
        assert_eq!(saved, previous);
        assert!(!record_fence_attachment(
            previous,
            coords,
            200,
            |_| false,
            || { panic!("must not attach without a saved record") }
        ));
        assert!(record_fence_attachment(
            previous,
            coords,
            200,
            |target| {
                saved = target;
                true
            },
            || true
        ));
        let Some(Some(Target::Fence(at, tied))) = decode(&encode(Some(saved)).unwrap()) else {
            panic!("restored mooring");
        };
        assert_eq!(at, coords);
        assert_eq!(tied, 200);
        assert!(!can_cast_off(209, tied));
        assert!(can_cast_off(210, tied));
    }

    #[test]
    fn fence_recovery_checks_exact_knot_and_rope_reach() {
        let pos = Pos { x: -2, y: 64, z: 8 };
        assert!(knot_at([-2, 64, 8], [-1.5, 64.375, 8.5]));
        assert!(!knot_at([-2, 64, 8], [-0.5, 64.375, 8.5]));
        assert!(!knot_at([-2, 64, 8], [-2.5, 64.375, 8.5]));
        assert_eq!(
            restored_fence_tension(pos, [8.5, 64.375, 8.5]),
            Rope::Pull([-0.4, 0., 0.])
        );
        assert_eq!(restored_fence_tension(pos, [8.51, 64.375, 8.5]), Rope::Snap);
        assert_eq!(restored_fence_tension(pos, [20., 64.375, 8.5]), Rope::Snap);
    }

    #[test]
    fn cast_off_requires_the_live_knot_at_the_saved_post() {
        let coords = [-2, 64, 8];
        let target = Target::Fence(coords, 100);
        for observed in [LeashHolder::Unbound, LeashHolder::Expired] {
            assert_eq!(
                cast_off_time(target, observed, coords, |_| {
                    panic!("unresolved holder must not cast off")
                }),
                None
            );
        }
        assert_eq!(
            cast_off_time(target, LeashHolder::Entity(42), coords, |_| false),
            None
        );
        assert_eq!(
            cast_off_time(target, LeashHolder::Entity(42), [-1, 64, 8], |_| true),
            None
        );
        assert_eq!(
            cast_off_time(target, LeashHolder::Entity(42), coords, |id| id == 42),
            Some(100)
        );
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
