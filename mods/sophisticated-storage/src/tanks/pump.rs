//! Installed tank pumps: the actorless adjacent native-tank route.
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use moddedmc_api::{
    Pos, abi,
    content::{self, ContentEvent, World},
};

use super::{BUCKET, columns, filters, is_state, stack_upgrades, voids};
use crate::inventory::Compound;
use fastnbt::Value;

const BASIC: &str = "sophisticatedstorage:pump_upgrade";
const ADVANCED: &str = "sophisticatedstorage:advanced_pump_upgrade";
const SUCCESS_TICKS: u64 = 20;
const IDLE_TICKS: u64 = 40;
const DIRECTIONS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];

#[derive(Clone, Copy)]
struct Ticket {
    incarnation: u64,
    due: u64,
}

type Schedule = HashMap<usize, HashMap<Pos, Ticket>>;
static SCHEDULE: LazyLock<Mutex<Schedule>> = LazyLock::new(Mutex::default);
static ACTIVE: AtomicBool = AtomicBool::new(false);

pub(super) fn is_id(id: &str) -> bool {
    matches!(id, BASIC | ADVANCED)
}

#[derive(Clone, Copy)]
struct Pump<'a> {
    input: bool,
    filters: Option<&'a Compound>,
}

fn installed(data: &Compound) -> impl Iterator<Item = Pump<'_>> {
    stack_upgrades::installed(data).iter().filter_map(|entry| {
        let Value::Compound(upgrade) = entry else {
            return None;
        };
        filters::item_id(upgrade).filter(|id| is_id(id))?;
        let settings = filters::settings(upgrade);
        let flag = |key| settings.and_then(|settings| settings.get(key));
        if flag("enabled") == Some(&Value::Byte(0))
            || flag("interact_with_fluid_handlers") == Some(&Value::Byte(0))
        {
            return None;
        }
        let fluids = match flag("filter_fluids") {
            Some(Value::Compound(set)) if set.len() <= 4 => Some(set),
            None => None,
            _ => return None,
        };
        Some(Pump {
            input: flag("is_input") != Some(&Value::Byte(0)),
            filters: fluids,
        })
    })
}

impl Pump<'_> {
    fn matches(self, fluid: &str) -> bool {
        let Some(samples) = self.filters.filter(|samples| !samples.is_empty()) else {
            return true;
        };
        if samples.iter().any(|(slot, value)| {
            !matches!(slot.as_str(), "0" | "1" | "2" | "3") || !matches!(value, Value::String(_))
        }) {
            return false;
        }
        samples
            .values()
            .any(|value| matches!(value, Value::String(id) if id == fluid))
    }
}

pub(super) fn changed(world: World<'_>, position: Pos) {
    let next = columns::Column::load(world, position)
        .filter(columns::Column::fully_loaded)
        .and_then(|column| {
            let (pos, saved, tank) = column.root();
            installed(&tank.data).next()?;
            Some((*pos, saved.incarnation))
        });
    let Ok(mut schedule) = SCHEDULE.lock() else {
        return;
    };
    let positions = schedule.entry(world.id()).or_default();
    if next.is_none_or(|(root, _)| root != position) {
        positions.remove(&position);
    }
    if let Some((root, incarnation)) = next {
        let ticket = positions.entry(root).or_insert(Ticket {
            incarnation,
            due: 0,
        });
        if ticket.incarnation != incarnation {
            *ticket = Ticket {
                incarnation,
                due: 0,
            };
        }
    }
    ACTIVE.store(
        schedule.values().any(|positions| !positions.is_empty()),
        Ordering::Release,
    );
}

fn offset(pos: Pos, [x, y, z]: [i32; 3]) -> Option<Pos> {
    Some(Pos {
        x: pos.x.checked_add(x)?,
        y: pos.y.checked_add(y)?,
        z: pos.z.checked_add(z)?,
    })
}

