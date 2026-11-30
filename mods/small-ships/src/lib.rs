//! Independent server-side implementation of Small Ships 2.0.2.
mod ammo;
mod seats;
mod ship;

use ammo::Ammo;
use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    abi::{ENTITY_LIVING, EntityChange, PLAYER_INPUT_JUMP, PLAYER_INPUT_SNEAK, Pos, SET_YAW},
    block_displays::{self, BlockDisplay, BlockDisplays},
    content::{self, Content, ContentEvent, World, WorldExtension},
    entities::{self, Entities, EntitiesExtension, Entity},
    interaction::{self, Interaction, ItemUse, ItemUsePhase, ItemUseResult, UseOnBlock, UseResult},
    items::{self, Item, Items},
    mobs::{self, Mobs, MobsExtension, ProjectileStep},
    native_entity::{self, ActorKind, Actors, Event, Phase, Spawn},
};
use seats::Seats;
use ship::{Ship, TYPES, WOODS, parse_item, profile};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock},
};

#[derive(Clone, Copy)]
struct Interfaces {
    content: Content,
    entities: Entities,
    mobs: Mobs,
    interaction: Interaction,
    items: Items,
    actors: Actors,
    displays: BlockDisplays,
}
static API: OnceLock<Interfaces> = OnceLock::new();
static KIND: OnceLock<ActorKind> = OnceLock::new();
struct Live {
    kind: usize,
    uuid: [u8; 16],
    displays: [Option<i32>; 4],
    jump_held: bool,
}
static LIVE: LazyLock<Mutex<HashMap<i32, Live>>> = LazyLock::new(Mutex::default);
static SHOTS: LazyLock<Mutex<HashMap<i32, Shot>>> = LazyLock::new(Mutex::default);
static SHIP_ACTION_LOCK: Mutex<()> = Mutex::new(());
const CANNON_DATA: &str = "smallships:cannons";
const SEAT_DATA: &str = "smallships:seats";

struct SmallShips;
impl Mod for SmallShips {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let content = content::require()?;
        for extension in [
            WorldExtension::FluidId,
            WorldExtension::CollisionShape,
            WorldExtension::Dimension,
            WorldExtension::GameTime,
            WorldExtension::Raycast,
        ] {
            content.require_extension(extension)?;
        }
        let entities = entities::require()?;
        for extension in [
            EntitiesExtension::Movement,
            EntitiesExtension::Carriers,
            EntitiesExtension::Data,
            EntitiesExtension::Player,
            EntitiesExtension::MayBuild,
            EntitiesExtension::MobGeometry,
        ] {
            entities.require_extension(extension)?;
        }
        let mobs = mobs::require()?;
        for extension in [
            MobsExtension::Taming,
            MobsExtension::ControlledProjectiles,
            MobsExtension::ControlledProjectileHit,
        ] {
            mobs.require_extension(extension)?;
        }
        let _ = API.set(Interfaces {
            content,
            entities,
            mobs,
            interaction: interaction::require()?,
            items: items::require()?,
            actors: native_entity::require()?,
            displays: block_displays::require()?,
        });
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let api = API.get().ok_or(RegistrationError::InvalidDefinition)?;
        for wood in WOODS {
            for kind in TYPES {
                let id = format!("smallships:{wood}_{kind}");
                api.items.add_item(
                    registry,
                    &Item {
                        id: &id,
                        display_name: &format!("{} {}", wood.replace('_', " "), kind),
                        carrier: "minecraft:oak_boat",
                        model: "minecraft:item/oak_boat",
                    },
                )?;
            }
        }
        for (id, name, carrier) in [
            ("smallships:cannon", "Ship cannon", "minecraft:iron_ingot"),
            (
                "smallships:cannon_ball",
                "Cannon ball",
                "minecraft:iron_nugget",
            ),
            (
                "smallships:chained_shot",
                "Chained shot",
                "minecraft:iron_nugget",
            ),
            (
                "smallships:grape_shot",
                "Grape shot",
                "minecraft:iron_nugget",
            ),
        ] {
            api.items.add_item(
                registry,
                &Item {
                    id,
                    display_name: name,
                    carrier,
                    model: if id == "smallships:cannon" {
                        "minecraft:item/iron_ingot"
                    } else {
                        "minecraft:item/iron_nugget"
                    },
                },
            )?;
        }
        let _ = KIND.set(api.actors.register(registry, actor_event)?);
        api.interaction.on_item_use(registry, item_use)?;
        api.interaction.on_use_on_block(registry, use_on_block)?;
        api.content.on_tick(registry, tick_shots)?;
        Ok(())
    }
}

