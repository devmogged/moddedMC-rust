//! Held use and destinations for the Alex's Mobs 1.22.9 dimensional carvers.
use std::{
    collections::HashMap,
    num::NonZeroU32,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos,
    abi::{EntityView, heightmap},
    chunks::{self, ChunkTicket},
    content::{self, World, WorldExtension, loaded_worlds},
    effects,
    entities::{self, Entity},
    fluid_world,
    interaction::{ItemUse, ItemUseControl, ItemUseStagePhase},
    native_entity,
    player_transactions::StackEdit,
    stacks,
};

use super::{
    pack6f_extras::{CARVER, SHATTERED},
    void_portal::{self, CarverExit},
};

const OWNER: &str = "alexs-mobs";
const OVERWORLD: &str = "minecraft:overworld";
const CHARGE: u32 = 200;
const LOAD_GRACE: u32 = 60;
const DURATION: NonZeroU32 = NonZeroU32::MIN.saturating_add(CHARGE + LOAD_GRACE - 1);

struct Hold {
    entrance: [f64; 3],
    dimension: &'static str,
    main_hand: bool,
    shattered: bool,
    expires: i64,
    destination: Option<Destination>,
}

enum Destination {
    Origin {
        direction: [i8; 3],
        _ticket: ChunkTicket,
    },
    Exit(ExitLease),
}

struct ExitLease {
    exit: CarverExit,
    ticket: ChunkTicket,
}

static HELD: LazyLock<Mutex<HashMap<i32, Hold>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static PORTALS: LazyLock<Mutex<HashMap<[u8; 16], Vec<ChunkTicket>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    entities::require_dimension_destinations()?;
    loaded_worlds::require()?;
    chunks::require_tickets(OWNER)?;
    native_entity::require_staged_actor_pair()?;
    let world = content::require()?;
    world.require_extension(WorldExtension::Surface)?;
    world.require_extension(WorldExtension::Destroy)?;
    world.require_extension(WorldExtension::OutlineWithFluids)
}

pub(super) fn tick(world: World<'_>, now: u64) {
    if now.is_multiple_of(20)
        && world.dimension_id() == Some(OVERWORLD)
        && let Some(time) = world.game_time()
    {
        HELD.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|_, hold| time <= hold.expires);
    }
}

fn destination_chunk(dimension: &str, position: [f64; 3]) -> (String, i32, i32) {
    (
        dimension.to_owned(),
        (position[0].floor() as i32).div_euclid(16),
        (position[2].floor() as i32).div_euclid(16),
    )
}

fn lease(chunk: &(String, i32, i32)) -> Option<ChunkTicket> {
    // A ticking lease also activates saved actors at the other endpoint.
    chunks::require_tickets(OWNER)
        .ok()?
        .acquire(&chunk.0, chunk.1, chunk.2, 0, true)
}

pub(super) fn retain_pair(
    id: [u8; 16],
    (source_dimension, source): (&str, [f64; 3]),
    (destination_dimension, destination): (&str, [f64; 3]),
    shattered: bool,
) {
    let mut portals = PORTALS.lock().unwrap_or_else(PoisonError::into_inner);
    if let std::collections::hash_map::Entry::Vacant(entry) = portals.entry(id)
        && let Some(source_ticket) = lease(&destination_chunk(source_dimension, source))
        && let Some(destination_ticket) =
            lease(&destination_chunk(destination_dimension, destination))
    {
        entry.insert(pair_tickets(
            [source_ticket, destination_ticket],
            [
                (source_dimension, source),
                (destination_dimension, destination),
            ],
            shattered,
        ));
    }
}

fn pair_tickets(
    endpoints: [ChunkTicket; 2],
    positions: [(&str, [f64; 3]); 2],
    shattered: bool,
) -> Vec<ChunkTicket> {
    let mut tickets = Vec::from(endpoints);
    if shattered && let Ok(host) = chunks::require_tickets(OWNER) {
        for (dimension, position) in positions {
            let endpoint = block(position);
            let obstruction = void_portal::obstruction_cell(position);
            let chunk = (obstruction.x.div_euclid(16), obstruction.z.div_euclid(16));
            if chunk != (endpoint.x.div_euclid(16), endpoint.z.div_euclid(16))
                && let Some(ticket) = host.acquire(dimension, chunk.0, chunk.1, 0, false)
            {
                tickets.push(ticket);
            }
        }
    }
    tickets
}