fn move_between(
    source: columns::Column,
    target: columns::Column,
    pump: Pump<'_>,
) -> Option<Vec<columns::Change>> {
    if source.root().0 == target.root().0
        || !source.fully_loaded()
        || !target.fully_loaded()
        || source.len() + target.len() > abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
    {
        return None;
    }
    let (fluid, available, _) = source.total()?;
    let (other, stored, capacity) = target.total()?;
    if fluid.is_empty()
        || !pump.matches(fluid)
        || (stored != 0 && other != fluid)
        || voids(&target.root().2.data, fluid, filters::VoidMode::Always)
    {
        return None;
    }
    // The released default rate scales by height but floors at one bucket;
    // the native bounded column stays below that floor at the pinned rate.
    let requested = available.min(BUCKET).min(capacity.saturating_sub(stored));
    if requested == 0 {
        return None;
    }
    let fluid = fluid.to_owned();
    let (received, target_edits) = target.exchange(&fluid, requested, true)?;
    if received != requested {
        return None;
    }
    let (debited, mut edits) = source.exchange(&fluid, received, false)?;
    if debited != received {
        return None;
    }
    edits.extend(target_edits);
    Some(edits)
}

fn attempt(world: World<'_>, position: Pos, incarnation: u64) -> Option<bool> {
    let column = columns::Column::load(world, position)?;
    let (pos, saved, tank) = column.root();
    if *pos != position || saved.incarnation != incarnation || !column.fully_loaded() {
        return None;
    }
    let mut active = false;
    for pump in installed(&tank.data) {
        active = true;
        for delta in DIRECTIONS {
            let Some(other_pos) = offset(position, delta) else {
                continue;
            };
            let Some(other) = columns::Column::load(world, other_pos) else {
                continue;
            };
            let owned = columns::Column::load(world, position)?;
            if owned.root().0 != position
                || owned.root().1.incarnation != incarnation
                || owned.root().1.nbt != saved.nbt
            {
                return None;
            }
            let plan = if pump.input {
                move_between(other, owned, pump)
            } else {
                move_between(owned, other, pump)
            };
            let Some(edits) = plan else { continue };
            if !columns::commit(world, &edits) {
                return None;
            }
            for (pos, ..) in edits {
                super::refresh_contents(world, pos);
            }
            return Some(true);
        }
    }
    active.then_some(false)
}

pub(crate) fn tick(world: World<'_>, now: u64, events: &[ContentEvent]) {
    for event in events {
        if !is_state(event.state) && !is_state(event.previous) {
            continue;
        }
        if event.reason == content::UNLOADED {
            if ACTIVE.load(Ordering::Acquire)
                && let Ok(mut schedule) = SCHEDULE.lock()
            {
                if let Some(positions) = schedule.get_mut(&world.id()) {
                    positions.remove(&event.position);
                }
                ACTIVE.store(
                    schedule.values().any(|positions| !positions.is_empty()),
                    Ordering::Release,
                );
            }
        } else {
            changed(world, event.position);
        }
    }
    if !ACTIVE.load(Ordering::Acquire) {
        return;
    }
    let mut due = SCHEDULE
        .lock()
        .ok()
        .and_then(|mut schedule| {
            let positions = schedule.get_mut(&world.id())?;
            Some(
                positions
                    .iter_mut()
                    .filter_map(|(pos, ticket)| {
                        if ticket.due > now {
                            return None;
                        }
                        ticket.due = now.saturating_add(IDLE_TICKS);
                        Some((*pos, ticket.incarnation))
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .unwrap_or_default();
    due.sort_unstable_by_key(|(p, _)| (p.x, p.y, p.z));
    for (pos, incarnation) in due {
        match attempt(world, pos, incarnation) {
            Some(true) => {
                if let Ok(mut schedule) = SCHEDULE.lock()
                    && let Some(ticket) = schedule
                        .get_mut(&world.id())
                        .and_then(|positions| positions.get_mut(&pos))
                    && ticket.incarnation == incarnation
                {
                    ticket.due = now.saturating_add(SUCCESS_TICKS);
                }
            }
            Some(false) => {}
            None => changed(world, pos),
        }
    }
}