fn block_pos(p: [f64; 3]) -> Pos {
    Pos {
        x: p[0].floor() as i32,
        y: p[1].floor() as i32,
        z: p[2].floor() as i32,
    }
}
fn water(world: World<'_>, p: [f64; 3]) -> bool {
    matches!(
        world.fluid_id(block_pos(p)).as_deref(),
        Some("minecraft:water" | "minecraft:flowing_water")
    )
}

// The host's normal Item.use hit ignores fluids. Trace the current view
// ourselves and stop at the first water cell, or the first solid obstacle.
fn aimed_water(world: World<'_>, player: Entity<'_>) -> Option<[f64; 3]> {
    let view = player.view()?;
    let eye = [
        view.position[0],
        view.position[1] + player.eye_height()?,
        view.position[2],
    ];
    let yaw = f64::from(view.yaw).to_radians();
    let pitch = f64::from(view.pitch).to_radians();
    let dir = [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ];
    for step in 1..=100 {
        let point = std::array::from_fn(|i| eye[i] + dir[i] * (f64::from(step) * 0.05));
        if !world.collision_shape(block_pos(point))?.is_empty() {
            return None;
        }
        if water(world, point) {
            return world
                .raycast(eye, point, Some(player.id()))
                .and_then(|(block, entity)| {
                    (block.is_none() && entity.is_none()).then_some(point)
                });
        }
    }
    None
}
fn clear_hull(world: World<'_>, ship: &Ship, p: [f64; 3]) -> bool {
    let Some(pr) = profile(ship.kind) else {
        return false;
    };
    let yaw = f64::from(ship.yaw).to_radians();
    for x in [-1., 0., 1.] {
        for z in [-1., 0., 1.] {
            let x = x * f64::from(pr.width) * 0.5;
            let z = z * f64::from(pr.length) * 0.5;
            let at = [
                p[0] + x * yaw.cos() - z * yaw.sin(),
                p[1],
                p[2] + x * yaw.sin() + z * yaw.cos(),
            ];
            if !water(world, [at[0], at[1] - 0.25, at[2]])
                || !world
                    .collision_shape(block_pos(at))
                    .is_some_and(|b| b.is_empty())
            {
                return false;
            }
        }
    }
    true
}

fn launch(world: World<'_>, player: Entity<'_>, item: &str, point: [f64; 3]) -> bool {
    let Some((wood, kind)) = parse_item(item) else {
        return false;
    };
    let (Some(api), Some(actor_kind), Some(view)) = (API.get(), KIND.get(), player.view()) else {
        return false;
    };
    if !player.may_build()
        || !point.iter().all(|v| v.is_finite())
        || point
            .iter()
            .zip(view.position)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>()
            > 36.
    {
        return false;
    }
    let Some(ship) = Ship::new(wood, kind, view.yaw) else {
        return false;
    };
    let Some(pr) = profile(kind) else {
        return false;
    };
    let p = [point[0], point[1].floor() + 0.99, point[2]];
    if !clear_hull(world, &ship, p) {
        return false;
    }
    let radius = f64::from(pr.width.max(pr.length)) / 2.;
    if !api
        .entities
        .entities_in(
            world,
            [p[0] - radius, p[1] - 0.5, p[2] - radius],
            [p[0] + radius, p[1] + 1.5, p[2] + radius],
            player.id(),
        )
        .is_empty()
    {
        return false;
    }
    let Ok(data) = serde_json::to_vec(&ship) else {
        return false;
    };
    api.actors.spawn(
        &world,
        *actor_kind,
        &Spawn {
            uuid: rand::random::<u128>().to_be_bytes(),
            position: p,
            width: pr.width,
            height: 1.5,
            physics: false,
            data: &data,
        },
    )
}

fn use_on_block(ctx: &mut UseOnBlock<'_>) -> UseResult {
    if parse_item(ctx.item).is_none() {
        return UseResult::Pass;
    }
    if ctx.stack.count() > 0
        && ctx.player.is_some_and(|player| {
            aimed_water(ctx.world, player).is_some_and(|p| launch(ctx.world, player, ctx.item, p))
        })
    {
        if !ctx.creative {
            ctx.stack.shrink(1);
        }
        UseResult::Consume
    } else {
        UseResult::Fail
    }
}