pub(super) fn release_pair(id: [u8; 16]) {
    PORTALS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
}

fn look(view: EntityView) -> [f64; 3] {
    let (sin_yaw, cos_yaw) = f64::from(view.yaw).to_radians().sin_cos();
    let (sin_pitch, cos_pitch) = f64::from(view.pitch).to_radians().sin_cos();
    [-sin_yaw * cos_pitch, -sin_pitch, cos_yaw * cos_pitch]
}

fn cardinal(direction: [f64; 3]) -> [i8; 3] {
    let mut axis = 0;
    for i in [1, 2] {
        if direction[i].abs() > direction[axis].abs() {
            axis = i;
        }
    }
    let mut normal = [0; 3];
    normal[axis] = if direction[axis].is_sign_negative() {
        -1
    } else {
        1
    };
    normal
}

fn block([x, y, z]: [f64; 3]) -> Pos {
    Pos {
        x: x.floor() as i32,
        y: y.floor() as i32,
        z: z.floor() as i32,
    }
}

fn shattered_position(origin: Pos, facing: [i8; 3], min: i32, max: i32, distance: f64) -> Pos {
    match facing[1] {
        -1 => Pos {
            y: min + 1,
            ..origin
        },
        1 => Pos {
            y: max - 1,
            ..origin
        },
        _ => {
            let steps = (distance - 5.0).min(1_000_000.0) as i32;
            Pos {
                x: origin.x.saturating_sub(i32::from(facing[0]) * steps),
                y: origin.y,
                z: origin.z.saturating_sub(i32::from(facing[2]) * steps),
            }
        }
    }
}

fn destination(
    world: World<'_>,
    player: Entity<'_>,
    view: EntityView,
    shattered: bool,
    previous: Option<Destination>,
) -> Option<Destination> {
    match previous {
        Some(Destination::Exit(exit)) => return Some(Destination::Exit(exit)),
        Some(Destination::Origin { direction, _ticket }) => {
            return match world.surface_height(0, 0, heightmap::MOTION_BLOCKING) {
                Some(y) => origin_exit(y, direction),
                None => Some(Destination::Origin { direction, _ticket }),
            };
        }
        None => {}
    }
    let lookup = entities::require_dimension_destinations().ok()?;
    let mut direction = cardinal(look(view));
    // The original carver turns an upward attachment into downward attachment.
    direction[1] = direction[1].abs();
    let (dimension, position, lifespan) = if shattered {
        let dimension = world.dimension_id()?;
        let bounds = lookup.destination(dimension)?;
        let origin = block(view.position);
        let distance = bounds
            .border
            .distance(f64::from(origin.x), f64::from(origin.z));
        (
            dimension.to_owned(),
            shattered_position(
                origin,
                direction.map(|v| -v),
                bounds.min_y,
                bounds.max_y,
                distance,
            ),
            void_portal::SHATTERED_LIFESPAN,
        )
    } else if let Some(respawn) = lookup.personal_respawn(player.as_player()?) {
        let mut position = respawn.position;
        position.y = position.y.checked_add(2)?;
        (respawn.dimension, position, 1200)
    } else {
        if let Some(y) = world.surface_height(0, 0, heightmap::MOTION_BLOCKING) {
            return origin_exit(y, direction);
        }
        let ticket =
            chunks::require_tickets(OWNER)
                .ok()?
                .acquire(world.dimension_id()?, 0, 0, 0, false)?;
        return Some(Destination::Origin {
            direction,
            _ticket: ticket,
        });
    };
    prepare_exit(dimension, position, direction, lifespan)
}

fn origin_exit(height: i32, direction: [i8; 3]) -> Option<Destination> {
    prepare_exit(
        OVERWORLD.to_owned(),
        Pos {
            x: 0,
            y: height.checked_add(2)?,
            z: 0,
        },
        direction,
        1200,
    )
}

