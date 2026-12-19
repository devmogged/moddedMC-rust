//! Server equivalent of the Recruits 1.15.2 world map's MessageTeleportPlayer.
//! The request supplies a column only, never a player, dimension or target Y.
use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicBool, Ordering},
};

use moddedmc_api::{
    Command, Player, RegistrationError, Registry,
    abi::heightmap,
    chunks::ChunkTicket,
    commands::{Argument, Commands, Node},
    content::World,
    entities::{ENTITY_ALIVE, Entity},
};

pub(crate) const TELEPORT: u64 = 1315;
const MIN_COLUMN: i32 = -30_000_000;
const MAX_COLUMN: i32 = 29_999_999;
const DENIED: &str = "Map teleport requires a creative operator";

// Keep the large main tree within the host's 320-node limit, as with
// /recruits-faction and /recruitsclaimadmin. Gate this entire root at op 2.
pub(crate) fn register(
    reg: &mut Registry<'_>,
    commands: Commands,
) -> Result<(), RegistrationError> {
    const COORD: Argument = Argument::Integer {
        min: MIN_COLUMN,
        max: MAX_COLUMN,
    };
    commands.add(
        reg,
        "recruits-map",
        "Teleport yourself to a map column in Creative mode",
        2,
        &[
            Node {
                parent: None,
                name: "teleport",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(0),
                name: "x",
                argument: COORD,
                tag: None,
            },
            Node {
                parent: Some(1),
                name: "z",
                argument: COORD,
                tag: Some(TELEPORT),
            },
        ],
    )
}

fn allowed(mode: Option<i32>, permission: Option<u8>) -> bool {
    mode == Some(1) && permission.is_some_and(|level| level >= 2)
}

// ServerLevel.getChunk is synchronous upstream. Our SDK grants asynchronous
// leases: one non-ticking column ticket per player, no queue persistence.
const MAX_PENDING: usize = 8;
const TIMEOUT: u64 = 200;
const UNAVAILABLE: &str = "Map teleport: destination column unavailable";

struct Request {
    owner: [u8; 16],
    entity_id: i32,
    dimension: &'static str,
    origin: [f64; 3],
    x: i32,
    z: i32,
    issued: u64,
    _ticket: ChunkTicket,
}

static PENDING: Mutex<Vec<Arc<Request>>> = Mutex::new(Vec::new());
static ACTIVE: AtomicBool = AtomicBool::new(false);

// Take only the exact pending request that was checked. In particular, a
// newer command must never be removed or completed by the previous tick.
// Returning the lease out of the lock avoids calling back into the host
// under PENDING, including through ChunkTicket::drop.
fn take(matches: impl Fn(&Arc<Request>) -> bool) -> Option<Arc<Request>> {
    let mut queue = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
    let index = queue.iter().position(matches)?;
    let request = queue.swap_remove(index);
    ACTIVE.store(!queue.is_empty(), Ordering::Release);
    Some(request)
}

fn height(world: World<'_>, x: i32, z: i32) -> Option<i32> {
    world
        .surface_height(x, z, heightmap::MOTION_BLOCKING_NO_LEAVES)
        .zip(world.min_y())
        .map(|(y, floor)| y.max(floor))
}

fn jump(player: Player<'_>, x: i32, y: i32, z: i32) -> Result<String, &'static str> {
    if !player.teleport(
        player.dimension(),
        f64::from(x) + 0.5,
        f64::from(y),
        f64::from(z) + 0.5,
        None,
    ) {
        return Err("Map teleport failed");
    }
    Ok(format!("Map teleport: {x} {y} {z}"))
}

pub(crate) fn can_jump(player: Player<'_>, entity: Entity<'_>) -> bool {
    allowed(
        crate::MOBS.get().and_then(|m| m.game_mode(entity)),
        player.permission_level(),
    )
}

fn parse_column(input: &str) -> Option<(i32, i32)> {
    let mut fields = input.split_whitespace();
    let mut coordinate = || {
        fields
            .next()?
            .parse::<i32>()
            .ok()
            .filter(|value| (MIN_COLUMN..=MAX_COLUMN).contains(value))
    };
    let column = (coordinate()?, coordinate()?);
    fields.next().is_none().then_some(column)
}

pub(crate) fn map_click(
    player: Player<'_>,
    world: World<'_>,
    sender: Entity<'_>,
    input: &str,
) -> String {
    let Some((x, z)) = parse_column(input) else {
        return "Enter two map coordinates: X Z".into();
    };
    request(player, world, sender, x, z).unwrap_or_else(str::to_owned)
}

fn request(
    player: Player<'_>,
    world: World<'_>,
    entity: Entity<'_>,
    x: i32,
    z: i32,
) -> Result<String, &'static str> {
    let mobs = crate::MOBS.get().ok_or(DENIED)?;
    let owner = mobs.uuid(entity).ok_or(DENIED)?;
    drop(take(|r| r.owner == owner));
    if !can_jump(player, entity) {
        return Err(DENIED);
    }
    if let Some(y) = height(world, x, z) {
        return jump(player, x, y, z);
    }
    let dimension = player.dimension();
    if world.dimension_id() != Some(dimension) || world.min_y().is_none() {
        return Err(UNAVAILABLE);
    }
    let request = Arc::new(Request {
        owner,
        entity_id: entity.id(),
        dimension,
        origin: entity.view().ok_or(UNAVAILABLE)?.position,
        x,
        z,
        issued: moddedmc_api::tick_count(),
        _ticket: crate::chunk_loading::map_ticket(dimension, x, z).ok_or(UNAVAILABLE)?,
    });
    let mut queue = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
    if queue.len() >= MAX_PENDING || queue.iter().any(|other| other.owner == owner) {
        return Err(UNAVAILABLE);
    }
    queue.push(request);
    ACTIVE.store(true, Ordering::Release);
    Ok(format!("Map teleport: loading {x} {z}"))
}