fn item_use(ctx: &mut ItemUse<'_>) -> ItemUseResult {
    let kit = parse_item(ctx.item).is_some();
    if !kit && ctx.item != "smallships:cannon" && Ammo::from_item(ctx.item).is_none() {
        return ItemUseResult::Pass;
    }
    if ctx.phase != ItemUsePhase::Start || ctx.stack.count() == 0 {
        return ItemUseResult::Handled;
    }
    let Some(player) = ctx.player else {
        return ItemUseResult::Handled;
    };
    let success = if kit {
        aimed_water(ctx.world, player)
            .is_some_and(|point| launch(ctx.world, player, ctx.item, point))
    } else {
        cannon_use(ctx, player)
    };
    if success && !ctx.creative {
        ctx.stack.shrink(1);
    }
    ItemUseResult::Handled
}

fn actor_event(event: Event<'_>) -> bool {
    let Some(api) = API.get() else { return false };
    let actor = event.actor;
    let id = actor.entity.id();
    if matches!(event.phase, Phase::Removed | Phase::Unloaded) {
        let live = LIVE.lock().unwrap().remove(&id);
        if let Some(live) = live {
            for display in live.displays.into_iter().flatten() {
                api.displays.remove(event.world, display);
            }
        }
        return true;
    }
    // A boarding request and a world tick can both change the saved helm and sail.
    let _guard = SHIP_ACTION_LOCK.lock().unwrap();
    let Some(mut ship) = actor
        .data()
        .and_then(|data| serde_json::from_slice::<Ship>(&data).ok())
        .filter(Ship::valid)
    else {
        return false;
    };
    let Some(pr) = profile(ship.kind) else {
        return false;
    };
    match event.phase {
        Phase::Loaded => {
            LIVE.lock().unwrap().insert(
                id,
                Live {
                    kind: ship.kind,
                    uuid: actor.uuid,
                    displays: [None; 4],
                    jump_held: false,
                },
            );
        }
        Phase::Used => {
            let Some(player) = event.player else {
                return false;
            };
            return player
                .with_entity_context(|_, rider| {
                    let passengers = api.mobs.passengers(actor.entity);
                    let Some(uuid) = api.mobs.uuid(rider) else {
                        return false;
                    };
                    let (mut seats, driver) =
                        current_seats(api, event.world, actor.entity, &passengers);
                    if rider.vehicle() == Some(id) {
                        if driver == Some(rider.id()) {
                            ship.toggle_sail();
                            if let Ok(bytes) = serde_json::to_vec(&ship) {
                                return actor.set_data(&bytes);
                            }
                        }
                        // The carrier has no clicked seat position. A guest can
                        // deliberately take the vacant helm by using the ship again.
                        return seats.assign_driver(uuid) && save_seats(actor.entity, &seats);
                    }
                    if rider.vehicle().is_some()
                        || passengers.len()
                            >= pr
                                .seats
                                .saturating_sub(usize::from(cannons(actor.entity).installed))
                        || api
                            .mobs
                            .player_input(rider)
                            .is_some_and(|i| i & PLAYER_INPUT_SNEAK != 0)
                    {
                        return false;
                    }
                    if !rider.start_riding(id, true) {
                        return false;
                    }
                    if seats.assign_driver(uuid) && !save_seats(actor.entity, &seats) {
                        rider.stop_riding();
                        return false;
                    }
                    true
                })
                .unwrap_or(false);
        }
        Phase::Tick => {
            let passengers = api.mobs.passengers(actor.entity);
            let (_, driver) = current_seats(api, event.world, actor.entity, &passengers);
            let input = driver.and_then(|rider| {
                api.entities
                    .with_entity(event.world, rider, |p| api.mobs.player_input(p))
                    .flatten()
            });
            let jumping = input.is_some_and(|bits| bits & PLAYER_INPUT_JUMP != 0);
            if let Some(live) = LIVE.lock().unwrap().get_mut(&id) {
                if jumping && !live.jump_held {
                    ship.toggle_sail();
                }
                live.jump_held = jumping;
            }
            let motion = ship.advance(input, cannons(actor.entity).installed);
            if let Some(view) = actor.entity.view() {
                let next = std::array::from_fn(|i| view.position[i] + motion[i]);
                if clear_hull(event.world, &ship, next) {
                    actor.entity.change(&EntityChange {
                        mask: SET_YAW,
                        yaw: ship.yaw,
                        ..Default::default()
                    });
                    if motion != [0.; 3] {
                        actor.entity.move_by(motion);
                    }
                } else {
                    ship.speed = 0.;
                    ship.rudder = 0.;
                    ship.yaw = view.yaw;
                }
            }
            if let Ok(bytes) = serde_json::to_vec(&ship) {
                actor.set_data(&bytes);
            }
        }
        _ => {}
    }
    if let Some(view) = actor.entity.view() {
        let mut live = LIVE.lock().unwrap();
        if let Some(live) = live.get_mut(&id) {
            draw(api, event.world, &ship, view.position, live);
        }
    }
    true
}

