//! Host reload and console-only test and benchmark commands:
//!   moddedmc reload                                reload registered mod configurations
//!   moddedmc place <block-id> <count> <x> <y> <z>   grid of `count` blocks in the overworld
//!   moddedmc dump <block-id> [limit]                log live blocks and their state bytes
//!   moddedmc displays <selector> <x> <y> <z> <radius>  count moving native block states
//!   moddedmc goals <mob-id>                        inspect active goals and steering
//! Work is queued and done at the start of the next tick.

use std::{fmt::Write as _, sync::Arc};

static HAS_CONSOLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

use pumpkin_core::{
    block::entities::create_block_entity_for_state,
    command::{
        argument_builder::{ArgumentBuilder, command, literal},
        context::CommandContext,
        node::{CommandExecutor, CommandExecutorResult},
    },
    entity::decoration::display::BlockDisplayEntity,
    plugin::{BoxFuture, Cancellable, EventRwHandler, server::server_command::ServerCommandEvent},
    server::Server,
    world::World,
};
use pumpkin_util::{
    math::{position::BlockPos, vector3::Vector3},
    text::TextComponent,
};
use pumpkin_world::world::BlockFlags;

use crate::{
    HOST, KEY_STATE, NAMESPACE, decode_state, index_insert, lock, notify_placed, read,
    read_block_id, write_identity,
};

pub enum Request {
    Reload,
    Place {
        block: String,
        count: u32,
        origin: BlockPos,
    },
    Dump {
        block: String,
        limit: usize,
    },
    Displays {
        selector: String,
        center: Vector3<f64>,
        radius: f64,
    },
    Goals(String),
}

pub struct ConsoleHandler;

struct Reload;

impl CommandExecutor for Reload {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        lock(&HOST.console).push(Request::Reload);
        HAS_CONSOLE.store(true, std::sync::atomic::Ordering::Release);
        context
            .source
            .send_feedback(TextComponent::text("Mod configuration reload queued"), true);
        Ok(1)
    }
}

pub fn register_reload_command(server: &Server) {
    // Use the same operator permission as vanilla datapack reload.
    let node = command("moddedmc", "Manage moddedMC")
        .requires("minecraft:command.reload")
        .then(literal("reload").executes(Reload))
        .into();
    crate::native::install_command(server, &node);
}

impl EventRwHandler<ServerCommandEvent> for ConsoleHandler {
    fn handle<'a>(
        &'a self,
        _server: &'a Arc<Server>,
        event: &'a mut ServerCommandEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let line = event.command.trim().trim_start_matches('/').to_owned();
            let Some(args) = line.strip_prefix("moddedmc ") else {
                return;
            };
            event.set_cancelled(true);
            if let Some(request) = parse(args) {
                lock(&HOST.console).push(request);
                HAS_CONSOLE.store(true, std::sync::atomic::Ordering::Release);
            } else {
                tracing::warn!(
                    "usage: moddedmc reload | moddedmc place <block-id> <count> <x> <y> <z> | moddedmc dump <block-id> [limit] | moddedmc goals <mob-id> | moddedmc displays <selector> <x> <y> <z> <radius>"
                );
            }
        })
    }
}

fn parse(args: &str) -> Option<Request> {
    let parts: Vec<&str> = args.split_whitespace().collect();
    match parts.as_slice() {
        ["reload"] => Some(Request::Reload),
        ["displays", selector, x, y, z, radius] if selector.len() <= 512 => {
            let finite = |s: &str| s.parse::<f64>().ok().filter(|v| v.is_finite());
            let radius = finite(radius)?;
            (0.0..=64.0).contains(&radius).then_some(Request::Displays {
                selector: (*selector).to_owned(),
                center: Vector3::new(finite(x)?, finite(y)?, finite(z)?),
                radius,
            })
        }
        ["goals", kind] if kind.len() <= 256 => Some(Request::Goals((*kind).to_owned())),
        ["place", block, count, x, y, z] => Some(Request::Place {
            block: (*block).to_owned(),
            count: count.parse().ok()?,
            origin: BlockPos(Vector3::new(
                x.parse().ok()?,
                y.parse().ok()?,
                z.parse().ok()?,
            )),
        }),
        ["dump", block] => Some(Request::Dump {
            block: (*block).to_owned(),
            limit: 10,
        }),
        ["dump", block, limit] => Some(Request::Dump {
            block: (*block).to_owned(),
            limit: limit.parse().ok()?,
        }),
        _ => None,
    }
}

