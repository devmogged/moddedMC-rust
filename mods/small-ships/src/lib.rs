//! Independent server-side implementation of Small Ships 2.0.2.
mod ammo;
mod audio;
mod banner;
mod boat_physics;
mod cannon_controls;
mod cargo;
mod config;
mod construction;
mod damage;
mod dockyard;
mod ground_cannon;
mod leash;
mod name_tag;
mod npc_helm;
mod placement;
mod rider_actions;
mod seats;
mod shields;
mod ship;
mod supplies;
mod trajectory;
mod visuals;
mod water_mobs;
mod water_site;
mod wind;

use ammo::{Ammo, CannonData, Charge, broadside, next_velocity};
use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    abi::{
        ENTITY_LIVING, EntityChange, PLAYER_INPUT_SNEAK, Pos, SET_YAW, SOUND_BLOCKS, SOUND_NEUTRAL,
        UPDATE_ALL,
    },
    block_displays::{self, BlockDisplay, BlockDisplays},
    content::{self, BlockUpdate, Content, ContentEvent, World, WorldExtension},
    effects::{self, Effects},
    entities::{self, Entities, EntitiesExtension, Entity},
    interaction::{
        self, Interaction, InteractionExtension, ItemUse, ItemUsePhase, ItemUseResult, UseOnBlock,
        UseResult,
    },
    items::{self, Item, ItemDefaults, Items},
    mob_ai::{self, MobAi},
    mobs::{self, Mobs, MobsExtension, ProjectileContact},
    native_entity::{self, ActorKind, Actors, Event, Leashes, Phase, Spawn},
    stacks::{self, ItemStacks},
};
use seats::Seats;
use ship::{Ship, TYPES, WOODS, parse_item, profile};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock},
};

#[derive(Clone, Copy)]
struct Interfaces {
    lifecycle: moddedmc_api::lifecycle::Lifecycle,
    content: Content,
    entities: Entities,
    mobs: Mobs,
    tags: moddedmc_api::tags::Tags,
    boat_physics: moddedmc_api::boat_physics::BoatPhysics,
    mob_ai: MobAi,
    interaction: Interaction,
    hand_transaction: interaction::MobHandTransaction,
    items: Items,
    defaults: ItemDefaults,
    actors: Actors,
    transactions: native_entity::Transactions,
    leashes: Leashes,
    controls: native_entity::Controls,
    stacks: ItemStacks,
    block_outputs: moddedmc_api::block_output::BlockOutputs,
    hull_discard: moddedmc_api::block_output::ArchiveDiscard,
    hull_drops: moddedmc_api::block_output::ArchiveDrops,
    actor_archive: moddedmc_api::native_entity::JournaledData,
    saved_data: moddedmc_api::saved_data::SavedData,
    displays: BlockDisplays,
    item_displays: stacks::Displays,
    effects: Effects,
    fluids: moddedmc_api::fluid_world::FluidGeometry,
    fluid_flow: moddedmc_api::fluid_world::FluidFlow,
    fluid_world: moddedmc_api::fluid_world::FluidWorld,
    volumes: moddedmc_api::loaded_volume::RotatedVolume,
    movement_shapes: moddedmc_api::loaded_volume::MovementShapes,
    contacts: moddedmc_api::loaded_volume::Contacts,
}
static API: OnceLock<Interfaces> = OnceLock::new();
static KIND: OnceLock<ActorKind> = OnceLock::new();
struct Live {
    kind: usize,
    uuid: [u8; 16],
    wood: usize,
    health: f32,
    wreck: damage::Wreck,
    sunken_ticks: u32,
    ram_rearm_pos: Option<[f64; 3]>,
    ram_impulse: [f64; 2],
    boat_motion: boat_physics::Motion,
    discard_without_drops: bool,
    displays: [Option<i32>; 4],
    rig: visuals::LiveRig,
    banner: banner::LiveBanner,
    sail_banner: banner::LiveBanner,
    shield_visuals: shields::LiveShields,
    cargo_fills: Vec<f64>,
    displayed_sail_color: u8,
    repair: Option<damage::RepairRequest>,
    shield_mount: Option<shields::MountRequest>,
    cannon_aims: HashMap<[u8; 16], cannon_controls::AimSession>,
}
static LIVE: LazyLock<Mutex<HashMap<i32, Live>>> = LazyLock::new(Mutex::default);
static SHOTS: LazyLock<Mutex<HashMap<i32, Shot>>> = LazyLock::new(Mutex::default);
static SHIP_ACTION_LOCK: Mutex<()> = Mutex::new(());
const CANNON_DATA: &str = "smallships:cannons";
const SEAT_DATA: &str = "smallships:seats";

// Released non-block items; use inert vanilla carriers for the crafting materials.
const MATERIAL_ITEMS: [(&str, &str, &str, i32); 8] = [
    ("smallships:cannon", "Ship cannon", "iron_ingot", 1),
    ("smallships:cannon_ball", "Cannon ball", "iron_nugget", 16),
    ("smallships:chained_shot", "Chained shot", "iron_nugget", 16),
    ("smallships:grape_shot", "Grape shot", "iron_nugget", 16),
    (
        "smallships:fine_grain_powder",
        "Fine grain powder",
        "gunpowder",
        64,
    ),
    (
        "smallships:iron_scantlings",
        "Iron scantlings",
        "iron_ingot",
        1,
    ),
    (
        "smallships:copper_plating",
        "Copper plating",
        "copper_ingot",
        1,
    ),
    ("smallships:cotton_sails", "Cotton sails", "paper", 1),
];

fn item_model(id: &str, carrier: &str) -> String {
    if cfg!(feature = "original-assets") {
        format!("smallships:item/{}", id.trim_start_matches("smallships:"))
    } else {
        format!("minecraft:item/{carrier}")
    }
}

fn compare_actor_hand(
    ctx: &interaction::UseMob<'_>,
    expected_hand: &[u8],
    replacement_hand: &[u8],
    expected_payload: &[u8],
    replacement_payload: &[u8],
) -> bool {
    API.get().is_some_and(|api| {
        api.hand_transaction.compare_entity(
            ctx,
            moddedmc_api::player_transactions::StackEdit {
                expected: expected_hand,
                replacement: replacement_hand,
            },
            moddedmc_api::native_entity::PayloadEdit {
                expected: expected_payload,
                replacement: replacement_payload,
            },
            None,
            None,
        )
    })
}

struct SmallShips;
impl Mod for SmallShips {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        config::load();
        audio::start()?;
        visuals::start()?;
        rider_actions::start()?;
        wind::start()?;
        cargo::start()?;
        construction::start()?;
        shields::start()?;
        let content = content::require()?;
        content.require_block_material()?;
        let interaction = interaction::require()?;
        interaction.require_extension(InteractionExtension::BlockUse)?;
        interaction.require_extension(InteractionExtension::ActorUse)?;
        let hand_transaction = interaction::require_mob_hand_transaction()?;
        hand_transaction.require_entity_edits()?;
        interaction.require_extension(InteractionExtension::PreUseRay)?;
        for extension in [
            WorldExtension::FluidId,
            WorldExtension::CollisionShape,
            WorldExtension::Dimension,
            WorldExtension::GameTime,
            WorldExtension::WeatherState,
            WorldExtension::RainExposure,
            WorldExtension::Raycast,
            WorldExtension::BiomeWaterColor,
            WorldExtension::ContentEntityTransaction,
            WorldExtension::ContentEntityArchiveTransaction,
            WorldExtension::CompareTransition,
            WorldExtension::DescribeState,
            WorldExtension::BlockSolid,
        ] {
            content.require_extension(extension)?;
        }
        let entities = entities::require()?;
        for extension in [
            EntitiesExtension::Movement,
            EntitiesExtension::Carriers,
            EntitiesExtension::Data,
            EntitiesExtension::Player,
            EntitiesExtension::PlayerInventory,
            EntitiesExtension::MayBuild,
            EntitiesExtension::MobGeometry,
            EntitiesExtension::Damage,
            EntitiesExtension::EntityEvents,
            EntitiesExtension::Pickable,
            EntitiesExtension::ProjectileIdentity,
            EntitiesExtension::RidingQueries,
            EntitiesExtension::VehicleLaunch,
        ] {
            entities.require_extension(extension)?;
        }
        let mobs = mobs::require()?;
        for extension in [
            MobsExtension::Taming,
            MobsExtension::ControlledProjectiles,
            MobsExtension::ControlledProjectileHit,
            MobsExtension::ControlledProjectileContact,
            MobsExtension::MultipartRegions,
        ] {
            mobs.require_extension(extension)?;
        }
        let actors = native_entity::require()?;
        actors.require_damage_region()?;
        let effects = effects::require()?;
        effects.require_game_events()?;
        effects.require_mob_explosion()?;
        effects.require_pvp()?;
        let actors = native_entity::require()?;
        actors.require_seats()?;
        actors.require_journaled_spawn()?;
        actors.require_seat_policies()?;
        actors.require_passenger_seats()?;
        actors.require_persistent_dismount()?;
        let leashes = native_entity::require_leashes()?;
        leashes.require_fence_actions()?;
        leashes.require_shear()?;
        let _ = API.set(Interfaces {
            lifecycle: moddedmc_api::lifecycle::require()?.require_config_reload()?,
            content,
            entities,
            mobs,
            tags: moddedmc_api::tags::require()?,
            boat_physics: moddedmc_api::boat_physics::require()?,
            mob_ai: mob_ai::require()?,
            interaction,
            hand_transaction,
            items: items::require()?,
            defaults: items::require_defaults()?,
            actors,
            transactions: native_entity::require_block_transactions()?,
            leashes,
            controls: native_entity::require_controls()?,
            stacks: stacks::require()?,
            block_outputs: moddedmc_api::block_output::require()?,
            hull_discard: moddedmc_api::block_output::require_archive_discard()?,
            hull_drops: moddedmc_api::block_output::require_archive_drops()?,
            actor_archive: actors.require_journaled_data()?,
            saved_data: moddedmc_api::saved_data::require()?,
            displays: block_displays::require()?,
            item_displays: stacks::require_displays()?,
            effects,
            fluids: moddedmc_api::fluid_world::require_geometry()?,
            fluid_flow: moddedmc_api::fluid_world::require_flow()?,
            fluid_world: moddedmc_api::fluid_world::require()?,
            volumes: moddedmc_api::loaded_volume::require_rotated()?,
            movement_shapes: moddedmc_api::loaded_volume::require_movement_shapes()?,
            contacts: moddedmc_api::loaded_volume::require_contacts()?,
        });
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let api = API.get().ok_or(RegistrationError::InvalidDefinition)?;
        api.lifecycle.on_config_reload(registry, config::reload)?;
        for wood in WOODS {
            for kind in TYPES {
                let id = format!("smallships:{wood}_{kind}");
                api.items.add_item(
                    registry,
                    &Item {
                        id: &id,
                        display_name: &format!("{} {}", wood.replace('_', " "), kind),
                        carrier: "minecraft:oak_boat",
                        model: &item_model(&id, "oak_boat"),
                    },
                )?;
            }
        }
        for (id, name, carrier, max_count) in MATERIAL_ITEMS {
            let carrier_id = format!("minecraft:{carrier}");
            let defaults = stack_defaults(&carrier_id, max_count)
                .map_err(|_| RegistrationError::InvalidDefinition)?;
            api.defaults.add_item(
                registry,
                &Item {
                    id,
                    display_name: name,
                    carrier: &carrier_id,
                    model: &item_model(id, carrier),
                },
                &defaults,
            )?;
        }
        let _ = KIND.set(api.actors.register(registry, actor_event)?);
        api.actors
            .on_passenger_seats(registry, ship_passenger_seats)?;
        api.leashes.on_shear(registry, leash::KEY, leash::shear)?;
        moddedmc_api::services::ship_operator::publish(
            registry,
            npc_helm::vessel,
            npc_helm::request,
        )?;
        moddedmc_api::services::ship_operator::publish_broadside(
            registry,
            cannon_controls::request_npc_broadside,
        )?;
        if native_entity::require_rider_data_transaction().is_ok() {
            moddedmc_api::services::ship_operator::publish_supply(
                registry,
                npc_helm::supply_status,
                npc_helm::supply,
            )?;
        }
        api.actors.on_damage(registry, damage::native_hit)?;
        api.interaction.on_use_actor(registry, shields::use_actor)?;
        visuals::register(api.items, registry)?;
        cargo::register(registry)?;
        dockyard::register(api.content, registry)?;
        wind::register(registry)?;
        rider_actions::register(registry)?;
        api.interaction.on_use_block(registry, dockyard::used)?;
        api.interaction.on_item_use(registry, item_use)?;
        api.interaction.on_use_on_block(registry, use_on_block)?;
        api.interaction.on_pre_use_ray(registry, leash::use_fence)?;
        api.content.on_tick(registry, tick_shots)?;
        Ok(())
    }

    fn menu_click(&self, player: moddedmc_api::Player<'_>, action: &str) {
        if action.starts_with("smallships:dockyard/") {
            dockyard::click(player, action);
        } else {
            cargo::click(player, action);
        }
    }

    fn command(&self, tag: u64, command: moddedmc_api::Command<'_>) -> i32 {
        wind::command(tag, &command)
    }
}

