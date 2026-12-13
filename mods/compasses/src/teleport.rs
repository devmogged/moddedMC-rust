//! Teleport using a retained chunk and a fresh standing-height check.

use moddedmc_api::{
    MenuButton, Player, Pos,
    chunks::ChunkTicket,
    content::{SafeLanding, World},
    entities::{Entity, EntityChange, SET_MOTION, SET_ON_GROUND},
};

use crate::{HOST, Host, Selection, hud, options, state::NATURE, with_runtime};

const TELEPORT_LIMIT: usize = 16;
const TELEPORT_WAIT_TICKS: u64 = 200;

pub(super) struct Pending {
    entity: i32,
    item: &'static str,
    dimension: String,
    expected: Vec<u8>,
    target: Pos,
    until: u64,
    _ticket: ChunkTicket,
}

pub(super) fn offered(player: &Player<'_>, selection: &Selection) -> bool {
    options(selection.item).is_some_and(|options| options.allow_teleport)
        && permitted(player, selection.item)
        && selection
            .state
            .tracker()
            .is_some_and(|(world, _)| world == selection.dimension)
}

pub(super) fn button(token: u128) -> MenuButton {
    MenuButton {
        label: "Teleport".into(),
        tooltip: "Travel to the saved target in this dimension".into(),
        action: format!("compasses:teleport/{token:x}/0"),
    }
}

fn permitted(player: &Player<'_>, item: &str) -> bool {
    player.is_listed_operator() == Some(true)
        || (item == NATURE
            && player.has_named_permission("naturescompass:naturescompass.teleport") == Some(true))
}

fn exact_held(
    host: &Host,
    player: &Player<'_>,
    entity: Entity<'_>,
    item: &str,
    data: &[u8],
) -> bool {
    hud::held_compasses(entity).any(|(id, bytes)| id == item && bytes == data)
        && host.stacks.contains(player, item, data)
}

pub(super) fn request(player: &Player<'_>, selection: Selection) {
    let Some(host) = HOST.get() else { return };
    let Some(tickets) = host.travel else { return };
    if !offered(player, &selection) {
        player.send_message("Compass teleport is unavailable for this player or target.");
        return;
    }
    let Some((dimension, target)) = selection.state.tracker() else {
        return;
    };
    let held = player.with_entity_context(|world, entity| {
        entity.id() == selection.entity
            && world.dimension_id() == Some(dimension)
            && exact_held(host, player, entity, selection.item, &selection.expected)
    });
    if held != Some(true) {
        player.send_message("Hold the same compass in the target dimension.");
        return;
    }
    let Some(ticket) = tickets.acquire(
        dimension,
        target.x.div_euclid(16),
        target.z.div_euclid(16),
        0,
        false,
    ) else {
        player.send_message("The destination chunk is unavailable.");
        return;
    };
    let pending = Pending {
        entity: selection.entity,
        item: selection.item,
        dimension: dimension.to_owned(),
        expected: selection.expected,
        target,
        until: moddedmc_api::tick_count().saturating_add(TELEPORT_WAIT_TICKS),
        _ticket: ticket,
    };
    let queued = with_runtime(|state| {
        if state.teleports.len() >= TELEPORT_LIMIT || state.teleports.contains_key(player.name()) {
            return false;
        }
        state.teleports.insert(player.name().to_owned(), pending);
        true
    });
    if !queued {
        player.send_message("A compass teleport is already pending or the queue is full.");
    }
}

pub(super) fn tick(host: &Host, world: World<'_>, dimension: &str) {
    if !crate::has_teleports() {
        return;
    }
    let now = moddedmc_api::tick_count();
    let jobs = with_runtime(|rt| {
        rt.teleports
            .extract_if(|_, pending| pending.dimension == dimension)
            .collect::<Vec<_>>()
    });
    for (owner, pending) in jobs {
        let retry = host.entities.with_entity(world, pending.entity, |entity| {
            let Some(player) = entity.as_player().filter(|player| player.name() == owner) else {
                return false;
            };
            if player.dimension() != dimension
                || !permitted(&player, pending.item)
                || !exact_held(host, &player, entity, pending.item, &pending.expected)
            {
                player.send_message(
                    "Compass teleport cancelled. Hold the same compass with teleport permission.",
                );
                return false;
            }
            let Some(sea_level) = world.sea_level() else {
                player.send_message("The destination dimension is unavailable.");
                return false;
            };
            let target = pending.target;
            match world.safe_landing_near_loaded(target.x, target.z, sea_level) {
                SafeLanding::Unavailable if now < pending.until => true,
                SafeLanding::StandingAt(landing) => {
                    finish(&player, entity, dimension, target, landing);
                    false
                }
                _ => {
                    player.send_message("No safe landing was found at the compass target.");
                    false
                }
            }
        }) == Some(true);
        if retry {
            with_runtime(|rt| {
                rt.teleports.entry(owner).or_insert(pending);
            });
        }
    }
}

fn finish(player: &Player<'_>, entity: Entity<'_>, dimension: &str, target: Pos, landing: i32) {
    let [x, y, z] = [
        f64::from(target.x) + 0.5,
        f64::from(landing),
        f64::from(target.z) + 0.5,
    ];
    entity.stop_riding();
    if player.teleport(dimension, x, y, z, None)
        && entity.player_fall_flying() != Some(true)
        && let Some(view) = entity.view().filter(|view| view.position == [x, y, z])
    {
        entity.change(&EntityChange {
            mask: SET_MOTION | SET_ON_GROUND,
            on_ground: true,
            motion: [view.motion[0], 0.0, view.motion[2]],
            ..EntityChange::default()
        });
        entity.reset_fall_distance();
    }
}
