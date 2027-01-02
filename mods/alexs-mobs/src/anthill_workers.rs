//! Leafcutter worker foraging and colony return.
use moddedmc_api::{
    Pos,
    content::{self, UNLOADED_STATE, World},
    entities::{self, Entity, EntityChange},
    mob_ai, mobs, tags,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

const WORK: &str = "alexsmobs:leafcutter_work";
const LEAVES: &str = "alexsmobs:leafcutter_ant_breakables";

#[derive(Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
struct Work {
    home: Option<[i32; 3]>,
    target: Option<[i32; 3]>,
    carrying: bool,
    next_search: i64,
    stay_out_until: i64,
    defending: Option<([u8; 16], i64)>,
    chew: u8,
}

fn load(mob: Entity<'_>) -> Work {
    mob.opaque_data(WORK)
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub(super) fn carrying(mob: Entity<'_>) -> bool {
    load(mob).carrying
}

fn save(mob: Entity<'_>, work: &Work) -> bool {
    serde_json::to_vec(work).is_ok_and(|bytes| mob.set_opaque_data(WORK, &bytes))
}

pub fn set_home(mob: Entity<'_>, home: Pos, stay_out: bool, world: World<'_>) -> bool {
    let Some(now) = world.game_time() else {
        return false;
    };
    save(
        mob,
        &Work {
            home: Some([home.x, home.y, home.z]),
            next_search: now,
            stay_out_until: if stay_out { now.saturating_add(400) } else { 0 },
            ..Default::default()
        },
    )
}

pub(super) fn defend(world: World<'_>, ant: Entity<'_>, raider: Entity<'_>) {
    let (Ok(ai), Ok(mobs), Some(now)) = (mob_ai::require(), mobs::require(), world.game_time())
    else {
        return;
    };
    let Some(uuid) = mobs.uuid(raider) else {
        return;
    };
    let mut work = load(ant);
    work.stay_out_until = now.saturating_add(400);
    work.defending = Some((uuid, now.saturating_add(100)));
    if save(ant, &work) {
        ai.set_target(world, ant, Some(raider.id()));
    }
}

pub fn tick(world: World<'_>, mob: Entity<'_>, queen: bool) {
    let (Ok(mobs), Ok(ai), Some(view), Some(now)) = (
        mobs::require(),
        mob_ai::require(),
        mob.view(),
        world.game_time(),
    ) else {
        return;
    };
    if mobs.age(mob).is_none_or(|age| age < 0)
        || mob.flags() & entities::ENTITY_ALIVE == 0
        || mob.vehicle().is_some()
        || mobs::require_lifecycle().is_ok_and(|lifecycle| lifecycle.no_ai(mob) == Some(true))
    {
        return;
    }
    let mut work = load(mob);
    if let Some((uuid, until)) = work.defending
        && now >= until
    {
        // Do not clear a revenge target acquired after the nest was raided.
        if ai
            .target(mob)
            .is_some_and(|id| mobs.by_uuid(world, &uuid) == Some(id))
        {
            ai.set_target(world, mob, None);
        }
        work.defending = None;
        save(mob, &work);
    }
    if ai.target(mob).is_some() {
        return;
    }
    if work.carrying || queen {
        if now < work.stay_out_until {
            return;
        }
        if work.home.is_none() && now >= work.next_search {
            work.home = super::anthill::neighboring_hill(world, view.position)
                .map(|pos| [pos.x, pos.y, pos.z]);
            work.next_search = now.saturating_add(40);
            save(mob, &work);
        }
        let Some([x, y, z]) = work.home else { return };
        let pos = Pos { x, y, z };
        let mut state = [UNLOADED_STATE];
        if world.read(&[pos], &mut state)
            && state[0] != UNLOADED_STATE
            && !super::anthill::is_hill(state[0])
        {
            work.home = None;
            save(mob, &work);
            return;
        }
        let entrance = [f64::from(x) + 0.5, f64::from(y) + 1., f64::from(z) + 0.5];
        if super::pack2_items::distance(view.position, entrance) < 1.8 {
            if super::anthill::return_ant(world, pos, mob, queen, work.carrying) {
                return;
            }
            ai.stop(mob);
        } else if !ai.navigating(mob) || now % 40 == 0 {
            ai.walk_to(mob, entrance, 1.);
        }
        return;
    }

    if work.target.is_none() {
        if now < work.next_search {
            return;
        }
        let [x, y, z] = view.position.map(|axis| axis.floor() as i32);
        work.target = find_leaves(world, Pos { x, y, z }).map(|pos| [pos.x, pos.y, pos.z]);
        work.next_search = now.saturating_add(200 + super::random(200) as i64);
        save(mob, &work);
    }
    let Some([x, y, z]) = work.target else { return };
    let pos = Pos { x, y, z };
    let center = [x, y, z].map(|axis| f64::from(axis) + 0.5);
    let mut state = [UNLOADED_STATE];
    if !world.read(&[pos], &mut state) || !leaves(state[0]) {
        work.target = None;
        work.chew = 0;
        save(mob, &work);
        return;
    }
    if super::pack2_items::distance(view.position, center) <= 2. {
        ai.stop(mob);
        ai.look_at(mob, center);
        if work.chew >= 6 {
            if mobs.boolean_gamerule(world, "minecraft:mob_griefing") == Some(true)
                && world.destroy(pos, false)
                && world.random_double().unwrap_or(0.)
                    > super::config::leafcutter_break_leaves_chance()
                && let Some(air) = content::require()
                    .ok()
                    .and_then(|content| content.state("minecraft:air"))
            {
                super::replace_block(world, pos, air, state[0]);
            }
            work.carrying = true;
            work.target = None;
            work.next_search = now;
            work.chew = 0;
        } else {
            work.chew += 1;
        }
        save(mob, &work);
    } else if !ai.navigating(mob) || now % 40 == 0 {
        let below = [center[0], center[1] - 1.5, center[2]];
        ai.walk_to(mob, below, 1.);
        let horizontal = (center[0] - view.position[0]).hypot(center[2] - view.position[2]);
        if horizontal < 0.75 && center[1] > view.position[1] {
            mob.change(&EntityChange {
                mask: entities::SET_MOTION,
                motion: [view.motion[0], view.motion[1].max(0.12), view.motion[2]],
                ..Default::default()
            });
        }
    }
}

const LEAVES_OFFSETS: [i32; 7] = [-1, 0, -2, 1, -3, 2, 3];

static LEAVES_CACHE: LazyLock<Mutex<(u64, HashMap<u32, bool>)>> =
    LazyLock::new(|| Mutex::new((0, HashMap::new())));

fn leaves(state: u32) -> bool {
    if state == UNLOADED_STATE {
        return false;
    }
    let generation = super::resource_generation();
    if generation != 0 {
        let guard = LEAVES_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.0 == generation
            && let Some(&cached) = guard.1.get(&state)
        {
            return cached;
        }
    }
    let matched = content::require()
        .ok()
        .and_then(|content| content.describe_state(state))
        .is_some_and(|block| {
            tags::require().is_ok_and(|tags| {
                tags.contains("block", LEAVES, block.split('[').next().unwrap_or(&block))
            })
        });
    if generation != 0 && super::resource_generation() == generation {
        let mut guard = LEAVES_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.0 != generation {
            guard.0 = generation;
            guard.1.clear();
        }
        if guard.1.len() >= 4096 {
            guard.1.clear();
        }
        guard.1.insert(state, matched);
    }
    matched
}

fn find_leaves(world: World<'_>, origin: Pos) -> Option<Pos> {
    if let Some(found) = world.find_tagged_block(origin, 15, &LEAVES_OFFSETS, LEAVES) {
        return found;
    }
    let mut eligible = HashMap::new();
    let mut points = Vec::new();
    let mut states = [UNLOADED_STATE; 1024];
    for radius in 0_i32..=15 {
        points.clear();
        for dx in -radius..=radius {
            for dz in -radius..=radius {
                if dx.abs().max(dz.abs()) == radius {
                    points.extend(LEAVES_OFFSETS.map(|dy| Pos {
                        x: origin.x + dx,
                        y: origin.y + dy,
                        z: origin.z + dz,
                    }));
                }
            }
        }
        for positions in points.chunks(states.len()) {
            let results = &mut states[..positions.len()];
            if world.read(positions, results)
                && let Some((&pos, _)) = positions
                    .iter()
                    .zip(results.iter().copied())
                    .find(|&(_, state)| *eligible.entry(state).or_insert_with(|| leaves(state)))
            {
                return Some(pos);
            }
        }
    }
    None
}
