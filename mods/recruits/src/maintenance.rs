//! Settle recruit actions after entity ticks release their mutation fences.
use std::{
    collections::{BTreeMap, HashMap},
    sync::{LazyLock, Mutex},
};

use moddedmc_api::{
    content::World,
    entities::{ENTITY_ALIVE, Entity},
};

use crate::{
    ENTITIES, MOBS, ai, config,
    model::{Class, Recruit},
    units, upkeep,
};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Identity {
    uuid: [u8; 16],
    owner: Option<[u8; 16]>,
    epoch: u64,
}

struct Request {
    identity: Identity,
    periodic: bool,
    groups: bool,
    supply_visit: bool,
    deferred_food: Option<Box<upkeep::Upkeep>>,
}

static REQUESTS: LazyLock<Mutex<HashMap<usize, BTreeMap<i32, Request>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_REQUESTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn enqueue(world: World<'_>, mob: Entity<'_>, state: &Recruit, periodic: bool) {
    enqueue_action(world, mob, state, periodic, false, None);
}

pub(crate) fn enqueue_groups(world: World<'_>, mob: Entity<'_>, state: &Recruit) {
    enqueue_action(world, mob, state, false, true, None);
}

// The queue has already been drained for this world. Recheck the same
// owner/epoch and exact outstanding food order on the next maintenance tick.
pub(crate) fn defer_food(
    world: World<'_>,
    mob: Entity<'_>,
    state: &Recruit,
    visit: Box<upkeep::Upkeep>,
) {
    enqueue_action(world, mob, state, false, false, Some(visit));
}

fn enqueue_action(
    world: World<'_>,
    mob: Entity<'_>,
    state: &Recruit,
    periodic: bool,
    groups: bool,
    deferred_food: Option<Box<upkeep::Upkeep>>,
) {
    let Some(uuid) = MOBS.get().and_then(|mobs| mobs.uuid(mob)) else {
        return;
    };
    let identity = Identity {
        uuid,
        owner: state.owner,
        epoch: state.ownership_epoch,
    };
    let Ok(mut queued) = REQUESTS.lock() else {
        return;
    };
    let requests = queued.entry(world.id()).or_default();
    let request = requests.entry(mob.id()).or_insert(Request {
        identity,
        periodic: false,
        groups: false,
        supply_visit: false,
        deferred_food: None,
    });
    if request.identity != identity {
        *request = Request {
            identity,
            periodic: false,
            groups: false,
            supply_visit: false,
            deferred_food: None,
        };
    }
    request.periodic |= periodic;
    request.groups |= groups;
    request.supply_visit |= !periodic && !groups;
    if deferred_food.is_some() {
        request.deferred_food = deferred_food;
    }
    HAS_REQUESTS.store(true, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn tick(world: World<'_>) {
    if !HAS_REQUESTS.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let (Some(entities), Some(mobs), Some(queued)) = (
        ENTITIES.get(),
        MOBS.get(),
        REQUESTS.lock().ok().and_then(|mut requests| {
            let queued = requests.remove(&world.id());
            HAS_REQUESTS.store(!requests.is_empty(), std::sync::atomic::Ordering::Relaxed);
            queued
        }),
    ) else {
        return;
    };
    for (id, request) in queued {
        let _ = entities.with_entity(world, id, |mob| {
            if mobs.uuid(mob) != Some(request.identity.uuid) || mob.flags() & ENTITY_ALIVE == 0 {
                return;
            }
            if request.groups {
                crate::groups::reconcile(world, mob);
            }
            let Some(state) = ai::state(mob).filter(|state| {
                state.owner == request.identity.owner
                    && state.ownership_epoch == request.identity.epoch
            }) else {
                return;
            };
            if request.periodic && periodic(world, mob, state) {
                return;
            }
            if request.supply_visit {
                upkeep::complete_visit(world, mob, request.deferred_food.as_deref());
            }
        });
    }
}

fn periodic(world: World<'_>, mob: Entity<'_>, state: Recruit) -> bool {
    let resupply = state.needs_patrol_tick();
    let mission = state.mission.is_some();
    let noble = state.class == Class::Noble && state.owner.is_none();
    if state.owner.is_some()
        && config::payment().enabled
        && units::tick_payment(world, mob, state, false)
    {
        return true;
    }
    upkeep::advance(world, mob);
    if resupply {
        crate::routes::tick_resupply(world, mob);
        crate::routes::tick_tactics(world, mob);
    }
    if mission && let Some(current) = ai::state(mob) {
        crate::special::tick(world, mob, current);
    }
    if noble && let Some(current) = ai::state(mob) {
        crate::noble::tick(world, mob, current);
    }
    false
}