fn saved_seats(entity: Entity<'_>) -> Seats {
    entity
        .data(SEAT_DATA)
        .and_then(|data| fastnbt::from_bytes(&data).ok())
        .unwrap_or_default()
}

fn save_seats(entity: Entity<'_>, seats: &Seats) -> bool {
    fastnbt::to_bytes(seats).is_ok_and(|bytes| entity.set_data(SEAT_DATA, &bytes))
}

fn current_seats(
    api: &Interfaces,
    world: World<'_>,
    entity: Entity<'_>,
    passengers: &[i32],
) -> (Seats, Option<i32>) {
    let mut seats = saved_seats(entity);
    let driver = if seats.vacant() {
        None
    } else {
        passengers.iter().copied().find(|&id| {
            api.entities
                .with_entity(world, id, |rider| {
                    rider.vehicle() == Some(entity.id())
                        && api
                            .mobs
                            .uuid(rider)
                            .is_some_and(|uuid| seats.is_driver(uuid))
                })
                .unwrap_or(false)
        })
    };
    if seats.clear_absent_driver(driver.is_some()) {
        save_seats(entity, &seats);
    }
    (seats, driver)
}

fn draw(api: &Interfaces, world: World<'_>, ship: &Ship, position: [f64; 3], live: &mut Live) {
    let Some(pr) = profile(ship.kind) else { return };
    let wood = format!("minecraft:{}_planks", WOODS[ship.wood]);
    let yaw = -ship.yaw.to_radians() / 2.;
    let rotation = [0., yaw.sin(), 0., yaw.cos()];
    let parts = [
        (
            wood.as_str(),
            [-pr.width / 2., -0.3, -pr.length / 2.],
            [pr.width, 0.5, pr.length],
        ),
        (wood.as_str(), [-0.12, 0.2, -0.12], [0.24, 3., 0.24]),
        (
            "minecraft:white_wool",
            [-1., 1.2, -0.08],
            [2., f32::from(ship.sail) * 0.45 + 0.02, 0.16],
        ),
        (
            wood.as_str(),
            [-pr.width / 2., 0.2, -pr.length / 2.],
            [pr.width, 0.3, 0.35],
        ),
    ];
    for (slot, (block, offset, scale)) in live.displays.iter_mut().zip(parts) {
        let Some(state) = api.content.state(block) else {
            continue;
        };
        let angle = -ship.yaw.to_radians();
        let translation = [
            offset[0] * angle.cos() + offset[2] * angle.sin(),
            offset[1],
            -offset[0] * angle.sin() + offset[2] * angle.cos(),
        ];
        let display = BlockDisplay {
            position,
            translation,
            rotation,
            scale,
            transform_interpolation: 2,
            position_interpolation: 2,
            brightness: -1,
        };
        if slot.is_none_or(|id| !api.displays.update(world, id, &display)) {
            *slot = api.displays.spawn(world, state, &display);
        }
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct CannonData {
    installed: u8,
    #[serde(default)]
    next_fire: i64,
}
fn cannons(entity: Entity<'_>) -> CannonData {
    entity
        .data(CANNON_DATA)
        .and_then(|data| fastnbt::from_bytes(&data).ok())
        .unwrap_or_default()
}
struct Shot {
    dimension: &'static str,
    owner: i32,
    ship: i32,
    velocity: [f64; 3],
    age: u16,
    ammo: Ammo,
}
fn cannon_use(ctx: &ItemUse<'_>, player: Entity<'_>) -> bool {
    let Some(api) = API.get() else { return false };
    let Some(vehicle) = player.vehicle() else {
        return false;
    };
    let Some((kind, uuid)) = LIVE.lock().unwrap().get(&vehicle).map(|l| (l.kind, l.uuid)) else {
        return false;
    };
    let Some(pr) = profile(kind) else {
        return false;
    };
    let _guard = SHIP_ACTION_LOCK.lock().unwrap();
    api.entities
        .with_entity(ctx.world, vehicle, |entity| {
            if api.mobs.uuid(entity) != Some(uuid) {
                return false;
            }
            let passengers = api.mobs.passengers(entity);
            let (_, driver) = current_seats(api, ctx.world, entity, &passengers);
            if driver != Some(player.id()) {
                return false;
            }
            let mut data = cannons(entity);
            if ctx.item == "smallships:cannon" {
                if data.installed >= pr.cannons {
                    return false;
                }
                data.installed += 1;
                return fastnbt::to_bytes(&data)
                    .is_ok_and(|bytes| entity.set_data(CANNON_DATA, &bytes));
            }
            if data.installed == 0 {
                return false;
            }
            let Some(ammo) = Ammo::from_item(ctx.item) else {
                return false;
            };
            let Some(now) = ctx.world.game_time() else {
                return false;
            };
            if now < data.next_fire {
                return false;
            }
            let (Some(view), Some(dimension)) = (player.view(), ctx.world.dimension_id()) else {
                return false;
            };
            let yaw = f64::from(view.yaw).to_radians();
            let pitch = f64::from(view.pitch).to_radians();
            let direction = [
                -yaw.sin() * pitch.cos(),
                -pitch.sin(),
                yaw.cos() * pitch.cos(),
            ];
            let pos = [
                view.position[0] + direction[0] * 2.,
                view.position[1] + 1.5 + direction[1] * 2.,
                view.position[2] + direction[2] * 2.,
            ];
            let velocities = ammo.velocities(direction, &mut rand::rng());
            let mut shots = SHOTS.lock().unwrap();
            if shots.len() + velocities.len() > 256 {
                return false;
            }
            let mut spawned = Vec::with_capacity(velocities.len());
            for velocity in velocities {
                let Some(id) = api.mobs.spawn_controlled_projectile(
                    ctx.world,
                    "minecraft:snowball",
                    player.id(),
                    pos,
                    velocity,
                ) else {
                    for (id, _) in spawned {
                        api.entities.with_entity(ctx.world, id, |p| p.discard());
                    }
                    return false;
                };
                spawned.push((id, velocity));
            }
            data.next_fire = now.saturating_add(75);
            if !fastnbt::to_bytes(&data).is_ok_and(|bytes| entity.set_data(CANNON_DATA, &bytes)) {
                for (id, _) in spawned {
                    api.entities.with_entity(ctx.world, id, |p| p.discard());
                }
                return false;
            }
            for (id, velocity) in spawned {
                shots.insert(
                    id,
                    Shot {
                        dimension,
                        owner: player.id(),
                        ship: vehicle,
                        velocity,
                        age: 0,
                        ammo,
                    },
                );
            }
            true
        })
        .unwrap_or(false)
}

fn tick_shots(world: World<'_>, _time: u64, _events: &[ContentEvent]) {
    let (Some(api), Some(dimension)) = (API.get(), world.dimension_id()) else {
        return;
    };
    SHOTS.lock().unwrap().retain(|id, shot| {
        if shot.dimension != dimension {
            return true;
        }
        api.entities
            .with_entity(world, *id, |projectile| {
                shot.age += 1;
                if shot.age >= 100 {
                    projectile.discard();
                    return false;
                }
                let result =
                    api.mobs
                        .step_controlled_projectile_hit(projectile, shot.velocity, |e| {
                            e.id() != shot.owner
                                && e.id() != shot.ship
                                && e.vehicle() != Some(shot.ship)
                                && e.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0)
                        });
                if matches!(result, Some((ProjectileStep::Miss(_), _))) {
                    shot.velocity = shot.velocity.map(|v| v * 0.99);
                    shot.velocity[1] -= 0.06;
                    return true;
                }
                if let Some((ProjectileStep::Entity(_), Some((target, _)))) = result {
                    api.entities.with_entity(world, shot.owner, |owner| {
                        api.entities.with_entity(world, target, |target| {
                            api.mobs.hurt_from(
                                target,
                                projectile,
                                owner,
                                "minecraft:thrown",
                                shot.ammo.damage(),
                            )
                        });
                    });
                }
                projectile.discard();
                false
            })
            .unwrap_or(false)
    });
}

moddedmc_api::export_mod!(SmallShips);
