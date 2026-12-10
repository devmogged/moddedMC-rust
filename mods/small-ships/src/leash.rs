//! Player-held ship leads and fence moorings.
use crate::{API, Interfaces, LIVE, SHIP_ACTION_LOCK, current_seats, dockyard};
use moddedmc_api::{
    Pos,
    abi::{SOUND_NEUTRAL, UNLOADED_STATE},
    content::World,
    entities::Entity,
    interaction::{PreUseRay, UseMob, UseResult},
    native_entity::LeashHolder,
};
use std::collections::HashMap;

pub(crate) const KEY: &str = "smallships:leash";
const FENCE_REACH: f64 = 10.;

fn is_lead(bytes: &[u8]) -> bool {
    #[derive(serde::Deserialize)]
    struct Stack<'a> {
        id: &'a str,
    }
    fastnbt::from_bytes::<Stack<'_>>(bytes).is_ok_and(|stack| stack.id == "minecraft:lead")
}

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

pub(crate) fn shear(saved: &[u8], holder_uuid: [u8; 16], knot: Option<Pos>) -> bool {
    // The native leash and saved record are already pinned. Yield to an
    // in-flight ship action, which can itself be waiting for those guards.
    let Ok(_action) = SHIP_ACTION_LOCK.try_lock() else {
        return false;
    };
    match (decode(saved), knot) {
        (Some(Some(Target::Fence(at, _))), Some(pos)) => at == [pos.x, pos.y, pos.z],
        (Some(Some(Target::Player(uuid))), None) => uuid == holder_uuid,
        _ => false,
    }
}

fn fence_record(pos: Pos, tied: i64) -> Option<Vec<u8>> {
    encode(Some(Target::Fence([pos.x, pos.y, pos.z], tied)))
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
    let lead = ctx.stack.read().is_some_and(|bytes| is_lead(&bytes));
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
        || current_seats(api, ctx.world, ship).is_none_or(|(_, driver)| driver.is_some())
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

pub(crate) fn use_fence(ctx: &PreUseRay<'_>) -> bool {
    let (Some(api), Some((pos, _))) = (API.get(), ctx.block) else {
        return false;
    };
    if ctx.stack_nbt.is_empty() {
        if !ctx.main_hand {
            return false;
        }
    } else if !is_lead(ctx.stack_nbt) {
        return false;
    }
    let player = ctx.player;
    let world = ctx.world;
    let Some(uuid) = api.mobs.uuid(player).filter(|uuid| *uuid != [0; 16]) else {
        return false;
    };
    let Some(now) = world.game_time() else {
        return false;
    };
    let creative = api.mobs.game_mode(player) == Some(1);
    let _guard = SHIP_ACTION_LOCK.lock().unwrap();
    let Some((knot, ids)) = api.leashes.fence_actors(player, pos, FENCE_REACH) else {
        return false;
    };
    let player_holder = LeashHolder::Entity(player.id());
    let coords = [pos.x, pos.y, pos.z];
    let center = coords.map(|axis| f64::from(axis) + 0.5);
    let player_target = Target::Player(uuid);
    let mut held = Vec::new();
    let mut moored = Vec::new();
    for id in ids {
        let Some(known) = LIVE.lock().unwrap().get(&id).map(|live| live.uuid) else {
            continue;
        };
        api.entities.with_entity(world, id, |ship| {
            if api.mobs.uuid(ship) != Some(known) {
                return;
            }
            let (Some(Some(target)), Some(observed)) = (saved(ship), api.leashes.holder(ship))
            else {
                return;
            };
            if let Some(time) = cast_off_time(target, observed, coords, knot) {
                moored.push(((id, known), time));
            } else if target == player_target
                && observed == player_holder
                && ship.view().is_some_and(|view| {
                    view.position
                        .into_iter()
                        .zip(center)
                        .map(|(a, b)| (a - b).powi(2))
                        .sum::<f64>()
                        <= FENCE_REACH * FENCE_REACH
                })
            {
                held.push((id, known));
            }
        });
    }

    dispatch_fence(
        !held.is_empty(),
        moored,
        knot,
        now,
        || {
            let Some(record) = fence_record(pos, now) else {
                return knot;
            };
            let mut knot = knot;
            for (id, uuid) in held {
                api.entities.with_entity(world, id, |ship| {
                    if api.mobs.uuid(ship) != Some(uuid)
                        || saved(ship) != Some(Some(player_target))
                        || api.leashes.holder(ship) != Some(player_holder)
                    {
                        return;
                    }
                    if let Some(id) = api.leashes.attach_fence_exact(
                        ship,
                        player_holder,
                        pos,
                        knot,
                        Some((KEY, &record)),
                    ) {
                        knot = Some(id);
                        sound(api, world, ship, "minecraft:entity.leash_knot.place");
                    }
                });
            }
            knot
        },
        |knot| api.leashes.bind_fence_mobs(player, pos, knot),
        |(id, uuid), time| {
            let Some(knot) = knot else { return };
            let holder = LeashHolder::Entity(knot);
            api.entities.with_entity(world, id, |ship| {
                if api.mobs.uuid(ship) == Some(uuid)
                    && saved(ship) == Some(Some(Target::Fence(coords, time)))
                    && api.leashes.holder(ship) == Some(holder)
                    && api
                        .entities
                        .with_entity(world, knot, |entity| fence_knot_at(entity, coords))
                        == Some(true)
                {
                    detach(api, ship, holder, !creative);
                }
            });
        },
    )
}

fn dispatch_fence<T>(
    has_held: bool,
    moored: Vec<(T, i64)>,
    knot: Option<i32>,
    now: i64,
    tie_ships: impl FnOnce() -> Option<i32>,
    bind_mobs: impl FnOnce(Option<i32>) -> bool,
    mut cast_off: impl FnMut(T, i64),
) -> bool {
    if has_held {
        bind_mobs(tie_ships());
        return true;
    }
    if bind_mobs(knot) {
        return true;
    }
    let claimed = !moored.is_empty();
    for (ship, time) in moored {
        if can_cast_off(now, time) {
            cast_off(ship, time);
        }
    }
    claimed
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
    knot: Option<i32>,
) -> Option<i64> {
    match (target, observed) {
        (Target::Fence(at, time), LeashHolder::Entity(id)) if at == coords && knot == Some(id) => {
            Some(time)
        }
        _ => None,
    }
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
        // Leashable.java:85-92,189-199 starts a fresh delay on restoration.
        if let Some(now) = world.game_time()
            && let Some(record) = fence_record(pos, now)
            && (observed == LeashHolder::Unbound || api.leashes.detach(ship, observed, false))
        {
            api.leashes.attach_fence_exact(
                ship,
                LeashHolder::Unbound,
                pos,
                None,
                Some((KEY, &record)),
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