fn prepare_exit(
    dimension: String,
    position: Pos,
    direction: [i8; 3],
    lifespan: u16,
) -> Option<Destination> {
    let lookup = entities::require_dimension_destinations().ok()?;
    let bounds = lookup.destination(&dimension)?;
    let position = bounds.border.clamp(
        [
            position.x,
            position.y.clamp(bounds.min_y, bounds.max_y - 1),
            position.z,
        ]
        .map(|value| f64::from(value) + 0.5),
    );
    let ticket = lease(&destination_chunk(&dimension, position))?;
    Some(Destination::Exit(ExitLease {
        exit: CarverExit {
            dimension,
            position,
            direction,
            lifespan,
        },
        ticket,
    }))
}

fn entrance_hit(world: World<'_>, eye: [f64; 3], end: [f64; 3]) -> Option<[f64; 3]> {
    let fluid = fluid_world::require_geometry().ok()?;
    let mut closest = world.outline(eye, end)?.location.0;
    let distance_squared = |point: [f64; 3]| {
        point
            .into_iter()
            .zip(eye)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>()
    };
    let mut distance = distance_squared(closest);
    let lower = block(std::array::from_fn(|i| eye[i].min(end[i])));
    let upper = block(std::array::from_fn(|i| eye[i].max(end[i])));
    for x in lower.x..=upper.x {
        for y in lower.y..=upper.y {
            for z in lower.z..=upper.z {
                if let Some(hit) = fluid.clip(world, Pos { x, y, z }, eye, end) {
                    let candidate = distance_squared(hit);
                    if candidate < distance {
                        distance = candidate;
                        closest = hit;
                    }
                }
            }
        }
    }
    Some(closest)
}

fn begin(
    ctx: &ItemUse<'_, ItemUseStagePhase>,
    player: Entity<'_>,
    view: EntityView,
) -> Option<Hold> {
    let direction = look(view);
    let normal = cardinal(direction);
    let mut eye = view.position;
    eye[1] += player.eye_height()?;
    let end = std::array::from_fn(|i| eye[i] + direction[i] * 1.5);
    let hit = ctx.world.outline_with_fluids(eye, end)?.location.0;
    Some(Hold {
        entrance: std::array::from_fn(|i| hit[i] - f64::from(normal[i]) * 0.1),
        dimension,
        main_hand: ctx.main_hand,
        shattered,
        expires: ctx
            .world
            .game_time()?
            .saturating_add(i64::from(CHARGE + LOAD_GRACE)),
        destination: None,
    })
}

pub(super) fn use_control(
    ctx: &mut ItemUse<'_, ItemUseStagePhase>,
    elapsed: u32,
) -> ItemUseControl {
    debug_assert!(matches!(ctx.item, CARVER | SHATTERED));
    let (Some(player), Some(time)) = (ctx.player, ctx.world.game_time()) else {
        return ItemUseControl::Handled;
    };
    let id = player.id();
    let previous = HELD
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
    if ctx.phase == ItemUseStagePhase::Start {
        let Some(hold) = player.view().and_then(|view| begin(ctx, player, view)) else {
            return ItemUseControl::Handled;
        };
        HELD.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, hold);
        return ItemUseControl::Start(DURATION);
    }
    if ctx.phase != ItemUseStagePhase::Tick {
        return ItemUseControl::Handled;
    }
    let (Some(mut hold), Some(view)) = (previous, player.view()) else {
        return ItemUseControl::Stop;
    };
    if time > hold.expires
        || hold.main_hand != ctx.main_hand
        || hold.shattered != (ctx.item == SHATTERED)
        || Some(hold.dimension) != ctx.world.dimension_id()
        || view
            .position
            .into_iter()
            .zip(hold.entrance)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>()
            > 9.0
    {
        player.player_item_ready(ctx.item, 40);
        return ItemUseControl::Stop;
    }
    if elapsed >= CHARGE {
        let charge_view = *hold.charged_view.get_or_insert(view);
        let waiting_for_origin = hold.origin.is_some()
            && ctx
                .world
                .surface_height(0, 0, heightmap::MOTION_BLOCKING)
                .is_none();
        if waiting_for_origin {
            HELD.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(id, hold);
            return ItemUseControl::Handled;
        }
        // Freeze the destination at charge completion. Looking around while
        // the chunk loads must not start new remote generation requests.
        let Some(destination) = destination(
            ctx.world,
            player,
            view,
            hold.shattered,
            hold.destination.take(),
        ) else {
            return ItemUseControl::Stop;
        };
        match destination {
            Destination::Exit(ExitLease { exit, ticket }) if exit_loaded(&exit) => {
                return finish(ctx, player, hold.entrance, &exit, ticket);
            }
            pending => hold.destination = Some(pending),
        }
    }
    if elapsed < CHARGE {
        if let Ok(equipment) = moddedmc_api::equipment::require() {
            equipment.swing_living_arm(player, ctx.main_hand);
        }
        if elapsed.is_multiple_of(5)
            && let Ok(fx) = effects::require()
        {
            ctx.world
                .emit_game_event("minecraft:item_interact_start", view.position, Some(id));
            fx.play_sound(
                ctx.world,
                view.position,
                "minecraft:block.netherite_block.hit",
                effects::SOUND_PLAYERS,
                1.0,
                0.5 + super::random(1024) as f32 / 1024.,
            );
        }
    }
    HELD.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(id, hold);
    ItemUseControl::Handled
}