fn still_here(origin: [f64; 3], current: [f64; 3], issued: u64, now: u64) -> bool {
    now.checked_sub(issued).is_some_and(|age| age < TIMEOUT)
        && origin
            .into_iter()
            .zip(current)
            .all(|(a, b)| (a - b).abs() <= 0.1)
}

pub(crate) fn tick(world: World<'_>) {
    if !ACTIVE.load(Ordering::Acquire) {
        return;
    }
    let (Some(entities), Some(mobs), Some(dimension)) = (
        crate::ENTITIES.get(),
        crate::MOBS.get(),
        world.dimension_id(),
    ) else {
        return;
    };
    let now = moddedmc_api::tick_count();
    let requests = PENDING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    for request in requests {
        if request.dimension != dimension && now.saturating_sub(request.issued) < TIMEOUT {
            continue;
        }
        let finish = || take(|current| Arc::ptr_eq(current, &request));
        let waiting = entities.with_entity_uuid(world, request.owner, |current, entity| {
            let player = entity.as_player()?;
            if entity.id() != request.entity_id
                || player.dimension() != request.dimension
                || current.dimension_id() != Some(request.dimension)
            {
                return None;
            }
            if !allowed(mobs.game_mode(entity), player.permission_level())
                || entity.flags() & ENTITY_ALIVE == 0
                || !still_here(request.origin, entity.view()?.position, request.issued, now)
            {
                if finish().is_some() {
                    player.send_message("Map teleport cancelled");
                }
                return None;
            }
            let Some(y) = height(current, request.x, request.z) else {
                return Some(());
            };
            if finish().is_some() {
                match jump(player, request.x, y, request.z) {
                    Ok(reply) => player.send_message(&reply),
                    Err(reason) => player.send_message(reason),
                }
            }
            None
        });
        // An absent player, replaced login or changed dimension cancels.
        // Only a matching sender with a still-unloaded column waits.
        if waiting.flatten().is_none() {
            drop(finish());
        }
    }
}

pub(crate) fn teleport(command: Command<'_>, commands: Commands) -> i32 {
    let (Some(x), Some(z)) = (
        commands.integer(&command, "x"),
        commands.integer(&command, "z"),
    ) else {
        return 0;
    };
    match command.player.ok_or(DENIED).and_then(|sender| {
        sender
            .with_entity_context(|world, entity| request(sender, world, entity, x, z))
            .unwrap_or(Err(DENIED))
    }) {
        Ok(reply) => {
            command.reply(&reply);
            1
        }
        Err(reason) => {
            command.reply(reason);
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creative_and_level_two_are_independently_required() {
        for mode in [None, Some(0), Some(1), Some(2), Some(3)] {
            for level in [None, Some(0), Some(1), Some(2), Some(3), Some(4)] {
                assert_eq!(
                    allowed(mode, level),
                    matches!((mode, level), (Some(1), Some(2..=4)))
                );
            }
        }
    }

    #[test]
    fn map_input_is_exactly_two_block_coordinates_not_an_arbitrary_destination() {
        assert_eq!(parse_column(" -1025  1760 "), Some((-1025, 1760)));
        assert_eq!(
            parse_column("-30000000 29999999"),
            Some((MIN_COLUMN, MAX_COLUMN))
        );
        for bad in [
            "",
            "1",
            "2 4 6",
            "30000000 1",
            "0 -30000001",
            "1.5 2",
            "1 2/3",
            "alice 1 2",
        ] {
            assert_eq!(parse_column(bad), None);
        }
    }

    #[test]
    fn moving_or_expired_senders_do_not_finish_a_deferred_jump() {
        let from = [-0.5, 120.0, 2.5];
        assert!(still_here(from, from, 50, 50 + TIMEOUT - 1));
        assert!(!still_here(from, from, 50, 50 + TIMEOUT));
        assert!(!still_here(from, from, 50, 49));
        for axis in 0..3 {
            let mut moved = from;
            moved[axis] += 1.0;
            assert!(!still_here(from, moved, 50, 51));
        }
    }
}