pub fn run_queued(server: &Arc<Server>) {
    if !HAS_CONSOLE.swap(false, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    let requests = std::mem::take(&mut *lock(&HOST.console));
    if requests.is_empty() {
        return;
    }
    let world = server
        .worlds
        .load()
        .iter()
        .find(|w| w.dimension.minecraft_name == "minecraft:overworld")
        .cloned();
    for request in requests {
        match request {
            Request::Reload => crate::interfaces::reload_configs(),
            Request::Displays {
                selector,
                center,
                radius,
            } => {
                if let Some(world) = &world {
                    displays(world, &selector, center, radius);
                }
            }
            Request::Goals(kind) => {
                if let Some(world) = &world {
                    goals(world, &kind);
                }
            }
            Request::Place {
                block,
                count,
                origin,
            } => {
                if let Some(world) = &world {
                    place(world, &block, count, origin);
                }
            }
            Request::Dump { block, limit } => {
                if let Some(world) = &world {
                    dump(world, &block, limit);
                }
            }
        }
    }
}

/// The same native state can have different vanilla carriers in different packs.
fn displays(world: &World, selector: &str, center: Vector3<f64>, radius: f64) {
    let Some((block, properties)) = crate::content::selector(selector)
        .and_then(|(name, props)| pumpkin_data::content::block(name).map(|block| (block, props)))
    else {
        tracing::warn!("Unknown native display selector {selector}");
        return;
    };
    let matches = |id| {
        pumpkin_data::content::state(id).is_some_and(|state| {
            state.block.id == block.id
                && properties
                    .iter()
                    .all(|(k, v)| state.properties.get(k) == Some(v))
        })
    };
    if !block.states.iter().any(|state| matches(state.id.as_u32())) {
        tracing::warn!("No registered states match {selector}");
        return;
    }
    let count = world
        .entities
        .load_full()
        .iter()
        .filter(|entity| {
            let Some(display) = entity.cast_any().downcast_ref::<BlockDisplayEntity>() else {
                return false;
            };
            let base = entity.get_entity();
            !base.removed.load(std::sync::atomic::Ordering::Relaxed)
                && (base.pos.load() - center).length_squared() <= radius * radius
                && matches(display.get_block_state() as u32)
        })
        .count();
    tracing::info!(
        "displays {selector} at {} {} {} count={count}",
        center.x,
        center.y,
        center.z
    );
}

fn goals(world: &World, kind: &str) {
    let entities = world.entities.load_full();
    let mut found = 0;
    for entity in entities.iter() {
        if crate::mobs::registered_kind(entity.as_ref()) != Some(kind) {
            continue;
        }
        let Some(mob) = entity.get_mob() else {
            continue;
        };
        let base = entity.get_entity();
        let id = base.entity_id;
        let at = base.block_pos.load().0;
        let grounded = base.on_ground.load(std::sync::atomic::Ordering::Relaxed);
        let (navigating, target) = {
            let steered = mob.get_mob_entity().steered();
            let nav = steered.navigator();
            (!nav.is_idle(), nav.get_target_pos())
        };
        let destination = target.filter(|_| navigating).map_or_else(
            || "none".to_owned(),
            |pos| format!("{},{},{}", pos.0.x, pos.0.y, pos.0.z),
        );
        let running = crate::mob_ai::running_goals(mob);
        let (last, wanted) = {
            let control = lock(&mob.get_mob_entity().move_control);
            (control.get_wanted_position(), control.has_wanted())
        };
        tracing::info!(
            "goals {kind} id={id} at={},{},{} last={},{},{} wanted={wanted} running=[{running}] grounded={grounded} navigating={navigating} destination={destination}",
            at.x,
            at.y,
            at.z,
            last.x,
            last.y,
            last.z
        );
        found += 1;
        if found == 16 {
            break;
        }
    }
    if found == 0 {
        tracing::info!("goals {kind} no loaded mobs");
    }
}

/// Places `count` blocks in a square grid on the plane at `origin.y`, one block apart.
fn place(world: &Arc<World>, id: &str, count: u32, origin: BlockPos) {
    let block_idx = read(&HOST.registry).block(id);
    let Some(block_idx) = block_idx else {
        tracing::warn!("moddedmc place: unknown block {id}");
        return;
    };
    let side = (f64::from(count).sqrt().ceil() as i32).max(1);
    let placed = place_grid(world, block_idx, count, origin, side);
    for &pos in &placed {
        notify_placed(world, pos, block_idx, None);
    }
    tracing::info!(
        "moddedmc place: placed {}/{count} {id} from {origin:?} ({side} per row)",
        placed.len()
    );
}

fn place_grid(
    world: &Arc<World>,
    block_idx: usize,
    count: u32,
    origin: BlockPos,
    side: i32,
) -> Vec<BlockPos> {
    let registry = read(&HOST.registry);
    let block = &registry.blocks[block_idx];
    let entity = &registry.entity_types[block.entity_type];
    let state = block.stand_in.default_state.id;
    let mut placed = Vec::new();
    for i in 0..count.cast_signed() {
        let pos = BlockPos(Vector3::new(
            origin.0.x + i % side,
            origin.0.y,
            origin.0.z + i / side,
        ));
        world.set_block_state(&pos, state, BlockFlags::NOTIFY_ALL);
        if world.get_block_entity(&pos).is_none()
            && let Some(block_entity) = create_block_entity_for_state(state, pos)
        {
            world.add_block_entity(block_entity);
        }
        if world.get_block_entity(&pos).is_none() {
            continue; // chunk not loaded
        }
        write_identity(world, &pos, block, entity);
        index_insert(world, pos, block.entity_type, crate::phase_count(entity));
        placed.push(pos);
    }
    placed
}

fn dump(world: &Arc<World>, id: &str, limit: usize) {
    let mut found: Vec<(BlockPos, Vec<u8>)> = world
        .custom_block_entity_data
        .iter()
        .filter(|e| e.value().get_compound(NAMESPACE).is_some())
        .map(|e| *e.key())
        .filter(|pos| read_block_id(world, pos).as_deref() == Some(id))
        .filter(|pos| {
            world
                .block_entities
                .get(&pos.chunk_position())
                .is_some_and(|c| c.contains_key(pos))
        })
        // A debug dump shows the raw bytes, whatever layout version they were saved with.
        .filter_map(|pos| {
            let tag = world.get_block_entity_custom_data(&pos, NAMESPACE, KEY_STATE)?;
            Some((pos, decode_state(tag)?))
        })
        .collect();
    found.sort_by_key(|(pos, _)| (pos.0.x, pos.0.y, pos.0.z));
    tracing::info!("moddedmc dump: {} live {id}", found.len());
    for (pos, state) in found.iter().take(limit) {
        let hex = state.iter().fold(String::new(), |mut hex, b| {
            let _ = write!(hex, "{b:02x}");
            hex
        });
        tracing::info!(
            "moddedmc dump: {id} at {} {} {} state={hex}",
            pos.0.x,
            pos.0.y,
            pos.0.z
        );
    }
}