fn exit_loaded(exit: &CarverExit) -> bool {
    loaded_worlds::require().is_ok_and(|worlds| {
        worlds.with_world(&exit.dimension, |world| {
            world.block_solid(block(exit.position)).is_some()
        }) == Some(true)
    })
}

fn finish(
    ctx: &mut ItemUse<'_, ItemUseStagePhase>,
    player: Entity<'_>,
    entrance: [f64; 3],
    exit: &CarverExit,
    destination_ticket: ChunkTicket,
) -> ItemUseControl {
    let Some(expected) = ctx.stack.read() else {
        return ItemUseControl::Stop;
    };
    let replacement = if ctx.creative {
        expected.clone()
    } else {
        let Some(damaged) = stacks::require()
            .ok()
            .and_then(|stacks| stacks.damage(&expected, 1))
        else {
            return ItemUseControl::Stop;
        };
        damaged
    };
    let Some(source_dimension) = ctx.world.dimension_id() else {
        return ItemUseControl::Stop;
    };
    let Some(source_ticket) = lease(&destination_chunk(source_dimension, entrance)) else {
        return ItemUseControl::Stop;
    };
    if let Some(id) = void_portal::spawn_carver(
        ctx,
        player,
        entrance,
        exit,
        StackEdit {
            expected: &expected,
            replacement: &replacement,
        },
    ) {
        PORTALS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(id)
            .or_insert_with(|| {
                pair_tickets(
                    [source_ticket, destination_ticket],
                    [
                        (source_dimension, entrance),
                        (&exit.dimension, exit.position),
                    ],
                    exit.lifespan == void_portal::SHATTERED_LIFESPAN,
                )
            });
        player.player_item_ready(ctx.item, CHARGE);
        let position = player.view().map_or(entrance, |v| v.position);
        ctx.world
            .emit_game_event("minecraft:item_interact_start", position, Some(player.id()));
        if let Ok(fx) = effects::require() {
            fx.play_sound(
                ctx.world,
                position,
                "minecraft:block.glass.break",
                effects::SOUND_PLAYERS,
                1.0,
                0.5,
            );
        }
    }
    ItemUseControl::Stop
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floor_to_block_preserves_negative_entrance_cells() {
        assert_eq!(
            block([-0.1, -63.5, 16.0]),
            Pos {
                x: -1,
                y: -64,
                z: 16
            }
        );
    }

    #[test]
    fn shattered_destination_uses_height_limits_and_border_margin() {
        let origin = Pos { x: 2, y: 64, z: 15 };
        assert_eq!(
            shattered_position(origin, [0, -1, 0], -64, 320, 100.0).y,
            -63
        );
        assert_eq!(
            shattered_position(origin, [0, 1, 0], -64, 320, 100.0).y,
            319
        );
        assert_eq!(shattered_position(origin, [-1, 0, 0], -64, 320, 20.9).x, 17);
        assert_eq!(
            shattered_position(origin, [0, 0, -1], -64, 320, 3_000_000.0).z,
            1_000_015
        );
    }
}
