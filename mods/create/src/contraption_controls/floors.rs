//! Floor selection from a console on a moving elevator.

use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use moddedmc_api::{Menu, MenuButton, Player, abi::Pos, content::World};

use crate::{ENTITIES, elevator::ElevatorMotion, states, with_world};

const PREFIX: &str = "create:elevator_floor/";
const PAGE_SIZE: usize = 24;
const SESSION_TICKS: u64 = 600;
static NONCE: AtomicU64 = AtomicU64::new(1);
static SESSIONS: LazyLock<Mutex<HashMap<String, Session>>> = LazyLock::new(Mutex::default);

struct Session {
    dimension: String,
    actor: i32,
    pulley: Pos,
    display: i32,
    incarnation: u64,
    nonce: u64,
    expires: u64,
    page: usize,
    offered: Vec<i32>,
}

pub(crate) fn open(
    world: World<'_>,
    actor: i32,
    pulley: Pos,
    display: i32,
    motion: &ElevatorMotion,
) {
    let (Some(entities), Some(dimension), Some(snapshot)) = (
        ENTITIES.get(),
        world.dimension_id(),
        world.entity_snapshot(pulley),
    ) else {
        return;
    };
    entities.with_entity(world, actor, |actor| {
        if let Some(player) = actor.as_player() {
            show(
                world,
                &player,
                motion,
                Session {
                    dimension: dimension.to_owned(),
                    actor: actor.id(),
                    pulley,
                    display,
                    incarnation: snapshot.incarnation,
                    nonce: 0,
                    expires: moddedmc_api::tick_count() + SESSION_TICKS,
                    page: 0,
                    offered: Vec::new(),
                },
            );
        }
    });
}

fn show(world: World<'_>, player: &Player<'_>, motion: &ElevatorMotion, mut session: Session) {
    let Some(states) = states() else { return };
    let floors = motion.floor_menu_entries(world, states);
    session.nonce = NONCE.fetch_add(1, Ordering::Relaxed);
    session.page = session.page.min(floors.len().saturating_sub(1) / PAGE_SIZE);
    let nonce = session.nonce;
    let slice = floors.iter().skip(session.page * PAGE_SIZE).take(PAGE_SIZE);
    let mut buttons = Vec::new();
    session.offered.clear();
    for (y, short, long, reachable) in slice {
        if *reachable {
            session.offered.push(*y);
        }
        buttons.push(MenuButton {
            label: short.clone(),
            tooltip: long.clone(),
            action: format!("{PREFIX}{nonce}/floor/{y}"),
        });
    }
    if session.page > 0 {
        buttons.push(MenuButton {
            label: "Previous page".into(),
            tooltip: String::new(),
            action: format!("{PREFIX}{nonce}/page/{}", session.page - 1),
        });
    }
    if (session.page + 1) * PAGE_SIZE < floors.len() {
        buttons.push(MenuButton {
            label: "Next page".into(),
            tooltip: String::new(),
            action: format!("{PREFIX}{nonce}/page/{}", session.page + 1),
        });
    }
    let body = if floors.is_empty() {
        buttons.push(MenuButton {
            label: "Close".into(),
            tooltip: String::new(),
            action: format!("{PREFIX}{nonce}/close/0"),
        });
        "No floors".into()
    } else if let Some((_, label, _, _)) = floors
        .iter()
        .find(|(y, _, _, reachable)| *reachable && *y == motion.target)
    {
        format!("Destination {label}")
    } else {
        "Choose a floor".into()
    };
    {
        let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        sessions.retain(|_, session| session.expires > moddedmc_api::tick_count());
        sessions.insert(player.name().into(), session);
    }
    player.show_menu(&Menu {
        title: "Elevator Floors".into(),
        body,
        buttons,
    });
}

pub(crate) fn click(player: &Player<'_>, action: &str) {
    let Some((nonce, operation, value)) = action.strip_prefix(PREFIX).and_then(|action| {
        let (nonce, action) = action.split_once('/')?;
        let (operation, value) = action.split_once('/')?;
        Some((
            nonce.parse::<u64>().ok()?,
            operation,
            value.parse::<i32>().ok()?,
        ))
    }) else {
        return;
    };
    let mut session = {
        let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        if !sessions.get(player.name()).is_some_and(|session| {
            session.nonce == nonce && session.expires > moddedmc_api::tick_count()
        }) {
            return;
        }
        let Some(session) = sessions.remove(player.name()) else {
            return;
        };
        session
    };
    if operation == "close" {
        return;
    }
    player.with_entity_context(|world, entity| {
        if entity.id() != session.actor
            || world.dimension_id() != Some(session.dimension.as_str())
            || world
                .entity_snapshot(session.pulley)
                .is_none_or(|snapshot| snapshot.incarnation != session.incarnation)
            || moddedmc_api::mobs::require()
                .ok()
                .and_then(|mobs| mobs.game_mode(entity))
                == Some(3)
        {
            return;
        }
        let Some(states) = states() else { return };
        with_world(world, |kinetics| {
            let Some(be) = kinetics.get_mut(session.pulley) else {
                return;
            };
            let Some(pulley) = be.pulley.as_mut() else {
                return;
            };
            if !pulley.can_use_floor_control(session.pulley, session.display, player) {
                return;
            }
            let Some(motion) = pulley.floor_motion_mut() else {
                return;
            };
            if operation == "page" && value >= 0 {
                session.page = value as usize;
                show(world, player, motion, session);
            } else if operation == "floor" && session.offered.contains(&value) {
                be.dirty |= motion.request_floor(world, states, value);
            }
        });
    });
}
