//! Transient Railways schedule transmitters. No item or actor is spawned or persisted.
use super::{carriage::Train, save::RailwayData, targeting::pos};
use crate::linked_controller::Key;
use moddedmc_api::{Pos, content::World};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

const DURATION: i64 = 8;

pub(super) struct Pending {
    train: i32,
    position: Pos,
    key: Key,
    power: u8,
    expires: i64,
}

impl Pending {
    pub(super) fn new(train: i32, position: Pos, key: Key, power: u8, now: i64) -> Self {
        Self {
            train,
            position,
            key,
            power,
            expires: now.saturating_add(DURATION),
        }
    }
}

/// The release uses the first carriage's leading travelling point, not a station
/// or the cab controller. The point may continue to move during the pulse.
pub(super) fn anchor(train: &Train, network: &RailwayData) -> Option<Pos> {
    let point = train.end_wheel(true)?.location(train.graph(network)?)?;
    let coordinates = [point.x, point.y, point.z];
    coordinates
        .iter()
        .all(|v| v.is_finite())
        .then(|| pos(coordinates.map(|v| v.floor() as i32)))
}

#[derive(Clone)]
struct Pulse {
    train: i32,
    position: Pos,
    key: Key,
    power: u8,
    expires: i64,
    announced: bool,
}

#[derive(Default)]
struct Pulses {
    world: HashMap<usize, Vec<Pulse>>,
}

static ACTIVE: LazyLock<Mutex<Pulses>> = LazyLock::new(Mutex::default);

fn alive(pulse: &Pulse, now: i64) -> bool {
    pulse.expires > now
}

/// Publish only after the same train archive advances and saves the instruction
/// cursor. Failed train saves must not leak an unsaved world pulse.
pub(super) fn commit(world: World<'_>, values: Vec<Pending>) {
    if values.is_empty() {
        return;
    }
    let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
    active
        .world
        .entry(world.id())
        .or_default()
        .extend(values.into_iter().map(|value| Pulse {
            train: value.train,
            position: value.position,
            key: value.key,
            power: value.power,
            expires: value.expires,
            announced: false,
        }));
}

/// Only existing real actors are updated. Start/removal (not motion) causes the
/// wireless network recalculation, as in `CustomRedstoneActor`.
pub(super) fn move_anchors(world: World<'_>, trains: &[Train], network: &RailwayData) {
    let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(pulses) = active.world.get_mut(&world.id())
        && let Some(now) = world.game_time()
    {
        for pulse in pulses.iter_mut().filter(|p| alive(p, now)) {
            if let Some(position) = trains
                .iter()
                .find(|train| train.id == pulse.train)
                .and_then(|train| anchor(train, network))
            {
                pulse.position = position;
            }
        }
    }
}

pub(crate) fn power_in(world: World<'_>, key: &Key, in_range: impl Fn(Pos) -> bool) -> u8 {
    let active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(pulses) = active.world.get(&world.id()) else {
        return 0;
    };
    let Some(now) = world.game_time() else {
        return 0;
    };
    pulses
        .iter()
        .filter(|p| alive(p, now) && &p.key == key && in_range(p.position))
        .map(|p| p.power)
        .max()
        .unwrap_or(0)
}

pub(crate) fn any(world: World<'_>, key: &Key) -> bool {
    let active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
    if active.world.is_empty() {
        return false;
    }
    let Some(now) = world.game_time() else {
        return false;
    };
    active
        .world
        .values()
        .flatten()
        .any(|p| alive(p, now) && &p.key == key)
}

/// Collect real additions/removals while locked, then let the ordinary
/// `RedstoneLinkNetworkHandler` analogue recompute without reentering this lock.
pub(crate) fn changed(world: World<'_>) -> Vec<(Pos, Key)> {
    let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(pulses) = active.world.get_mut(&world.id()) else {
        return Vec::new();
    };
    let Some(now) = world.game_time() else {
        return Vec::new();
    };
    let mut updates = Vec::new();
    pulses.retain_mut(|p| {
        if !alive(p, now) {
            if p.announced {
                updates.push((p.position, p.key.clone()));
            }
            return false;
        }
        if !p.announced {
            p.announced = true;
            updates.push((p.position, p.key.clone()));
        }
        true
    });
    if pulses.is_empty() {
        active.world.remove(&world.id());
    }
    updates
}

#[test]
fn transient_strength_expires_at_eight_ticks() {
    let key = {
        let empty = crate::redstone_link::Frequency::from_sample(
            &moddedmc_api::services::create_wireless_inputs::FrequencySample {
                item: None,
                dye: -1,
            },
        );
        (empty.clone(), empty)
    };
    let pulse = Pulse {
        train: 1,
        position: pos([4, 5, 6]),
        key,
        power: 7,
        expires: 108,
        announced: true,
    };
    for now in 100..108 {
        assert!(alive(&pulse, now));
    }
    assert!(!alive(&pulse, 108));
}