fn stack_defaults(carrier: &str, max_count: i32) -> Result<Vec<u8>, fastnbt::error::Error> {
    use fastnbt::Value;
    fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(carrier.into())),
        ("count", Value::Int(1)),
        (
            "components",
            Value::Compound(HashMap::from([(
                "minecraft:max_stack_size".into(),
                Value::Int(max_count),
            )])),
        ),
    ]))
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

// Ship.java:444-445,2293-2299: cruising in either direction plays a swim cue.
fn cruising_swim(speed: f64, in_water: bool) -> bool {
    speed.abs() > f64::from(0.085_f32) && in_water
}

fn hull_samples(ship: &Ship, p: [f64; 3]) -> Option<[[f64; 3]; 9]> {
    let pr = profile(ship.kind)?;
    let yaw = f64::from(ship.yaw).to_radians();
    Some(std::array::from_fn(|i| {
        let x = (i / 3) as f64 - 1.;
        let z = (i % 3) as f64 - 1.;
        let x = x * f64::from(pr.width) * 0.5;
        let z = z * f64::from(pr.length) * 0.5;
        [
            p[0] + x * yaw.cos() - z * yaw.sin(),
            p[1],
            p[2] + x * yaw.sin() + z * yaw.cos(),
        ]
    }))
}

// Ship.java:1855-1872: scan the waterline hull footprint plus one block.
fn lily_pad_positions(ship: &Ship, position: [f64; 3]) -> Vec<Pos> {
    let Some(samples) = hull_samples(ship, position) else {
        return Vec::new();
    };
    let bounds = |axis: usize| {
        let min = samples
            .iter()
            .map(|p| p[axis])
            .fold(f64::INFINITY, f64::min);
        let max = samples
            .iter()
            .map(|p| p[axis])
            .fold(f64::NEG_INFINITY, f64::max);
        (min - 1.).floor() as i32..=(max + 1.).floor() as i32
    };
    let y = position[1].floor() as i32;
    let mut cells = Vec::new();
    for x in bounds(0) {
        for z in bounds(2) {
            // The actor is placed just below the surface; lily pads occupy
            // the block above water.
            for y in y..=y.saturating_add(1) {
                cells.push(Pos { x, y, z });
            }
        }
    }
    cells
}

// IceBreakable.java:15-21; DrakkarEntity.java:20.
fn breaks_ice(kind: usize, state: u32, ice: &[Option<u32>; 5]) -> bool {
    kind == 4 && ice.contains(&Some(state))
}

fn clear_breakthrough(
    api: &Interfaces,
    world: World<'_>,
    actor: Entity<'_>,
    ship: &Ship,
    position: [f64; 3],
) {
    if !world.game_time().is_some_and(|tick| tick % 2 == 0) {
        return;
    }
    let Some(lily_pad) = api.content.state("minecraft:lily_pad") else {
        return;
    };
    let ice = if ship.kind == 4 {
        [
            "minecraft:ice",
            "minecraft:frosted_ice[age=0]",
            "minecraft:frosted_ice[age=1]",
            "minecraft:frosted_ice[age=2]",
            "minecraft:frosted_ice[age=3]",
        ]
        .map(|selector| api.content.state(selector))
    } else {
        [None; 5]
    };
    let water = if ship.kind == 4 {
        api.content.state("minecraft:water[level=0]")
    } else {
        None
    };
    let cells = lily_pad_positions(ship, position);
    let mut states = vec![0; cells.len()];
    if !world.read(&cells, &mut states) {
        return;
    }
    let mut broke_ice = false;
    for (pos, state) in cells.into_iter().zip(states) {
        if state == lily_pad {
            let _ = world.break_block_as_entity(actor, pos, state, true);
        } else if let Some(water) = water
            && breaks_ice(ship.kind, state, &ice)
            && world.compare_transition(
                BlockUpdate {
                    position: pos,
                    state: water,
                    flags: UPDATE_ALL,
                },
                state,
                None,
            )
        {
            broke_ice = true;
        }
    }
    if broke_ice {
        api.effects.play_sound(
            world,
            position,
            "minecraft:block.glass.break",
            SOUND_BLOCKS,
            1.,
            rand::random_range(0.9..1.1),
        );
    }
}

fn clear_hull(world: World<'_>, ship: &Ship, p: [f64; 3]) -> bool {
    placement::clear(world, ship, p) == Some(true)
}

// Ship.java:913-926 resolves the turn before calculating translation.
// Settle at the last unobstructed fraction of a proposed turn.
fn resolve_turn(
    ship: &mut Ship,
    old_yaw: f32,
    motion: [f64; 3],
    mut clear: impl FnMut(&Ship) -> Option<bool>,
) -> [f64; 3] {
    let wanted = ship.yaw;
    if wanted == old_yaw {
        return motion;
    }
    let wanted_clear = clear(ship);
    if wanted_clear == Some(true) {
        return motion;
    }
    ship.yaw = old_yaw;
    // The released turn gate lets a hull already embedded in a blocker turn out.
    let initial_clear = clear(ship);
    if wanted_clear == Some(false) && initial_clear == Some(false) {
        ship.yaw = wanted;
        return motion;
    }
    let delta = (wanted - old_yaw + 180.).rem_euclid(360.) - 180.;
    let mut low = 0.;
    let mut high = 1.;
    for _ in 0..4 {
        if wanted_clear.is_none() || initial_clear.is_none() {
            break;
        }
        let middle = (low + high) * 0.5;
        ship.yaw = old_yaw + delta * middle;
        if clear(ship) == Some(true) {
            low = middle;
        } else {
            high = middle;
        }
    }
    ship.yaw = old_yaw + delta * low;
    ship.rudder = 0.;
    let yaw = f64::from(ship.yaw).to_radians();
    [-yaw.sin() * ship.speed, motion[1], yaw.cos() * ship.speed]
}

// Ship.java:250-254,2190-2203: a quay scrape is not an impact
// if at least one quarter of the intended horizontal drive survives.
fn drive_obstructed(wanted: [f64; 3], allowed: [f64; 3]) -> bool {
    let length_squared = |v: [f64; 3]| v[0].powi(2) + v[2].powi(2);
    length_squared(allowed) < length_squared(wanted) * 0.0625
}

// ShipItem.java:99-104 emits ENTITY_PLACE with the player after spawning.
fn emit_launch_event(
    spawned: bool,
    position: [f64; 3],
    player: i32,
    emit: impl FnOnce(&str, [f64; 3], Option<i32>),
) {
    if spawned {
        emit("minecraft:entity_place", position, Some(player));
    }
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
    let p = point;
    if placement::placement_clear(world, &ship, p, player.id()) != Some(true) {
        return false;
    }
    let Ok(data) = serde_json::to_vec(&ship) else {
        return false;
    };
    let spawned = api.actors.spawn(
        &world,
        *actor_kind,
        &Spawn {
            uuid: rand::random::<u128>().to_be_bytes(),
            position: p,
            width: ship.physical_carrier_width() as f32,
            height: boat_physics::HEIGHT as f32,
            physics: false,
            data: &data,
        },
    );
    emit_launch_event(spawned, p, player.id(), |event, position, source| {
        api.effects.emit_game_event(world, event, position, source);
    });
    if spawned {
        api.effects.play_sound(
            world,
            p,
            "minecraft:entity.boat.paddle_water",
            SOUND_BLOCKS,
            1.,
            0.8,
        );
    }
    spawned
}

fn use_on_block(ctx: &mut UseOnBlock<'_>) -> UseResult {
    if ctx.item == ground_cannon::ITEM {
        return ground_cannon::place(ctx);
    }
    if parse_item(ctx.item).is_none() {
        return UseResult::Pass;
    }
    if ctx.stack.count() > 0
        && ctx.player.is_some_and(|player| {
            placement::aimed(ctx.world, player)
                .is_some_and(|p| launch(ctx.world, player, ctx.item, p))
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
    if !kit && Ammo::from_item(ctx.item).is_none() {
        return ItemUseResult::Pass;
    }
    if ctx.phase != ItemUsePhase::Start || ctx.stack.count() == 0 {
        return ItemUseResult::Handled;
    }
    let Some(player) = ctx.player else {
        return ItemUseResult::Handled;
    };
    let used = if kit {
        u32::from(
            placement::aimed(ctx.world, player)
                .is_some_and(|point| launch(ctx.world, player, ctx.item, point)),
        )
    } else {
        cannon_use(ctx, player)
    };
    if used > 0 && !ctx.creative {
        ctx.stack.shrink(used);
    }
    ItemUseResult::Handled
}

// Ship.java:2361-2363,2503-2513: creative discard bypasses destruction drops.
fn should_drop_cargo(
    phase: Phase,
    discard_without_drops: bool,
    entity_drops: impl FnOnce() -> Option<bool>,
) -> bool {
    matches!(phase, Phase::Removed) && !discard_without_drops && entity_drops() == Some(true)
}

fn actor_event(event: Event<'_>) -> bool {
    let Some(api) = API.get() else { return false };
    let actor = event.actor;
    let id = actor.entity.id();
    if event.phase == Phase::Loaded
        && let Some(result) = ground_cannon::loaded(api, &event)
    {
        return result;
    }
    if ground_cannon::known(id) {
        return ground_cannon::event(api, event);
    }
    if matches!(event.phase, Phase::Removed | Phase::Unloaded) {
        let live = LIVE.lock().unwrap().remove(&id);
        if matches!(event.phase, Phase::Removed)
            && !live.as_ref().is_some_and(|live| live.discard_without_drops)
        {
            let _ = dockyard::target_removed(event.world, actor.entity, actor.uuid);
        }
        if let Some(mut live) = live {
            if should_drop_cargo(event.phase, live.discard_without_drops, || {
                api.mobs
                    .boolean_gamerule(event.world, "minecraft:entity_drops")
            }) {
                cargo::drop_contents(event.world, actor.entity, live.kind);
            }
            for display in live.displays.into_iter().flatten() {
                api.displays.remove(event.world, display);
            }
            live.rig.remove(event.world);
            live.banner.remove(api.item_displays, event.world);
            live.sail_banner.remove(api.item_displays, event.world);
            live.shield_visuals.remove(api, event.world);
        }
        return true;
    }
    // Opening a managed inventory can acquire the host menu lock. Do so
    // outside the ship action lock used for movement and helm changes.
    if matches!(event.phase, Phase::Used) {
        if dockyard::working(event.world, actor.entity) {
            return false;
        }
        if let Some(player) = event.player.as_ref() {
            let live = LIVE
                .lock()
                .unwrap()
                .get(&id)
                .map(|live| (live.kind, live.wreck));
            if let Some((kind, wreck)) = live {
                let wants_hold = player
                    .with_entity_context(|_, rider| {
                        !wreck.afloat()
                            || api
                                .mobs
                                .player_input(rider)
                                .is_some_and(|i| i & PLAYER_INPUT_SNEAK != 0)
                            || (rider.vehicle() != Some(id)
                                && profile(kind).is_some_and(|pr| {
                                    cannons(actor.entity).is_some_and(|mut data| {
                                        data.normalize(pr.cannons)
                                            && api.mobs.passengers(actor.entity).len()
                                                >= seats::usable(kind, seats::gun_mask(&data))
                                    })
                                }))
                    })
                    .unwrap_or(false);
                if wants_hold {
                    return cargo::choose(player, event.world, actor.entity, actor.uuid, kind);
                }
            }
        }
    }
    // A boarding request and a world tick can both change the saved helm and sail.
    let _guard = SHIP_ACTION_LOCK.lock().unwrap();
    if matches!(event.phase, Phase::Tick) {
        damage::finish_hand_repair(api, event.world, actor.entity, actor.uuid);
        shields::finish_mount(api, event.world, actor.entity, actor.uuid);
    }
    let Some(mut ship) = actor
        .data()
        .and_then(|data| serde_json::from_slice::<Ship>(&data).ok())
        .filter(Ship::valid)
    else {
        return false;
    };
    if matches!(event.phase, Phase::Tick) && ship.removal.is_some() {
        damage::remove_hull(api, event.world, actor.entity, &ship);
        return true;
    }
    let Some(pr) = profile(ship.kind) else {
        return false;
    };
    if matches!(event.phase, Phase::Loaded | Phase::Tick) && ship.refresh_hull(&config::get()) {
        if !serde_json::to_vec(&ship).is_ok_and(|bytes| actor.set_data(&bytes)) {
            return false;
        }
        if let Some(live) = LIVE.lock().unwrap().get_mut(&id) {
            live.health = ship.health.max(0.);
            live.wreck = ship.wreck;
        }
    }
    let currents = if matches!(event.phase, Phase::Tick) {
        actor
            .entity
            .view()
            .and_then(|view| boat_physics::currents(api, event.world, &ship, view.position))
    } else {
        None
    };
    let mut helm = None;
    let mut occupied = false;
    if matches!(event.phase, Phase::Tick) {
        if let Some(currents) = currents
            && !damage::tick_fire(api, event.world, actor.entity, &mut ship, currents)
        {
            return true;
        }
        banner::return_previous(api, event.world, actor.entity, &mut ship);
        damage::dockyard_particles(api, event.world, actor.entity, &ship);
    }
    match event.phase {
        Phase::Loaded => {
            if let Some(name) = name_tag::published_name(&ship) {
                let _ = actor.entity.set_custom_name(&name);
            }
            let mut offsets = Vec::with_capacity(pr.seats);
            let mut dismounts = Vec::with_capacity(pr.seats);
            let mut policies = Vec::with_capacity(pr.seats);
            for seat_id in 0..pr.seats {
                let Some(seat) = seats::by_id(ship.kind, seat_id) else {
                    return false;
                };
                offsets.push(seat.attachment());
                dismounts.push(seat.dismount());
                policies.push(seats::policy(seat_id));
            }
            actor.entity.change(&EntityChange {
                mask: SET_YAW,
                yaw: ship.yaw,
                ..Default::default()
            });
            if !actor.configure_seats(&offsets, &dismounts)
                || !actor.set_seat_dismounts(&dismounts)
                || !actor.set_seat_policies(&policies)
            {
                return false;
            }
            if ship.restore_on_load()
                && !serde_json::to_vec(&ship).is_ok_and(|bytes| actor.set_data(&bytes))
            {
                return false;
            }
            let _ = cargo::ensure_layout(event.world, actor.entity, actor.uuid, ship.kind);
            let cargo_fills = cargo::page_fills(actor.entity, ship.kind);
            LIVE.lock().unwrap().insert(
                id,
                Live {
                    kind: ship.kind,
                    uuid: actor.uuid,
                    wood: ship.wood,
                    health: ship.health.max(0.),
                    wreck: ship.wreck,
                    sunken_ticks: 0,
                    ram_rearm_pos: None,
                    ram_impulse: [0.; 2],
                    boat_motion: boat_physics::Motion::default(),
                    discard_without_drops: false,
                    displays: [None; 4],
                    rig: visuals::LiveRig::default(),
                    banner: banner::LiveBanner::default(),
                    sail_banner: banner::LiveBanner::default(),
                    shield_visuals: shields::LiveShields::default(),
                    cargo_fills,
                    displayed_sail_color: ship.sail_color,
                    repair: None,
                    shield_mount: None,
                    cannon_aims: HashMap::new(),
                },
            );
            damage::publish_regions(api, actor.entity, &ship);
        }
        Phase::Used => {
            if !ship.wreck.afloat() || dockyard::working(event.world, actor.entity) {
                return false;
            }
            let Some(mut guns) = cannons(actor.entity) else {
                return false;
            };
            if !guns.normalize(pr.cannons) {
                return false;
            }
            let Some(player) = event.player else {
                return false;
            };
            return player
                .with_entity_context(|_, rider| {
                    let passengers = api.mobs.passengers(actor.entity);
                    if !config::get().may_board(rider.type_id()) {
                        return false;
                    }
                    let Some(uuid) = api.mobs.uuid(rider).filter(|uuid| *uuid != [0; 16]) else {
                        return false;
                    };
                    let Some((mut seats, _)) = current_seats(api, event.world, actor.entity) else {
                        return false;
                    };
                    let mounted = rider.vehicle() == Some(id);
                    if mounted != passengers.contains(&rider.id())
                        || (!mounted && rider.vehicle().is_some())
                        || (!mounted
                            && !rider.body().is_some_and(|body| {
                                admit_mob(
                                    rider.type_id(),
                                    body.max[0] - body.min[0],
                                    ship.physical_carrier_width(),
                                    &config::get(),
                                )
                            }))
                        || api
                            .mobs
                            .player_input(rider)
                            .is_some_and(|i| i & PLAYER_INPUT_SNEAK != 0)
                    {
                        return false;
                    }
                    let Some(occupied) = passengers.iter().try_fold(0u64, |mask, &passenger| {
                        let seat = actor.passenger_seat(passenger)?;
                        (seat < pr.seats).then_some(mask | (1 << seat))
                    }) else {
                        return false;
                    };
                    let (Some(view), Some(rider_view)) = (actor.entity.view(), rider.view()) else {
                        return false;
                    };
                    let hit = actor.clicked_hit();
                    let relative = hit.unwrap_or_else(|| {
                        std::array::from_fn(|i| rider_view.position[i] - view.position[i])
                    });
                    let Some(target) = seats::choose(
                        ship.kind,
                        occupied,
                        seats::gun_mask(&guns),
                        relative,
                        ship.yaw,
                        true,
                        !mounted && hit.is_some(),
                    ) else {
                        return false;
                    };
                    if mounted {
                        let Some(previous) = actor.passenger_seat(rider.id()) else {
                            return false;
                        };
                        if !actor.switch_seat(rider.id(), target) {
                            return false;
                        }
                        if previous == 0 || target == 0 {
                            seats.clear_absent_driver(false);
                            if target == 0 {
                                seats.assign_driver(uuid);
                            }
                            if !save_seats(actor.entity, &seats) {
                                actor.switch_seat(rider.id(), previous);
                                return false;
                            }
                        }
                    } else {
                        if !actor.mount_seat(rider, target, true) {
                            return false;
                        }
                        if target == 0
                            && (!seats.assign_driver(uuid) || !save_seats(actor.entity, &seats))
                        {
                            rider.stop_riding();
                            return false;
                        }
                    }
                    true
                })
                .unwrap_or(false);
        }
        Phase::Tick if !ship.wreck.afloat() => {
            if !damage::tick_wreck(api, event.world, actor.entity, &mut ship) {
                return true;
            }
        }
        Phase::Tick => {
            if event.world.game_time().is_some_and(|tick| tick % 20 == 0)
                && cargo::ensure_layout(event.world, actor.entity, actor.uuid, ship.kind)
                    == Some(true)
            {
                let fills = cargo::page_fills(actor.entity, ship.kind);
                if let Some(live) = LIVE.lock().unwrap().get_mut(&id) {
                    live.cargo_fills = fills;
                }
            }
            water_mobs::tick(api, event.world, actor.entity);
            let old_sail = ship.sail;
            let old_yaw = ship.yaw;
            let passengers = api.mobs.passengers(actor.entity);
            occupied = !passengers.is_empty();
            let config = config::get();
            for &passenger in &passengers {
                api.entities.with_entity(event.world, passenger, |rider| {
                    if rider.vehicle() != Some(id) {
                        return;
                    }
                    let kind = api.mobs.kind(rider).unwrap_or(rider.type_id());
                    if !config.may_board(kind)
                        || water_mobs::water_animal(kind)
                        || (actor.passenger_seat(passenger) == Some(0)
                            && !config.can_drive(rider.as_player().is_some(), kind))
                    {
                        rider.stop_riding();
                    }
                });
            }
            let driver =
                current_seats(api, event.world, actor.entity).and_then(|(_, driver)| driver);
            if !dockyard::working(event.world, actor.entity) {
                auto_board(api, event.world, actor, &ship, driver);
            }
            let driver =
                current_seats(api, event.world, actor.entity).and_then(|(_, driver)| driver);
            helm = driver;
            let locked = dockyard::working(event.world, actor.entity);
            let sail = npc_helm::take(event.world, actor, driver);
            let input = driver.filter(|_| !locked).and_then(|rider| {
                api.entities.with_entity(event.world, rider, |p| {
                    // An NPC's submitted frame expires after one tick.
                    // A seated helmsman with no keys still has the helm.
                    let keys = api.controls.input(actor.entity, p).unwrap_or_default();
                    if keys & moddedmc_api::abi::PLAYER_INPUT_JUMP != 0
                        && p.as_player().is_none()
                        && let Some(look) = p.view()
                    {
                        let _ = cannon_controls::npc_fire(
                            api,
                            event.world,
                            actor.entity,
                            p,
                            ship.kind,
                            actor.uuid,
                            [look.yaw, look.pitch],
                        );
                    }
                    keys
                })
            });
            let mut cargo_fill = 0.;
            if let Some(live) = LIVE.lock().unwrap().get(&id) {
                cargo_fill = cargo::fill_fraction(&live.cargo_fills);
            }
            let installed = cannons(actor.entity)
                .and_then(|mut data| data.normalize(pr.cannons).then_some(data))
                .map_or(0, |data| {
                    eject_blocked(
                        api,
                        event.world,
                        actor.entity,
                        ship.kind,
                        seats::gun_mask(&data),
                        &passengers,
                    );
                    if !locked
                        && data.installed != 0
                        && event.world.game_time().is_some_and(|time| time % 4 == 0)
                    {
                        cannon_controls::offer_aim(
                            api,
                            event.world,
                            actor.entity,
                            ship.kind,
                            &data,
                            driver,
                            &passengers,
                        );
                    }
                    data.installed
                });
            let view = actor.entity.view();
            let water_color = view.as_ref().and_then(|view| {
                event.world.biome_water_color(Pos {
                    x: view.position[0] as i32,
                    y: view.position[1] as i32,
                    z: view.position[2] as i32,
                })
            });
            let (leashed, pull) = leash::tick(api, event.world, actor.entity);
            let previous_motion = LIVE.lock().unwrap().get(&id).map(|live| live.boat_motion);
            let boat_step = previous_motion.zip(view.as_ref()).zip(currents).and_then(
                |((motion, view), currents)| {
                    motion.step(api, event.world, &ship, view.position, currents)
                },
            );
            let wet = boat_step.is_some_and(|step| step.wet);
            let inertial = boat_step.map_or([0.; 3], |step| step.motion);
            let wind_update = event.world.game_time().filter(|tick| {
                config.wind_enable && ship.wreck.afloat() && tick % 30 == 0 && driver.is_some()
            });
            let sailing = !leashed && !locked && wet;
            let wind = if sailing || !passengers.is_empty() || wind_update.is_some() {
                wind::current(event.world)
            } else {
                wind::Wind::CALM
            };
            let (motion, intermediate_sail) = if !sailing {
                // The release only applies propulsion and rudder input in water,
                // with neither a tow nor a dockyard lock.
                ship.suspend_propulsion(driver.is_some());
                let motion = if leashed {
                    std::array::from_fn(|axis| inertial[axis] + pull[axis])
                } else {
                    inertial
                };
                (motion, None)
            } else {
                if let Some(setting) = sail {
                    ship.sail = setting;
                }
                let step = ship.advance_with_cargo(
                    input,
                    installed,
                    cargo_fill,
                    wind,
                    water_color,
                    &config::get(),
                );
                let mut motion = step.motion;
                motion[1] = inertial[1];
                (motion, step.intermediate_sail)
            };
            let mut hull_motion = [0.; 3];
            if let Some(view) = view {
                clear_breakthrough(api, event.world, actor.entity, &ship, view.position);
                let impulse = damage::take_ram_impulse(id);
                let vessels = placement::nearby_vessels(event.world, view.position, motion, id);
                let reach = motion[0].hypot(motion[2]) + impulse[0].hypot(impulse[1]);
                let terrain = if reach != 0. || ship.yaw != view.yaw {
                    placement::horizontal_shapes(
                        event.world,
                        actor.entity,
                        &ship,
                        view.yaw,
                        view.position,
                        reach,
                    )
                } else {
                    Some(Vec::new())
                };
                let mut motion = if leashed {
                    motion
                } else {
                    resolve_turn(&mut ship, view.yaw, motion, |candidate| {
                        terrain.as_ref().map(|shapes| {
                            !placement::overlaps_parts(candidate, view.position, shapes, &vessels)
                        })
                    })
                };
                let drive_motion = motion;
                motion[0] += impulse[0];
                motion[2] += impulse[1];
                // ShipPartEntity.findRammedShip projects only horizontal travel.
                let [x, y, z] = view.position;
                let next = [x + motion[0], y, z + motion[2]];
                if !leashed
                    && let Some(target) = vessels
                        .iter()
                        .find(|v| v.uuid.is_some() && placement::touches(&ship, next, v))
                {
                    damage::ram_ship(
                        api,
                        event.world,
                        actor.entity,
                        &mut ship,
                        view.position,
                        impulse,
                        target,
                    );
                }
                let sweep = |delta, vessels: &[placement::Vessel]| {
                    terrain.as_ref().map(|shapes| {
                        placement::horizontal(&ship, view.position, delta, shapes, vessels)
                    })
                };
                let swept = sweep(motion, &vessels);
                let mut allowed = swept.unwrap_or([0.; 3]);
                // Test propulsion separately from the external ram impulse,
                // which can either mask or cause a clipped translation.
                let drive_swept = if leashed || ship.speed == 0. {
                    None
                } else if impulse == [0.; 2] {
                    swept
                } else {
                    sweep(drive_motion, &vessels)
                };
                let at: [f64; 3] = std::array::from_fn(|i| view.position[i] + allowed[i]);
                let entry = boat_step.map_or(0., |step| step.entry);
                let entry = if entry != 0.
                    && clear_hull(event.world, &ship, [at[0], at[1] + entry, at[2]])
                {
                    entry
                } else {
                    0.
                };
                let [x, y, z] = view.position;
                allowed[1] = motion[1];
                allowed = placement::carrier_motion(
                    event.world,
                    actor.entity,
                    &ship,
                    [x, y + entry, z],
                    allowed,
                )
                .unwrap_or([0.; 3]);
                allowed[1] += entry;
                let blocked =
                    (allowed[0] - motion[0]).abs() > 1e-5 || (allowed[2] - motion[2]).abs() > 1e-5;
                motion[1] += entry;
                if swept.is_some() || (!leashed && ship.yaw != view.yaw) {
                    actor.entity.change(&EntityChange {
                        mask: SET_YAW,
                        yaw: ship.yaw,
                        ..Default::default()
                    });
                }
                if allowed != [0.; 3] {
                    actor.entity.move_by(allowed);
                    if let Some(after) = actor.entity.view() {
                        hull_motion =
                            std::array::from_fn(|axis| after.position[axis] - view.position[axis]);
                    }
                }
                if let Some(live) = LIVE.lock().unwrap().get_mut(&id) {
                    live.boat_motion = boat_step
                        .map_or_else(boat_physics::Motion::default, |step| {
                            step.finish(motion, hull_motion, entry)
                        });
                }
                if blocked && leashed {
                    ship.yaw = view.yaw;
                    ship.speed = 0.;
                    ship.rudder = 0.;
                } else if !leashed && ship.speed != 0. {
                    match drive_swept {
                        Some(clipped) if drive_obstructed(drive_motion, clipped) => {
                            let impact_speed = ship.speed;
                            let terrain_impact = sweep(drive_motion, &[])
                                .is_some_and(|clipped| drive_obstructed(drive_motion, clipped));
                            if ship.stop_against_obstacle() && terrain_impact {
                                damage::grounding_hit(
                                    api,
                                    event.world,
                                    actor.entity,
                                    &mut ship,
                                    impact_speed,
                                    view.position,
                                );
                            }
                        }
                        None => {
                            // Missing collision data cannot establish an impact.
                            ship.speed = 0.;
                            ship.rudder = 0.;
                        }
                        _ => {}
                    }
                }
            }
            if let Ok(bytes) = serde_json::to_vec(&ship)
                && actor.set_data(&bytes)
            {
                if let Some(stage) = intermediate_sail {
                    audio::sail(api.effects, event.world, actor.entity, stage);
                }
                if intermediate_sail.unwrap_or(old_sail) != ship.sail {
                    audio::sail(api.effects, event.world, actor.entity, ship.sail);
                }
            }
            if old_yaw != ship.yaw {
                damage::publish_regions(api, actor.entity, &ship);
            }
            if wind.strength >= 0.15 && ship.wreck.afloat() {
                for passenger in passengers {
                    api.entities.with_entity(event.world, passenger, |rider| {
                        if rider.vehicle() == Some(id)
                            && rider.as_player().is_some()
                            && let Some(view) = rider.view()
                        {
                            wind.show(api.effects, rider, view.position);
                        }
                    });
                }
            }
            if let Some((tick, driver)) = wind_update.zip(driver) {
                api.entities.with_entity(event.world, driver, |rider| {
                    if let Some(player) = rider.as_player()
                        && rider.vehicle() == Some(id)
                        && !api.mobs.uuid(rider).is_some_and(|uuid| {
                            LIVE.lock().unwrap().get(&id).is_some_and(|live| {
                                live.cannon_aims
                                    .get(&uuid)
                                    .is_some_and(|aim| aim.active(tick))
                            })
                        })
                    {
                        let text = wind.helm_message(ship.yaw);
                        if !cannon_controls::PRESENTATION
                            .get()
                            .is_some_and(|presentation| {
                                presentation.set_mount_hint(&player, id, 34, &text)
                            })
                        {
                            player.action_bar(&text);
                        }
                    }
                });
            }
            if ship.wreck.afloat() {
                damage::cruising_collision(
                    api,
                    event.world,
                    actor.entity,
                    &ship,
                    driver,
                    hull_motion,
                );
                discharge(api, event.world, actor.entity, &ship);
            }
        }
        _ => {}
    }
    if let Some(view) = actor.entity.view() {
        if matches!(event.phase, Phase::Tick) {
            // Both effects observe the same post-movement water contact.
            // Idle and wrecked hulls need neither another volume query nor
            // a second identical query for the wake.
            let wet = ship.wreck.afloat()
                && ship.speed.abs() > 0.085
                && placement::in_water(event.world, &ship, view.position) == Some(true);
            if cruising_swim(ship.speed, wet) {
                api.effects.play_sound(
                    event.world,
                    view.position,
                    "minecraft:entity.generic.swim",
                    SOUND_NEUTRAL,
                    0.05,
                    rand::random_range(0.8..1.2),
                );
            }
            wake_particles(
                &ship,
                view.position,
                || wet,
                || rand::random_range(0.0..0.7),
                |particle, position| {
                    api.effects
                        .particles(event.world, particle, position, [0.; 3], 0., 2);
                },
            );
        }
        let mut live = LIVE.lock().unwrap();
        if let Some(live) = live.get_mut(&id) {
            let mount = visuals::Mount {
                id,
                uuid: actor.uuid,
                helm,
            };
            let rig = live
                .rig
                .draw(event.world, mount, &ship, view.position, &live.cargo_fills);
            let release = rig && visuals::release_cloth();
            live.banner.draw(
                api.item_displays,
                event.world,
                &ship,
                view.position,
                release,
            );
            live.sail_banner.draw_sail(
                api.item_displays,
                event.world,
                &ship,
                view.position,
                release,
            );
            live.shield_visuals
                .draw(api, event.world, actor.entity, &ship, view.position);
            if rig {
                for display in live.displays.iter_mut().filter_map(Option::take) {
                    api.displays.remove(event.world, display);
                }
            } else {
                live.rig
                    .fallback_camera(event.world, occupied.then_some(mount), view.position);
                draw(api, event.world, &ship, view.position, live);
            }
        }
    }
    true
}

// Ship.java:444-445,2293-2299: cruising in either direction emits a wake in water.
// CogEntity.java:139-168, DhowEntity.java:134-163, CaravelEntity.java:130-159
// share the narrow bow and wider stern. BriggEntity.java:111-138,
// GalleyEntity.java:106-133, DrakkarEntity.java:120-147 and
// GalleonEntity.java:147-174 share the longer layout.
fn wake_particles(
    ship: &Ship,
    position: [f64; 3],
    in_water: impl FnOnce() -> bool,
    mut jitter: impl FnMut() -> f64,
    mut emit: impl FnMut(&'static str, [f64; 3]),
) {
    if !ship.wreck.afloat() || ship.speed.abs() <= 0.085 || !in_water() {
        return;
    }
    let (bow, stern, bow_width, stern_width, dolphin_spread) = match ship.kind {
        0 | 3 | 5 => (2.5, -1.3, 0.8, 1.6, 1.1),
        1 | 2 | 4 | 6 => (4., -2.3, 1.2, 1.2, 5.1),
        _ => return,
    };
    let bow = bow - jitter();
    let stern = stern - jitter();
    let (sin, cos) = f64::from(ship.yaw).to_radians().sin_cos();
    for (particle, along, width, height, spread) in [
        ("minecraft:dolphin", bow, bow_width, 0.5, dolphin_spread),
        ("minecraft:splash", bow, bow_width, 0.8, 1.1),
        ("minecraft:splash", stern, stern_width, 0.8, 1.1),
        ("minecraft:bubble", stern, stern_width, 0.8, 1.1),
    ] {
        for sign in [-1., 1.] {
            for z_scale in [1., spread] {
                emit(
                    particle,
                    [
                        position[0] + sin * along + sign * cos * width,
                        position[1] + height,
                        position[2] - cos * along + sign * sin * width * z_scale,
                    ],
                );
            }
        }
    }
}

// BoatMixin.java:56-75. Non-player living entities can automatically board
// when the ship has no controlling player. Use the same stable seat policy
// as explicit interaction and leave an unresolvable helm unchanged.
fn auto_board(
    api: &Interfaces,
    world: World<'_>,
    actor: native_entity::Actor<'_>,
    ship: &Ship,
    driver: Option<i32>,
) {
    if let Some(id) = driver
        && api
            .entities
            .with_entity(world, id, |rider| rider.as_player().is_some())
            != Some(false)
    {
        return;
    }
    let passengers = api.mobs.passengers(actor.entity);
    let Some((mut saved, _)) = current_seats(api, world, actor.entity) else {
        return;
    };
    let Some(pr) = profile(ship.kind) else { return };
    let Some(guns) =
        cannons(actor.entity).and_then(|mut data| data.normalize(pr.cannons).then_some(data))
    else {
        return;
    };
    let mask = seats::gun_mask(&guns);
    let Some(mut occupied) = passengers.iter().try_fold(0u64, |mask, &id| {
        let seat = actor.passenger_seat(id)?;
        (seat < pr.seats).then_some(mask | (1 << seat))
    }) else {
        return;
    };
    if passengers.len() >= seats::usable(ship.kind, mask) {
        return;
    }
    let (Some(view), Some(body)) = (actor.entity.view(), actor.entity.body()) else {
        return;
    };
    let boxes = placement::boarding_boxes(
        ship,
        view.position,
        moddedmc_api::abi::CollisionBox {
            min: body.min,
            max: body.max,
        },
    );
    let min = std::array::from_fn(|i| boxes.iter().map(|b| b.min[i]).fold(f64::INFINITY, f64::min));
    let max = std::array::from_fn(|i| {
        boxes
            .iter()
            .map(|b| b.max[i])
            .fold(f64::NEG_INFINITY, f64::max)
    });
    let config = config::get();
    for id in api.entities.entities_matching(
        world,
        min,
        max,
        actor.entity.id(),
        moddedmc_api::abi::ENTITY_PUSH_IGNORED,
    ) {
        if occupied.count_ones() as usize >= seats::usable(ship.kind, mask) {
            break;
        }
        api.entities.with_entity(world, id, |rider| {
            if rider.as_player().is_some()
                || rider.vehicle().is_some()
                || rider.flags() & moddedmc_api::abi::ENTITY_ALIVE == 0
                || api.mobs.passengers(rider).contains(&actor.entity.id())
                || api.effects.teams_allow_collision(actor.entity, rider) == Some(false)
            {
                return;
            }
            let kind = api.mobs.kind(rider).unwrap_or(rider.type_id());
            let (Some(rider_view), Some(body)) = (rider.view(), rider.body()) else {
                return;
            };
            if rider_view.kind & ENTITY_LIVING == 0
                || !admit_mob(
                    kind,
                    body.max[0] - body.min[0],
                    ship.physical_carrier_width(),
                    &config,
                )
                || !placement::intersects_boarding(
                    &boxes,
                    moddedmc_api::abi::CollisionBox {
                        min: body.min,
                        max: body.max,
                    },
                )
            {
                return;
            }
            let relative = std::array::from_fn(|i| rider_view.position[i] - view.position[i]);
            let Some(target) = seats::choose(
                ship.kind,
                occupied,
                mask,
                relative,
                ship.yaw,
                config.can_drive(false, kind),
                false,
            ) else {
                return;
            };
            let Some(uuid) = api.mobs.uuid(rider) else {
                return;
            };
            if !actor.mount_seat(rider, target, false) {
                return;
            }
            if target == 0 && (!saved.assign_driver(uuid) || !save_seats(actor.entity, &saved)) {
                rider.stop_riding();
                return;
            }
            occupied |= 1 << target;
        });
    }
}

fn save_seats(entity: Entity<'_>, seats: &Seats) -> bool {
    fastnbt::to_bytes(seats).is_ok_and(|bytes| entity.set_data(SEAT_DATA, &bytes))
}

fn current_seats(
    api: &Interfaces,
    world: World<'_>,
    entity: Entity<'_>,
) -> Option<(Seats, Option<i32>)> {
    let mut seats = Seats::decode(entity.data(SEAT_DATA).as_deref())?;
    let pilot = if let Some(id) = entity.seat_occupant(0) {
        let config = config::get();
        // Keep saved ownership if the native helm occupant cannot be resolved.
        let (uuid, player, eligible) = api.entities.with_entity(world, id, |rider| {
            let uuid = api.mobs.uuid(rider)?;
            let player = rider.as_player().is_some();
            let kind = api.mobs.kind(rider).unwrap_or(rider.type_id());
            Some((
                uuid,
                player,
                rider.vehicle() == Some(entity.id())
                    && config.may_board(kind)
                    && !water_mobs::water_animal(kind)
                    && config.can_drive(player, kind),
            ))
        })??;
        eligible.then_some((id, uuid, player))
    } else {
        None
    };
    let (driver, changed) = seats.reconcile_helm(pilot);
    if changed && !save_seats(entity, &seats) {
        return None;
    }
    Some((seats, driver))
}

fn admit_mob(kind: &str, width: f64, carrier_width: f64, config: &config::Config) -> bool {
    // Ship.java:712-713 compares entity widths, not the hull's multipart span.
    width >= 0.
        && width < carrier_width
        && config.may_board(kind)
        && !water_mobs::water_animal(kind)
}

fn ship_passenger_seats(world: World<'_>, actor: Entity<'_>, rider: Entity<'_>) -> u64 {
    if ground_cannon::known(actor.id()) {
        return u64::MAX;
    }
    let Some(api) = API.get() else { return 0 };
    let Some(ship) = api
        .actors
        .data(actor)
        .and_then(|bytes| serde_json::from_slice::<Ship>(&bytes).ok())
        .filter(Ship::valid)
    else {
        return 0;
    };
    let (Some(profile), Some(view), Some(body)) = (profile(ship.kind), rider.view(), rider.body())
    else {
        return 0;
    };
    let config = config::get();
    let kind = api.mobs.kind(rider).unwrap_or(rider.type_id());
    if !ship.wreck.afloat()
        || dockyard::working(world, actor)
        || view.kind & ENTITY_LIVING == 0
        || rider.vehicle().is_some_and(|id| id != actor.id())
        || !admit_mob(
            kind,
            body.max[0] - body.min[0],
            ship.physical_carrier_width(),
            &config,
        )
    {
        return 0;
    }
    let Some(guns) =
        cannons(actor).and_then(|mut data| data.normalize(profile.cannons).then_some(data))
    else {
        return 0;
    };
    let mask = seats::gun_mask(&guns);
    let helm = config.can_drive(rider.as_player().is_some(), kind);
    (0..profile.seats)
        .filter(|&id| {
            (id != 0 || helm) && seats::by_id(ship.kind, id).is_some_and(|seat| !seat.blocked(mask))
        })
        .fold(0, |bits, id| bits | (1 << id))
}

// Cannonable.java:220-242: installing a cannon dismounts the carriage occupant.
fn eject_blocked(
    api: &Interfaces,
    world: World<'_>,
    entity: Entity<'_>,
    kind: usize,
    mask: u16,
    passengers: &[i32],
) {
    for &id in passengers {
        if api
            .actors
            .passenger_seat(entity, id)
            .and_then(|seat| seats::by_id(kind, seat))
            .is_some_and(|seat| seat.blocked(mask))
        {
            api.entities.with_entity(world, id, |rider| {
                if rider.vehicle() == Some(entity.id()) {
                    rider.stop_riding();
                }
            });
        }
    }
}

// ShipRenderer.java:374-383 applies the sinking pose about the ship origin.
// Rotate the block's local offset as well as its orientation.
fn display_translation([x, y, z, w]: [f32; 4], [a, b, c]: [f32; 3]) -> [f32; 3] {
    let [u, v, t] = [
        2. * (y * c - z * b),
        2. * (z * a - x * c),
        2. * (x * b - y * a),
    ];
    [
        a + w * u + y * t - z * v,
        b + w * v + z * u - x * t,
        c + w * t + x * v - y * u,
    ]
}

fn draw(api: &Interfaces, world: World<'_>, ship: &Ship, position: [f64; 3], live: &mut Live) {
    let Some(pr) = profile(ship.kind) else { return };
    let wood = format!("minecraft:{}_planks", WOODS[ship.wood]);
    let wool = format!("minecraft:{}_wool", ship.sail_color_name());
    let rotation = visuals::rig_rotation(ship.yaw, ship.wreck);
    let parts = [
        (
            wood.as_str(),
            [-pr.width / 2., -0.3, -pr.length / 2.],
            [pr.width, 0.5, pr.length],
        ),
        (wood.as_str(), [-0.12, 0.2, -0.12], [0.24, 3., 0.24]),
        (
            wool.as_str(),
            [-1., 1.2, -0.08],
            [2., f32::from(ship.sail) * 0.45 + 0.02, 0.16],
        ),
        (
            wood.as_str(),
            [-pr.width / 2., 0.2, -pr.length / 2.],
            [pr.width, 0.3, 0.35],
        ),
    ];
    for (index, (slot, (block, offset, scale))) in live.displays.iter_mut().zip(parts).enumerate() {
        if index == 2 && damage::sail_condition(ship) == damage::SailCondition::Destroyed {
            if let Some(id) = slot.take() {
                api.displays.remove(world, id);
            }
            continue;
        }
        let Some(state) = api.content.state(block) else {
            continue;
        };
        if index == 2 && live.displayed_sail_color != ship.sail_color {
            if let Some(id) = slot.take() {
                api.displays.remove(world, id);
            }
            live.displayed_sail_color = ship.sail_color;
        }
        let translation = display_translation(rotation, offset);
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

fn cannons(entity: Entity<'_>) -> Option<CannonData> {
    match entity.data(CANNON_DATA) {
        Some(data) => fastnbt::from_bytes(&data).ok(),
        None => Some(CannonData::default()),
    }
}
struct Shot {
    dimension: &'static str,
    owner: i32,
    owner_uuid: [u8; 16],
    ship: i32,
    velocity: [f64; 3],
    age: u16,
    ammo: Ammo,
    entered_water: bool,
}

// AbstractCannonBall.java:173-177,209-215: the first water entry splashes;
// leaving and reentering water does not reset the projectile's latch.
fn first_water_entry(entered_water: &mut bool, in_water: bool) -> bool {
    if !in_water || *entered_water {
        return false;
    }
    *entered_water = true;
    true
}
fn cannon_use(ctx: &ItemUse<'_>, player: Entity<'_>) -> u32 {
    let Some(api) = API.get() else { return 0 };
    let Some(vehicle) = player.vehicle() else {
        return 0;
    };
    let _guard = SHIP_ACTION_LOCK.lock().unwrap();
    let Some((kind, uuid)) = LIVE
        .lock()
        .unwrap()
        .get(&vehicle)
        .filter(|l| l.wreck.afloat())
        .map(|l| (l.kind, l.uuid))
    else {
        return 0;
    };
    let Some(pr) = profile(kind) else {
        return 0;
    };
    api.entities
        .with_entity(ctx.world, vehicle, |entity| {
            if api.mobs.uuid(entity) != Some(uuid) {
                return 0;
            }
            if dockyard::working(ctx.world, entity) {
                return 0;
            }
            let passengers = api.mobs.passengers(entity);
            let Some((_, driver)) = current_seats(api, ctx.world, entity) else {
                return 0;
            };
            if !passengers.contains(&player.id()) {
                return 0;
            }
            let Some(mut data) = cannons(entity) else {
                return 0;
            };
            let Some(ammo) = Ammo::from_item(ctx.item) else {
                return 0;
            };
            if !data.normalize(pr.cannons) {
                return 0;
            }
            let guns = seats::gun_mask(&data);
            let station = api
                .actors
                .passenger_seat(entity, player.id())
                .and_then(|seat| seats::by_id(kind, seat))
                .and_then(|seat| seat.gunner_slot(guns));
            let is_driver = driver == Some(player.id());
            if station.is_none() && !is_driver {
                return 0;
            }
            let mut manned = 0;
            if is_driver {
                for id in passengers {
                    let Some(seat) = api
                        .actors
                        .passenger_seat(entity, id)
                        .and_then(|seat| seats::by_id(kind, seat))
                    else {
                        return 0;
                    };
                    if let Some(slot) = seat.gunner_slot(guns) {
                        match api.entities.with_entity(ctx.world, id, |rider| {
                            rider.as_player().is_some() && rider.vehicle() == Some(vehicle)
                        }) {
                            Some(true) => manned |= 1 << slot,
                            Some(false) => (),
                            None => return 0,
                        }
                    }
                }
            }
            let Some(now) = ctx.world.game_time() else {
                return 0;
            };
            let (Some(view), Some(hull), Some(owner_uuid)) =
                (player.view(), entity.view(), api.mobs.uuid(player))
            else {
                return 0;
            };
            if owner_uuid == [0; 16]
                || now < 0
                || now.checked_add(19).is_none()
                || !view.yaw.is_finite()
                || !view.pitch.is_finite()
                || !hull.yaw.is_finite()
            {
                return 0;
            }
            let (right, yaw_offset, pitch) = broadside(
                f64::from(hull.yaw),
                f64::from(view.yaw),
                f64::from(view.pitch),
            );
            let (yaw_offset, pitch) = station.map_or((yaw_offset, pitch), |slot| {
                ammo::station_aim(
                    f64::from(hull.yaw),
                    f64::from(view.yaw),
                    f64::from(view.pitch),
                    slot % 2 == 0,
                )
            });
            let slots = ammo::firing_slots(right, manned, station, is_driver);
            let owner = std::array::from_fn(|i| {
                i32::from_be_bytes(owner_uuid[i * 4..i * 4 + 4].try_into().unwrap())
            });
            let available = if ctx.creative {
                u32::MAX
            } else {
                ctx.stack.count()
            };
            let used = data.ignite(pr.cannons, slots, now, ammo, available, |ammo| Charge {
                ammo: ammo.code(),
                owner,
                due: now.saturating_add(rand::random_range(10..20)),
                yaw_offset,
                pitch,
                fine_grain: false,
                use_mount_aim: false,
            });
            if used > 0
                && fastnbt::to_bytes(&data).is_ok_and(|bytes| entity.set_data(CANNON_DATA, &bytes))
            {
                for _ in 0..used {
                    api.effects.play_sound(
                        ctx.world,
                        hull.position,
                        "minecraft:entity.tnt.primed",
                        SOUND_NEUTRAL,
                        1.,
                        1.5,
                    );
                }
                used
            } else {
                0
            }
        })
        .unwrap_or(0)
}

/// The saved charge is removed only after every projectile has spawned and
/// the reload deadline is saved. Unavailable shooters and failed spawns
/// leave the committed charge in the barrel, without a second inventory debit.
fn discharge(api: &Interfaces, world: World<'_>, entity: Entity<'_>, ship: &Ship) {
    let (Some(now), Some(view), Some(pr)) = (world.game_time(), entity.view(), profile(ship.kind))
    else {
        return;
    };
    let Some(mut data) = cannons(entity) else {
        return;
    };
    if !data.normalize(pr.cannons) {
        return;
    }
    for slot in 0..data.guns.len() {
        if data.guns[slot].charge.is_none()
            && data.guns[slot].next_fire > 0
            && now.checked_add(3) == Some(data.guns[slot].next_fire)
        {
            api.effects.play_sound(
                world,
                view.position,
                "minecraft:item.armor.equip_netherite",
                SOUND_NEUTRAL,
                2.,
                1.,
            );
        }
        let Some(charge) = data.guns[slot]
            .charge
            .clone()
            .filter(|c| now >= c.due && c.valid(data.guns[slot].next_fire))
        else {
            continue;
        };
        let Some(ammo) = Ammo::from_code(charge.ammo) else {
            continue;
        };
        let owner_uuid = charge.owner_uuid();
        let Some(owner) = api.mobs.by_uuid(world, &owner_uuid) else {
            continue;
        };
        if api.entities.with_entity(world, owner, |rider| {
            rider
                .view()
                .is_some_and(|view| view.kind & ENTITY_LIVING != 0)
                && api.mobs.uuid(rider) == Some(owner_uuid)
        }) != Some(true)
            || !view.yaw.is_finite()
            || !view.position.iter().all(|v| v.is_finite())
            || now.checked_add(75).is_none()
        {
            continue;
        }
        let Some(mount) = data.guns[slot].slot else {
            continue;
        };
        // shortcut: stock look stands in for synchronized per-gun aim until
        // companion cannon aim controls exist.
        let live_look = api
            .entities
            .with_entity(world, owner, |rider| {
                if rider.as_player().is_none()
                    || rider.vehicle() != Some(entity.id())
                    || api.mobs.uuid(rider) != Some(owner_uuid)
                {
                    return None;
                }
                let seat = api.actors.passenger_seat(entity, owner)?;
                let helm = seat == 0
                    && Seats::decode(entity.data(SEAT_DATA).as_deref())
                        .is_some_and(|seats| seats.is_driver(owner_uuid));
                let gunner = seats::by_id(ship.kind, seat)
                    .and_then(|seat| seat.gunner_slot(seats::gun_mask(&data)))
                    == Some(mount);
                if !helm && !gunner {
                    return None;
                }
                let look = rider.view()?;
                Some((f64::from(look.yaw), f64::from(look.pitch)))
            })
            .flatten();
        let (yaw_offset, pitch) = if charge.use_mount_aim {
            data.aim(
                mount,
                cannon_controls::mount_manned(api, entity, ship.kind, &data, mount),
            )
        } else {
            charge.discharge_aim(f64::from(view.yaw), mount, live_look)
        };
        let Some((pos, direction)) = ship::muzzle(
            ship.kind,
            usize::from(mount),
            view.position,
            f64::from(view.yaw),
            yaw_offset,
            pitch,
        ) else {
            continue;
        };
        let old_deadline = data.guns[slot].next_fire;
        let complete = launch_round(
            api,
            world,
            entity,
            owner,
            owner_uuid,
            ammo,
            charge.fine_grain,
            pos,
            direction,
            || {
                data.guns[slot].charge = None;
                data.guns[slot].next_fire = now.saturating_add(75);
                fastnbt::to_bytes(&data).is_ok_and(|bytes| entity.set_data(CANNON_DATA, &bytes))
            },
        );
        if !complete {
            data.guns[slot].charge = Some(charge);
            data.guns[slot].next_fire = old_deadline;
            continue;
        }
        api.effects.play_sound(
            world,
            view.position,
            audio::cannon_sound(),
            SOUND_NEUTRAL,
            10.,
            1.,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn launch_round(
    api: &Interfaces,
    world: World<'_>,
    actor: Entity<'_>,
    owner: i32,
    owner_uuid: [u8; 16],
    ammo: Ammo,
    fine_grain: bool,
    position: [f64; 3],
    direction: [f64; 3],
    publish: impl FnOnce() -> bool,
) -> bool {
    let Some(dimension) = world.dimension_id() else {
        return false;
    };
    if api
        .entities
        .with_entity(world, owner, |rider| api.mobs.uuid(rider))
        != Some(Some(owner_uuid))
    {
        return false;
    }
    let velocities = ammo.velocities(direction, fine_grain, &mut rand::rng());
    let count = velocities.len();
    let mut shots = SHOTS.lock().unwrap();
    if shots.len() + count > 256 {
        return false;
    }
    let mut spawned = Vec::with_capacity(velocities.len());
    for velocity in velocities {
        let Some(id) = api.mobs.spawn_controlled_projectile(
            world,
            "minecraft:snowball",
            owner,
            position,
            velocity,
        ) else {
            break;
        };
        spawned.push((id, velocity));
    }
    if spawned.len() != count || !publish() {
        for (id, _) in spawned {
            api.entities.with_entity(world, id, |p| p.discard());
        }
        return false;
    }
    for (id, velocity) in spawned {
        shots.insert(
            id,
            Shot {
                dimension,
                owner,
                owner_uuid,
                ship: actor.id(),
                velocity,
                age: 0,
                ammo,
                entered_water: false,
            },
        );
    }
    true
}

fn tick_shots(world: World<'_>, time: u64, events: &[ContentEvent]) {
    dockyard::tick(world, time, events);
    wind::tick(world);
    let (Some(api), Some(dimension)) = (API.get(), world.dimension_id()) else {
        return;
    };
    // Vanilla boat acceleration is simulated by the driving companion.
    if time.is_multiple_of(8) && api.effects.require_boat_acceleration().is_ok() {
        let config = config::get();
        if config.vanilla_boat_slowdown_enable && config.vanilla_boat_speed_factor < 1.0 {
            for id in api.entities.players(world) {
                api.entities.with_entity(world, id, |player| {
                    api.effects
                        .boat_acceleration(player, config.vanilla_boat_speed_factor as f32);
                });
            }
        }
    }
    // Actor ticks acquire the ship lock before publishing new shots. Do not
    // hold the shot map lock while damage acquires the ship lock.
    let shots: Vec<_> = SHOTS
        .lock()
        .unwrap()
        .extract_if(|_, shot| shot.dimension == dimension)
        .collect();
    for (id, mut shot) in shots {
        let keep = api
            .entities
            .with_entity(world, id, |projectile| {
                // The release explodes at the projectile's position before
                // movement, and checks its current immersion before impact.
                let before = projectile.view();
                let result = api.mobs.step_controlled_projectile_contact(
                    projectile,
                    shot.velocity,
                    true,
                    |e| {
                        e.id() != shot.owner
                            && e.id() != shot.ship
                            && e.vehicle() != Some(shot.ship)
                            && (e.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0)
                                || LIVE
                                    .lock()
                                    .unwrap()
                                    .get(&e.id())
                                    .is_some_and(|l| api.mobs.uuid(e) == Some(l.uuid)))
                    },
                );
                if let Some(ProjectileContact::Miss(position)) = result {
                    cannon_shoot_particles(
                        shot.age,
                        position,
                        |particle, at, spread, speed, count| {
                            api.effects
                                .particles(world, particle, at, spread, speed, count);
                        },
                    );
                    if let Some(before) = &before {
                        cannon_tail_particles(
                            shot.age,
                            before.position,
                            position,
                            |particle, at, spread, speed, count| {
                                api.effects
                                    .particles(world, particle, at, spread, speed, count);
                            },
                        );
                    }
                    shot.age = shot.age.saturating_add(1);
                    let in_water = water(world, position);
                    cannon_water_particles(
                        position,
                        in_water,
                        || water(world, [position[0], position[1] + 0.25, position[2]]),
                        |particle, at, spread, speed, count| {
                            api.effects
                                .particles(world, particle, at, spread, speed, count);
                        },
                    );
                    if first_water_entry(&mut shot.entered_water, in_water) {
                        api.effects.play_sound(
                            world,
                            position,
                            "minecraft:entity.generic.splash",
                            moddedmc_api::abi::SOUND_BLOCKS,
                            3.3,
                            rand::random_range(0.8..1.2),
                        );
                    }
                    // Past the old lifetime limit, keep dry rounds only
                    // while their position still has a loaded collision cell.
                    if !shot.ammo.expired(shot.age, in_water)
                        && (shot.age < 202 || world.collision_shape(block_pos(position)).is_some())
                    {
                        shot.velocity = next_velocity(shot.velocity, in_water);
                        return true;
                    }
                }
                if let Some(contact) = result {
                    cannon_impact_particles(contact, |particle, position, spread, speed, count| {
                        api.effects
                            .particles(world, particle, position, spread, speed, count);
                    });
                }
                if let Some(ProjectileContact::Block { .. }) = result
                    && let Some(before) = before
                    && let Some(power) = shot.ammo.block_blast_power(
                        config::get().ship_general_cannon_destruction,
                        water(world, before.position),
                    )
                {
                    api.entities.with_entity(world, shot.owner, |owner| {
                        if api.mobs.uuid(owner) == Some(shot.owner_uuid) {
                            api.effects.mob_explosion(
                                world,
                                before.position,
                                power,
                                false,
                                Some(owner.id()),
                            );
                        }
                    });
                }
                if let Some(ProjectileContact::Entity {
                    target,
                    region,
                    position,
                    ..
                }) = result
                {
                    api.effects.emit_game_event(
                        world,
                        "minecraft:projectile_land",
                        position,
                        Some(projectile.id()),
                    );
                    api.entities.with_entity(world, shot.owner, |owner| {
                        if api.mobs.uuid(owner) != Some(shot.owner_uuid) {
                            return;
                        }
                        api.entities.with_entity(world, target, |target| {
                            if target.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0) {
                                if !living_hit_allowed(
                                    api.effects
                                        .teams_allow_damage(world, owner.id(), target.id()),
                                    target.as_player().is_some(),
                                    || api.effects.can_harm_player(world, owner.id(), target.id()),
                                ) {
                                    return;
                                }
                                // AbstractCannonBall.java:297-307: admitted
                                // living impacts play the explosion sound.
                                api.effects.play_sound(
                                    world,
                                    [position[0], position[1] + 4., position[2]],
                                    "minecraft:entity.generic.explode",
                                    SOUND_NEUTRAL,
                                    3.3,
                                    rand::random_range(0.8..1.2),
                                );
                                api.mobs.hurt_from(
                                    target,
                                    projectile,
                                    owner,
                                    "minecraft:thrown",
                                    shot.ammo.damage(),
                                );
                            } else {
                                damage::cannon_hit(
                                    api, world, target, owner, shot.ammo, region, position,
                                );
                            }
                        });
                    });
                }
                projectile.discard();
                false
            })
            .unwrap_or(false);
        if keep {
            SHOTS.lock().unwrap().insert(id, shot);
        }
    }
}

// AbstractCannonBall.java:199-206,333-360: the first live movement of a
// ship-fired round emits a burst before the delayed muzzle trail begins.
fn cannon_shoot_particles(
    age: u16,
    position: [f64; 3],
    mut emit: impl FnMut(&str, [f64; 3], [f64; 3], f32, u32),
) {
    if age != 0 {
        return;
    }
    // Batches approximate the release's correlated offsets and velocities.
    emit("minecraft:poof", position, [0.6; 3], 0.03, 100);
    emit("minecraft:large_smoke", position, [0.3; 3], 0.03, 50);
    emit("minecraft:flame", position, [0.3; 3], 0., 50);
}

// AbstractCannonBall.java:44,54,180-196,363-411: ship-fired rounds skip
// counters 0 and 1, add a plume at 2 and 3, and trail through counter 7.
fn cannon_tail_particles(
    age: u16,
    before: [f64; 3],
    after: [f64; 3],
    mut emit: impl FnMut(&str, [f64; 3], [f64; 3], f32, u32),
) {
    if !(2..=7).contains(&age) {
        return;
    }
    let delta: [f64; 3] = std::array::from_fn(|i| after[i] - before[i]);
    let flame_speed = (delta.iter().map(|d| d * d).sum::<f64>().sqrt() * 0.025) as f32;
    for step in 1..=6 {
        let fraction = f64::from(step) / 6.;
        let at = std::array::from_fn(|i| before[i] + delta[i] * fraction);
        if age <= 3 {
            let plume_speed = if age == 2 {
                0.
            } else {
                ((1. + fraction) / 2. * 0.08) as f32
            };
            emit("minecraft:poof", at, [0.; 3], plume_speed, 25);
            // ModEntityTypesImpl.java:46-50: the ball is 0.25 blocks wide.
            // Batched particles approximate the original directed velocities.
            emit("minecraft:flame", at, [0.125; 3], flame_speed, 16);
        }
        emit("minecraft:poof", at, [0.; 3], 0., 1);
    }
}

// AbstractCannonBall.java:173-177,322-329: surface water emits 200 poofs
// every tick, rising by 0.012 blocks per particle. The upper water sample
// approximates eye immersion; batches approximate the individual velocities.
fn cannon_water_particles(
    position: [f64; 3],
    in_water: bool,
    submerged: impl FnOnce() -> bool,
    mut emit: impl FnMut(&str, [f64; 3], [f64; 3], f32, u32),
) {
    if !in_water || submerged() {
        return;
    }
    for batch in 0..4 {
        let rise = (f64::from(batch) * 50. + 24.5) * 0.012;
        emit(
            "minecraft:poof",
            [position[0], position[1] + rise, position[2]],
            [0.6; 3],
            0.03,
            50,
        );
    }
}

// AbstractCannonBall.java:229-239,311-319: every impact emits both
// particle types, independently of whether damage or an explosion is allowed.
fn cannon_impact_particles(
    contact: ProjectileContact,
    mut emit: impl FnMut(&str, [f64; 3], [f64; 3], f32, u32),
) {
    let position = match contact {
        ProjectileContact::Block { position, .. } | ProjectileContact::Entity { position, .. } => {
            position
        }
        ProjectileContact::Miss(_) => return,
    };
    // shortcut: batch the release's per-particle positions around the contact
    // until the companion can render the exact projectile-local effect.
    for particle in ["minecraft:poof", "minecraft:large_smoke"] {
        emit(particle, position, [0.5; 3], 0.6, 300);
    }
}

// Scoreboard allies with friendly fire disabled still intercept the shot,
// but must not take damage. Player victims also obey the server PvP policy.
fn living_hit_allowed(
    teams_allow: bool,
    target_is_player: bool,
    pvp_allows: impl FnOnce() -> bool,
) -> bool {
    teams_allow && (!target_is_player || pvp_allows())
}

#[cfg(test)]
mod content_tests {
    use super::*;
    use serde_json::Value;
    use std::{collections::BTreeMap, fs, path::Path};

    #[test]
    fn fallback_displays_rotate_offsets_with_the_sinking_pose() {
        use damage::Wreck;
        let close = |actual: [f32; 3], expected: [f32; 3]| {
            for (a, b) in actual.into_iter().zip(expected) {
                assert!((a - b).abs() < 1e-5, "{actual:?} != {expected:?}");
            }
        };
        let offset = [0., 0., 2.];
        close(
            display_translation(visuals::rig_rotation(90., Wreck::Afloat), offset),
            [-2., 0., 0.],
        );
        let (sin, cos) = 36_f32.to_radians().sin_cos();
        close(
            display_translation(
                visuals::rig_rotation(90., Wreck::Sunken { animation: 0 }),
                offset,
            ),
            [-2. * cos, 2. * sin, 0.],
        );
        let initial = Wreck::Sinking {
            animation: 0,
            ticks: 0,
        };
        close(
            display_translation(visuals::rig_rotation(90., initial), offset),
            [-2., 0., 0.],
        );
    }

    #[test]
    fn obstructed_turn_retains_propulsion_along_the_previous_heading() {
        for speed in [-0.1, 0.1] {
            let mut ship = Ship::new(0, 0, 0.).unwrap();
            ship.yaw = 5.;
            ship.speed = speed;
            ship.rudder = 5.;
            let proposed_yaw = 5_f64.to_radians();
            let proposed = [-proposed_yaw.sin() * speed, 0., proposed_yaw.cos() * speed];
            let accepted = resolve_turn(&mut ship, 0., proposed, |_| Some(true));
            for (actual, expected) in accepted.into_iter().zip(proposed) {
                assert!((actual - expected).abs() < 1e-5);
            }
            assert!((ship.yaw - 5.).abs() < 1e-5);
            assert!((ship.rudder - 5.).abs() < 1e-5);
            assert_eq!(
                resolve_turn(&mut ship, 0., proposed, |_| Some(false)),
                proposed
            );
            assert_eq!(ship.yaw, 5.);
            let motion = resolve_turn(&mut ship, 0., proposed, |ship| Some(ship.yaw == 0.));
            assert!(ship.yaw.abs() < 1e-5);
            assert!(ship.rudder.abs() < 1e-5);
            assert!((ship.speed - speed).abs() < 1e-5);
            assert!(motion[0].abs() < 1e-5);
            assert!((motion[2] - speed).abs() < 1e-5);
        }
    }

    #[test]
    fn obstacle_stop_requires_less_than_a_quarter_of_horizontal_drive() {
        for direction in [-1., 1.] {
            let wanted = [direction, 0., 0.];
            assert!(drive_obstructed(wanted, [0.; 3]));
            assert!(drive_obstructed(wanted, [direction * 0.249, 0., 0.]));
            assert!(!drive_obstructed(wanted, [direction * 0.25, 0., 0.]));
            assert!(!drive_obstructed(wanted, [direction * 0.99, 0., 0.]));
            assert!(!drive_obstructed(
                [direction, 0., direction],
                [0., 0., direction],
            ));
            // Vertical settling cannot mask blocked horizontal drive.
            assert!(drive_obstructed(wanted, [0., 1., 0.]));
        }
        assert!(!drive_obstructed([0.; 3], [0.; 3]));
    }

    #[test]
    fn cruising_swim_requires_water_and_speed_in_either_direction() {
        let threshold = f64::from(0.085_f32);
        for direction in [-1., 1.] {
            assert!(!cruising_swim(direction * (threshold - 0.001), true));
            assert!(!cruising_swim(direction * threshold, true));
            assert!(cruising_swim(direction * (threshold + 0.001), true));
            assert!(!cruising_swim(direction * (threshold + 0.001), false));
        }
        assert!(!cruising_swim(0., true));
    }

    #[test]
    fn wakes_follow_hull_geometry_and_cruising_in_water() {
        for kind in 0..7 {
            let mut ship = Ship::new(0, kind, 90.).unwrap();
            let mut emitted = Vec::new();
            for (speed, wet) in [(0.085, true), (-0.085, true), (0.1, false)] {
                ship.speed = speed;
                wake_particles(
                    &ship,
                    [0.; 3],
                    || wet,
                    || 0.,
                    |_, _| panic!("unexpected wake"),
                );
            }
            ship.speed = -0.1;
            wake_particles(
                &ship,
                [0.; 3],
                || true,
                || 0.25,
                |particle, at| {
                    emitted.push((particle, at));
                },
            );
            assert_eq!(emitted.len(), 16);
            assert_eq!(
                emitted
                    .iter()
                    .filter(|(p, _)| *p == "minecraft:splash")
                    .count(),
                8
            );
            assert_eq!(emitted[0].0, "minecraft:dolphin");
            assert_eq!(emitted[12].0, "minecraft:bubble");
            let (bow, stern, width, spread) = if matches!(kind, 0 | 3 | 5) {
                (2.25, -1.55, 0.8, 1.1)
            } else {
                (3.75, -2.55, 1.2, 5.1)
            };
            assert!((emitted[0].1[0] - bow).abs() < 1e-6);
            assert!((emitted[1].1[2] + width * spread).abs() < 1e-6);
            assert!((emitted[12].1[0] - stern).abs() < 1e-6);
            assert!((emitted[12].1[1] - 0.8).abs() < 1e-6);
        }
    }

    #[test]
    fn launch_game_event_requires_spawn_and_identifies_placer() {
        let position = [12.5, 63.99, -4.5];
        let mut count = 0;
        emit_launch_event(false, position, 42, |_, _, _| count += 1);
        assert_eq!(count, 0);
        emit_launch_event(true, position, 42, |event, at, source| {
            assert_eq!(event, "minecraft:entity_place");
            assert!(at.iter().zip(position).all(|(a, b)| (a - b).abs() < 1e-9));
            assert_eq!(source, Some(42));
            count += 1;
        });
        assert_eq!(count, 1);
    }

    #[test]
    fn cargo_drops_require_destruction_and_enabled_entity_drops() {
        assert!(should_drop_cargo(Phase::Removed, false, || Some(true)));
        assert!(!should_drop_cargo(Phase::Removed, false, || Some(false)));
        assert!(!should_drop_cargo(Phase::Removed, false, || None));
        assert!(!should_drop_cargo(Phase::Unloaded, false, || panic!(
            "unload queried the gamerule"
        )));
    }

    #[test]
    fn creative_discard_does_not_spill_cargo() {
        assert!(!should_drop_cargo(Phase::Removed, true, || panic!(
            "creative discard queried the gamerule"
        )));
        assert!(should_drop_cargo(Phase::Removed, false, || Some(true)));
    }

    #[test]
    fn lily_pad_reach_follows_rotated_hull_and_waterline() {
        let mut ship = Ship::new(0, 0, 0.).expect("cog");
        let position = [0.5, 64.99, -0.5];
        let cells = lily_pad_positions(&ship, position);
        assert!(cells.contains(&Pos { x: 0, y: 65, z: -4 }));
        assert!(!cells.contains(&Pos { x: 0, y: 65, z: -5 }));
        assert!(cells.iter().all(|pos| (64..=65).contains(&pos.y)));
        ship.yaw = 90.;
        let rotated = lily_pad_positions(&ship, position);
        assert!(rotated.contains(&Pos { x: 4, y: 65, z: -1 }));
        assert!(!rotated.contains(&Pos { x: 0, y: 65, z: -4 }));
    }

    #[test]
    fn only_drakkar_breaks_plain_and_all_frosted_ice_states() {
        let ice = [Some(10), Some(20), Some(21), Some(22), Some(23)];
        for kind in 0..ship::TYPES.len() {
            for state in [10, 20, 21, 22, 23] {
                assert_eq!(breaks_ice(kind, state, &ice), kind == 4);
            }
            for state in [0, 11, 12, 24, u32::MAX] {
                assert!(!breaks_ice(kind, state, &ice));
            }
        }
        assert!(!breaks_ice(4, 0, &[None; 5]));
    }

    #[test]
    fn cannon_splashes_once_even_after_leaving_water() {
        // AbstractCannonBall.java:173-177,209-215.
        let mut entered = false;
        assert!(!first_water_entry(&mut entered, false));
        assert!(first_water_entry(&mut entered, true));
        assert!(!first_water_entry(&mut entered, true));
        assert!(!first_water_entry(&mut entered, false));
        assert!(!first_water_entry(&mut entered, true));
        assert!(entered);
    }

    #[test]
    fn cannon_shoot_burst_occurs_only_on_first_live_move() {
        let position = [3., 4., 5.];
        for age in [0, 1, 2, u16::MAX] {
            let mut emitted = Vec::new();
            cannon_shoot_particles(age, position, |particle, at, _, _, count| {
                assert_eq!(at, position);
                emitted.push((particle.to_owned(), count));
            });
            if age == 0 {
                assert_eq!(
                    emitted,
                    vec![
                        ("minecraft:poof".to_owned(), 100),
                        ("minecraft:large_smoke".to_owned(), 50),
                        ("minecraft:flame".to_owned(), 50),
                    ]
                );
            } else {
                assert!(emitted.is_empty());
            }
        }
    }

    #[test]
    fn cannon_tail_respects_ship_delay_plume_window_and_interpolation() {
        for age in 0..=9 {
            let mut emitted = Vec::new();
            cannon_tail_particles(
                age,
                [0., 64., 0.],
                [6., 64., 0.],
                |particle, at, spread, speed, count| {
                    emitted.push((particle.to_owned(), at, spread, speed, count));
                },
            );
            if !(2..=7).contains(&age) {
                assert!(emitted.is_empty());
                continue;
            }
            let stride = if age <= 3 { 3 } else { 1 };
            assert_eq!(emitted.len(), 6 * stride);
            for (i, batch) in emitted.chunks_exact(stride).enumerate() {
                let trail = &batch[stride - 1];
                assert_eq!(trail.0, "minecraft:poof");
                assert!((trail.1[0] - (i + 1) as f64).abs() < 1e-9);
                assert!(trail.3.abs() < 1e-6);
                assert_eq!(trail.4, 1);
                if age <= 3 {
                    assert_eq!(batch[0].4, 25);
                    assert_eq!(batch[1].0, "minecraft:flame");
                    assert_eq!(batch[1].4, 16);
                    assert!((batch[1].3 - 0.15).abs() < 1e-6);
                }
            }
        }
    }

    #[test]
    fn cannon_water_plume_repeats_only_at_the_surface() {
        let position = [1., 65., -2.];
        cannon_water_particles(
            position,
            false,
            || panic!("dry shot"),
            |_, _, _, _, _| panic!("dry plume"),
        );
        cannon_water_particles(
            position,
            true,
            || true,
            |_, _, _, _, _| panic!("submerged plume"),
        );
        for _ in 0..2 {
            let mut count = 0;
            let mut heights = Vec::new();
            cannon_water_particles(
                position,
                true,
                || false,
                |particle, at, spread, speed, amount| {
                    assert_eq!(particle, "minecraft:poof");
                    assert!((at[0] - position[0]).abs() < 1e-9);
                    assert!((at[2] - position[2]).abs() < 1e-9);
                    assert!(spread.into_iter().all(|v| (v - 0.6).abs() < 1e-9));
                    assert!((speed - 0.03).abs() < 1e-6);
                    heights.push(at[1] - position[1]);
                    count += amount;
                },
            );
            assert_eq!(count, 200);
            assert_eq!(heights.len(), 4);
            for (actual, expected) in heights.into_iter().zip([0.294, 0.894, 1.494, 2.094]) {
                assert!((actual - expected).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn cannon_impact_particles_cover_blocks_and_entities_but_not_misses() {
        let position = [1., 65., -2.];
        for contact in [
            ProjectileContact::Block {
                position,
                block: Some(Pos { x: 1, y: 65, z: -2 }),
            },
            ProjectileContact::Entity {
                position,
                target: 7,
                region: Some(0),
                multiplier: 1.,
            },
            ProjectileContact::Miss(position),
        ] {
            let mut emitted = Vec::new();
            cannon_impact_particles(contact, |particle, at, spread, speed, count| {
                assert!(
                    at.into_iter()
                        .zip(position)
                        .all(|(a, b)| (a - b).abs() < 1e-9)
                );
                assert!(spread.into_iter().all(|v| (v - 0.5).abs() < 1e-9));
                assert!((speed - 0.6).abs() < 1e-6);
                emitted.push((particle.to_owned(), count));
            });
            if matches!(contact, ProjectileContact::Miss(_)) {
                assert!(emitted.is_empty());
            } else {
                assert_eq!(
                    emitted,
                    vec![
                        ("minecraft:poof".to_owned(), 300),
                        ("minecraft:large_smoke".to_owned(), 300)
                    ]
                );
            }
        }
    }

    #[test]
    fn cannon_hits_obey_team_and_player_damage_rules() {
        assert!(living_hit_allowed(true, false, || false));
        assert!(!living_hit_allowed(false, false, || true));
        assert!(living_hit_allowed(true, true, || true));
        assert!(!living_hit_allowed(true, true, || false));
        assert!(!living_hit_allowed(false, true, || true));
    }

    #[test]
    fn dockyard_loot_returns_the_registered_item() {
        let loot: Value = serde_json::from_str(include_str!(
            "../resources/data/smallships/loot_table/blocks/dockyard.json"
        ))
        .unwrap();
        assert_eq!(loot["type"], "minecraft:block");
        let pool = &loot["pools"][0];
        assert_eq!(pool["rolls"], 1);
        assert_eq!(pool["entries"][0]["name"], "smallships:dockyard");
        assert_eq!(
            pool["conditions"][0]["condition"],
            "minecraft:survives_explosion"
        );
    }

    #[test]
    fn released_crafting_outputs_and_material_costs() {
        let directory =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/data/smallships/recipe");
        type RecipeCost<'a> = (&'a str, u64, &'a [(&'a str, usize)]);
        let expected: [RecipeCost<'_>; 9] = [
            (
                "cannon",
                1,
                &[
                    ("minecraft:string", 1),
                    ("minecraft:iron_block", 3),
                    ("#minecraft:logs", 2),
                ],
            ),
            (
                "cannon_ball",
                2,
                &[("minecraft:iron_nugget", 4), ("minecraft:gunpowder", 1)],
            ),
            (
                "chained_shot",
                2,
                &[("smallships:cannon_ball", 4), ("minecraft:iron_chain", 1)],
            ),
            (
                "grape_shot",
                1,
                &[("minecraft:iron_nugget", 8), ("minecraft:gunpowder", 1)],
            ),
            (
                "fine_grain_powder",
                3,
                &[
                    ("minecraft:bone_meal", 1),
                    ("minecraft:gunpowder", 1),
                    ("minecraft:charcoal", 1),
                ],
            ),
            (
                "dockyard",
                1,
                &[
                    ("minecraft:paper", 1),
                    ("minecraft:white_wool", 1),
                    ("minecraft:lead", 2),
                    ("minecraft:string", 2),
                    ("minecraft:barrel", 1),
                    ("minecraft:iron_ingot", 1),
                    ("minecraft:crafting_table", 1),
                ],
            ),
            (
                "iron_scantlings",
                1,
                &[("minecraft:iron_ingot", 4), ("minecraft:iron_block", 1)],
            ),
            (
                "copper_plating",
                1,
                &[("minecraft:copper_ingot", 4), ("minecraft:copper_block", 1)],
            ),
            (
                "cotton_sails",
                1,
                &[
                    ("minecraft:white_wool", 7),
                    ("minecraft:lead", 1),
                    ("minecraft:string", 1),
                ],
            ),
        ];
        assert_eq!(fs::read_dir(&directory).unwrap().count(), expected.len());
        for (name, count, ingredients) in expected {
            let recipe: Value =
                serde_json::from_slice(&fs::read(directory.join(format!("{name}.json"))).unwrap())
                    .unwrap();
            let id = format!("smallships:{name}");
            assert_eq!(recipe["result"]["id"].as_str(), Some(id.as_str()));
            assert_eq!(recipe["result"]["count"].as_u64(), Some(count));
            assert!(name == "dockyard" || MATERIAL_ITEMS.iter().any(|item| item.0 == id.as_str()));
            let mut actual = BTreeMap::<String, usize>::new();
            let mut record = |ingredient: &Value| {
                let item = if let Some(tag) = ingredient["tag"].as_str() {
                    format!("#{tag}")
                } else {
                    ingredient.as_str().unwrap().to_owned()
                };
                *actual.entry(item).or_default() += 1;
            };
            if name == "fine_grain_powder" {
                assert_eq!(recipe["type"], "minecraft:crafting_shapeless");
                for ingredient in recipe["ingredients"].as_array().unwrap() {
                    record(ingredient);
                }
            } else {
                assert_eq!(recipe["type"], "minecraft:crafting_shaped");
                let rows = recipe["pattern"].as_array().unwrap();
                assert_eq!(rows.len(), 3);
                for row in rows {
                    let row = row.as_str().unwrap();
                    assert_eq!(row.len(), 3);
                    for symbol in row.chars().filter(|&symbol| symbol != ' ') {
                        record(&recipe["key"][symbol.to_string().as_str()]);
                    }
                }
            }
            assert_eq!(
                actual,
                ingredients
                    .iter()
                    .map(|&(id, count)| (id.to_owned(), count))
                    .collect::<BTreeMap<_, _>>(),
                "{name}"
            );
        }
    }

    #[test]
    fn released_material_stack_limits() {
        for (id, _, carrier, limit) in MATERIAL_ITEMS {
            let expected = match id {
                "smallships:cannon_ball" | "smallships:chained_shot" | "smallships:grape_shot" => {
                    16
                }
                "smallships:fine_grain_powder" => 64,
                _ => 1,
            };
            let data: HashMap<String, fastnbt::Value> = fastnbt::from_bytes(
                &stack_defaults(&format!("minecraft:{carrier}"), limit).unwrap(),
            )
            .unwrap();
            let fastnbt::Value::Compound(components) = &data["components"] else {
                panic!("missing stack components");
            };
            assert_eq!(
                components["minecraft:max_stack_size"],
                fastnbt::Value::Int(expected)
            );
        }
    }
}

moddedmc_api::export_mod!(SmallShips);

#[test]
fn automatic_boarding_respects_release_width_and_rider_exclusions() {
    let cfg = config::Config::default();
    for limit in [1., 3.5] {
        assert!(admit_mob("minecraft:villager", 0.6, limit, &cfg));
        assert!(admit_mob("minecraft:villager", limit - 0.01, limit, &cfg));
        assert!(!admit_mob("minecraft:villager", limit, limit, &cfg));
        assert!(!admit_mob("minecraft:ravager", 0.5, limit, &cfg));
        assert!(!admit_mob("minecraft:salmon", 0.7, limit, &cfg));
    }
    assert!(
        cfg.driver_entities
            .iter()
            .any(|kind| kind == "recruits:captain")
    );
}
