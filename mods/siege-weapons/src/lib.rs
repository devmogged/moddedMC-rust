//! Native server-side Siege Weapons port, based on the pinned 0.2.5 release.
//! Upstream is ARR; this crate contains independently authored mechanics and
//! uses only vanilla client models and the published moddedMC ABI.

mod audio;
mod cart_inventory;
mod config;
mod physics;
pub mod siege_table;
mod vehicle_interactions;

use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, OnceLock},
};

use moddedmc_api::{
    InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    abi::{
        ENTITY_ALIVE, ENTITY_LIVING, ENTITY_NO_PHYSICS, ENTITY_PLAYER, ENTITY_PUSH_IGNORED,
        PLAYER_INPUT_BACKWARD, PLAYER_INPUT_FORWARD, PLAYER_INPUT_JUMP, PLAYER_INPUT_LEFT,
        PLAYER_INPUT_RIGHT, PLAYER_INPUT_SNEAK, UNLOADED_STATE,
    },
    block_displays::{self, BlockDisplay, BlockDisplays},
    block_output::{self, ArchiveDiscard},
    content::{self, Block, BlockMaterial, Content, State, World, WorldExtension},
    effects::{self, Effects},
    entities::{self, Entities, EntitiesExtension, Entity},
    fluid_world::{self, FluidGeometry},
    interaction::{
        self, Interaction, InteractionExtension, ItemUse, ItemUsePhase, ItemUseResult, Stack,
        UseOnBlock, UseResult,
    },
    inventory_menu::{self, Managed, MenuKind},
    items::{self, Item, Items},
    lifecycle::{self, Lifecycle},
    mobs::{self, Mobs, MobsExtension},
    native_entity::{self, ActorKind, ActorPublication, Actors, Event, Phase, Spawn, Transactions},
    player_transactions::{self, ArchiveTransfers},
    projectile_world::{self, NamedProjectiles, ProjectileFactory},
    saved_data::{self, Key, SavedData},
    stacks::{self, ItemStacks},
    tags::{self, Tags},
    text_localization::{self, TextLocalization},
};
use serde::{Deserialize, Serialize};

use physics::{Ammunition, Cart, CartKind, Machine, Projectile, Shot, WeaponKind};

const SIEGE_TABLE: &str = "siegeweapons:siege_table_block";
const CATAPULT_ITEM: &str = "siegeweapons:catapult_item";
const BALLISTA_ITEM: &str = "siegeweapons:ballista_item";
const COBBLE_SHOT: &str = "siegeweapons:cobble_shot";
const COBBLE_CLUSTER: &str = "siegeweapons:cobble_cluster_item";
const FIRE_POT: &str = "siegeweapons:fire_pot_item";
const EXPLOSION_POT: &str = "siegeweapons:explosion_pot_item";
const BALLISTA_BOLT: &str = "siegeweapons:ballista_projectile_item";
const REPAIR_KIT: &str = "siegeweapons:repair_kit";
const TRANSPORT_CART_ITEM: &str = "siegeweapons:transport_cart_item";
const SMALL_HORSE_CART_ITEM: &str = "siegeweapons:small_horse_cart_item";
const MACHINE_INDEX_KEY: &str = "machines";
const MAX_MACHINES: usize = 4096;
const MAX_ACTIVE_VISUALS: usize = 512;
const MAX_PROJECTILE_AGE: u16 = 3200;

static APIS: OnceLock<Apis> = OnceLock::new();
static RUNTIME: OnceLock<Runtime> = OnceLock::new();
// The machine index is shared across dimensions. Hold this lock through
// every archive write and through a launch's read, preflush and publication.
static MACHINE_CACHE: Mutex<BTreeMap<String, MachineRecord>> = Mutex::new(BTreeMap::new());
static VISUALS: OnceLock<Mutex<BTreeMap<[u8; 16], VisualSet>>> = OnceLock::new();

#[derive(Clone, Copy)]
struct Apis {
    content: Content,
    effects: Effects,
    fluid: FluidGeometry,
    tags: Tags,
    interaction: Interaction,
    items: Items,
    mobs: Mobs,
    entities: Entities,
    actors: Actors,
    projectiles: NamedProjectiles,
    actor_controls: native_entity::Controls,
    actor_transactions: Transactions,
    actor_publication: ActorPublication,
    displays: BlockDisplays,
    saved: SavedData,
    stacks: ItemStacks,
    archive_discard: ArchiveDiscard,
    archives: ArchiveTransfers,
    cart_menus: Managed,
    table_transactions: moddedmc_api::player_transactions::Transactions,
    bolt_pickup: moddedmc_api::player_transactions::DurableGive,
    lifecycle: Lifecycle,
    text: TextLocalization,
}

#[derive(Clone, Copy)]
struct Runtime {
    apis: Apis,
    actor_kind: ActorKind,
    machine_index: Key,
    cart_inventory_key: Key,
    cart_menu: MenuKind,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", content = "state", rename_all = "snake_case")]
enum ActorData {
    Machine(Machine),
    Projectile(Projectile),
    Cart(Cart),
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct MachineRecord {
    dimension: String,
    position: [f64; 3],
    machine: Machine,
}

#[derive(Clone)]
struct VisualSet {
    ids: Vec<i32>,
    states: Vec<u32>,
    position: [f64; 3],
    yaw: f32,
    pitch: f32,
    angle: f32,
}

struct SiegeWeapons;

struct SiegeProjectileFactory;

impl ProjectileFactory for SiegeProjectileFactory {
    fn default_payload(kind: &str, position: [f64; 3]) -> Option<Vec<u8>> {
        factory_payload(kind, position, config::get())
    }
}

fn factory_payload(kind: &str, position: [f64; 3], config: config::Config) -> Option<Vec<u8>> {
    let ammunition = Ammunition::ALL
        .into_iter()
        .find(|ammo| ammo.projectile_id() == kind)?;
    encode_actor(&ActorData::Projectile(Projectile::new_ownerless(
        ammunition, position, config,
    )?))
}

#[test]
fn named_projectiles_create_ownerless_release_defaults() {
    let config: config::Config =
        serde_json::from_str(r#"{"explosionPotDestruction":5.0}"#).unwrap();
    let mut ids = std::collections::HashSet::new();
    for ammo in Ammunition::ALL {
        assert!(ids.insert(ammo.projectile_id()));
        let data = factory_payload(ammo.projectile_id(), [1., 2., 3.], config).unwrap();
        let ActorData::Projectile(projectile) = serde_json::from_slice(&data).unwrap() else {
            panic!("wrong actor");
        };
        assert!(projectile.validate());
        assert_eq!(projectile.ammunition, ammo);
        assert_eq!(projectile.position, [1., 2., 3.]);
        assert_eq!(projectile.velocity, [0.; 3]);
        assert_eq!(projectile.owner, [0; 16]);
        assert_eq!(projectile.team_owner, None);
        assert_eq!(projectile.blast_power, config.factory_blast(ammo));
        assert!(!projectile.allows_pickup());
        if ammo == Ammunition::BallistaBolt {
            assert_eq!(projectile.entity_hit_limit(), 1);
            assert_eq!(projectile.impact_damage(1.), projectile.damage.ceil());
        }
    }
    assert!(factory_payload("siegeweapons:unknown", [0.; 3], config).is_none());
}

impl Mod for SiegeWeapons {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let content = content::require()?;
        content.require_block_material()?;
        for extension in [
            WorldExtension::CollisionShape,
            WorldExtension::ContentEntityTransaction,
            WorldExtension::DescribeState,
            WorldExtension::Dimension,
            WorldExtension::SolidRender,
            WorldExtension::FluidId,
            WorldExtension::GameTime,
            WorldExtension::MovementProperties,
            WorldExtension::Outline,
            WorldExtension::Survival,
            WorldExtension::CompareTransition,
        ] {
            content.require_extension(extension)?;
        }
        let interaction = interaction::require()?;
        interaction.require_extension(InteractionExtension::BlockUse)?;
        interaction.require_extension(InteractionExtension::BlockItemPlaced)?;
        interaction.require_extension(InteractionExtension::ItemUse)?;
        interaction.require_extension(InteractionExtension::ActorUse)?;
        let mobs = mobs::require()?;
        mobs.require_extension(MobsExtension::Taming)?;
        mobs.require_extension(MobsExtension::ControlledProjectiles)?;
        let entities = entities::require()?;
        for extension in [
            EntitiesExtension::Movement,
            EntitiesExtension::MobGeometry,
            EntitiesExtension::Carriers,
            EntitiesExtension::Player,
            EntitiesExtension::MayBuild,
            EntitiesExtension::Damage,
            EntitiesExtension::PlayerInventory,
            EntitiesExtension::EntityEvents,
        ] {
            entities.require_extension(extension)?;
        }
        let actors = native_entity::require()?;
        actors.require_journaled_spawn()?;
        actors.require_damage_details()?;
        actors.require_seat_policies()?;
        actors.require_persistent_dismount()?;
        let displays = block_displays::require()?;
        let saved = saved_data::require()?;
        let effects = effects::require()?;
        effects.require_mob_explosion()?;
        effects.require_game_events()?;
        effects.require_projectile_owner()?;
        effects.require_ignition()?;
        let _ = APIS.set(Apis {
            content,
            effects,
            fluid: fluid_world::require_geometry()?,
            tags: tags::require()?,
            interaction,
            items: items::require()?,
            mobs,
            entities,
            actors,
            projectiles: projectile_world::require_named()?,
            actor_controls: native_entity::require_controls()?,
            actor_transactions: native_entity::require_transactions()?,
            actor_publication: native_entity::require_actor_publication()?,
            displays,
            saved,
            stacks: stacks::require()?,
            archive_discard: block_output::require_archive_discard()?,
            archives: player_transactions::require_archive_transfers()?,
            cart_menus: inventory_menu::require_managed()?,
            table_transactions: moddedmc_api::player_transactions::require()?,
            bolt_pickup: moddedmc_api::player_transactions::require_durable_give()?,
            lifecycle: lifecycle::require()?.require_config_reload()?,
            text: text_localization::require()?,
        });
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let apis = *APIS.get().ok_or(RegistrationError::InvalidDefinition)?;
        let _ = config::get();
        apis.lifecycle.on_config_reload(registry, config::reload)?;
        let actor_kind = apis.actors.register(registry, on_actor)?;
        for ammo in Ammunition::ALL {
            apis.projectiles.register::<SiegeProjectileFactory>(
                registry,
                ammo.projectile_id(),
                ammo.projectile_size(),
                ammo.projectile_size(),
            )?;
        }
        apis.actors
            .on_damage(registry, vehicle_interactions::damage_vehicle)?;
        apis.interaction
            .on_use_actor(registry, vehicle_interactions::use_vehicle)?;
        let machine_index = apis.saved.register(registry, MACHINE_INDEX_KEY)?;
        let cart_inventory_key = apis.saved.register(registry, "cart_inventories")?;
        let cart_menu = apis.cart_menus.register(
            registry,
            cart_inventory::changed,
            cart_inventory::action,
            cart_inventory::valid,
            cart_inventory::accepts,
            cart_inventory::route,
        )?;

        let states = [State {
            properties: "",
            physical: "minecraft:barrel",
            model: "minecraft:block/barrel",
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape: &[],
        }];
        apis.content.add_block(
            registry,
            &Block {
                id: SIEGE_TABLE,
                display_name: "Siege Table",
                entity: SIEGE_TABLE,
                item_model: "minecraft:item/barrel",
                states: &states,
            },
            None,
        )?;
        apis.content.set_block_material(
            registry,
            SIEGE_TABLE,
            &BlockMaterial {
                template: "minecraft:barrel",
                hardness: Some(3.5),
                map_color: None,
            },
        )?;

        for (id, name, carrier, model) in [
            (
                CATAPULT_ITEM,
                "Catapult",
                "minecraft:iron_horse_armor",
                "minecraft:item/iron_horse_armor",
            ),
            (
                BALLISTA_ITEM,
                "Ballista",
                "minecraft:diamond_horse_armor",
                "minecraft:item/diamond_horse_armor",
            ),
            (
                COBBLE_SHOT,
                "Cobblestone Shot",
                "minecraft:cobblestone",
                "minecraft:item/cobblestone",
            ),
            (
                COBBLE_CLUSTER,
                "Cobble Cluster",
                "minecraft:cobblestone",
                "minecraft:item/cobblestone",
            ),
            (
                FIRE_POT,
                "Fire Pot",
                "minecraft:iron_horse_armor",
                "minecraft:item/fire_charge",
            ),
            (
                EXPLOSION_POT,
                "Explosive Pot",
                "minecraft:iron_horse_armor",
                "minecraft:item/tnt",
            ),
            (
                BALLISTA_BOLT,
                "Ballista Bolt",
                "minecraft:arrow",
                "minecraft:item/arrow",
            ),
            (
                REPAIR_KIT,
                "Siege Repair Kit",
                "minecraft:iron_nugget",
                "minecraft:item/iron_nugget",
            ),
            (
                TRANSPORT_CART_ITEM,
                "Transport Cart",
                "minecraft:minecart",
                "minecraft:item/minecart",
            ),
            (
                SMALL_HORSE_CART_ITEM,
                "Small Horse Cart",
                "minecraft:chest_minecart",
                "minecraft:item/chest_minecart",
            ),
        ] {
            apis.items.add_item(
                registry,
                &Item {
                    id,
                    display_name: name,
                    carrier,
                    model,
                },
            )?;
        }

        apis.interaction.on_use_block(registry, siege_table::used)?;
        apis.content.on_tick(registry, tick_content)?;
        apis.interaction.on_use_on_block(registry, place_weapon)?;
        apis.interaction.on_item_use(registry, use_siege_item)?;
        apis.interaction
            .on_block_item_placed(registry, siege_table::placed)?;
        let _ = RUNTIME.set(Runtime {
            apis,
            actor_kind,
            machine_index,
            cart_inventory_key,
            cart_menu,
        });
        Ok(())
    }
}

fn tick_content(world: World<'_>, tick: u64, events: &[content::ContentEvent]) {
    cart_inventory::discard_pending(world);
    siege_table::tick(world, tick, events);
}

fn on_actor(event: Event<'_>) -> bool {
    let Some(runtime) = RUNTIME.get().copied() else {
        return false;
    };
    let key = uuid_key(&event.actor.uuid);
    match event.phase {
        Phase::Used => {
            let actor_data = event
                .actor
                .data()
                .filter(|bytes| bytes.len() <= 16 * 1024)
                .and_then(|bytes| serde_json::from_slice::<ActorData>(&bytes).ok());
            match actor_data {
                Some(ActorData::Machine(machine)) if machine.health > 0.0 && machine.validate() => {
                    if let Some(player) = event.player {
                        if player
                            .with_entity_context(|_, rider| {
                                runtime.apis.mobs.player_input(rider).unwrap_or(0)
                                    & PLAYER_INPUT_SNEAK
                                    != 0
                            })
                            .unwrap_or(false)
                        {
                            player.action_bar(
                                "Weapon inventory screen is unavailable on this client.",
                            );
                            return true;
                        }
                        let mounted = runtime.apis.mobs.passengers(event.actor.entity).is_empty()
                            && player
                                .with_entity_context(|_, rider| {
                                    vehicle_interactions::mount(event.actor, rider, 0)
                                })
                                .unwrap_or(false);
                        if mounted {
                            player.action_bar(match machine.kind() {
                                WeaponKind::Catapult => "Mounted. W/S moves; A/D turns; sprint + A/D adjusts range; hold jump to draw/fire; use ammo to load.",
                                WeaponKind::Ballista => "Mounted. W/S moves; look to aim; hold jump to draw/fire; use ammo to load.",
                            });
                        }
                    }
                }
                Some(ActorData::Cart(mut cart)) if cart.validate() && cart.health > 0.0 => {
                    use_cart_actor(runtime, event, &mut cart);
                }
                _ => {}
            }
            true
        }
        Phase::Loaded | Phase::Tick => {
            if event.phase == Phase::Tick {
                vehicle_interactions::apply_pending(runtime, event.world, event.actor);
            }
            let Some(bytes) = event.actor.data() else {
                return false;
            };
            if bytes.len() > 16 * 1024 {
                event.actor.entity.discard();
                return true;
            }
            let Ok(data) = serde_json::from_slice::<ActorData>(&bytes) else {
                moddedmc_api::warn("siegeweapons: invalid actor state; discarding the actor");
                event.actor.entity.discard();
                return true;
            };
            match data {
                ActorData::Machine(mut machine) => {
                    if !machine.validate() {
                        event.actor.entity.discard();
                        return true;
                    }
                    let Some(view) = event.actor.entity.view() else {
                        return false;
                    };
                    let position = view.position;
                    let dimension = event
                        .world
                        .dimension_id()
                        .unwrap_or("minecraft:overworld")
                        .to_owned();
                    if event.phase == Phase::Loaded {
                        {
                            let mut cache = machine_cache();
                            let mut records = read_machines(runtime, event.world);
                            if let Some(record) = records.get(&key)
                                && record.machine.revision > machine.revision
                            {
                                machine = record.machine.clone();
                            }
                            machine.apply_health_config(config::get());
                            machine.restore_level_catapult();
                            records.insert(
                                key.clone(),
                                MachineRecord {
                                    dimension,
                                    position,
                                    machine: machine.clone(),
                                },
                            );
                            let _ = write_machines(runtime, event.world, &records);
                            *cache = records;
                        }
                        vehicle_interactions::configure_machine_seat(event.actor, &machine);
                        if let Some(name) = &machine.custom_name {
                            let _ = event.actor.entity.set_custom_name(name);
                        }
                        if let Some(data) = encode_actor(&ActorData::Machine(machine)) {
                            let _ = event.actor.set_data(&data);
                        }
                        if let Some(machine) = cache_get(&key).map(|record| record.machine) {
                            draw_machine(
                                runtime,
                                event.world,
                                event.actor.uuid,
                                position,
                                &machine,
                            );
                        }
                        return true;
                    }
                    let cached = cache_get(&key);
                    let position_changed = cached
                        .as_ref()
                        .is_some_and(|record| record.position != position);
                    if cached
                        .as_ref()
                        .is_some_and(|record| record.machine.revision > machine.revision)
                    {
                        machine = cached.expect("checked cached record").machine;
                    }
                    let previous_revision = machine.revision;
                    machine.apply_health_config(config::get());
                    machine.restore_level_catapult();
                    if machine.health <= 0.0 {
                        event.actor.entity.discard();
                        return true;
                    }
                    {
                        let driver = runtime
                            .apis
                            .mobs
                            .passengers(event.actor.entity)
                            .into_iter()
                            .find(|&id| event.actor.passenger_seat(id) == Some(0));
                        let control = driver.and_then(|id| {
                            runtime
                                .apis
                                .entities
                                .with_entity(event.world, id, |rider| {
                                    let view = rider.view()?;
                                    if rider.flags() & ENTITY_ALIVE == 0
                                        || view.kind & (ENTITY_LIVING | ENTITY_PLAYER) == 0
                                    {
                                        return None;
                                    }
                                    let flags = runtime
                                        .apis
                                        .actor_controls
                                        .input(event.actor.entity, rider)?;
                                    if flags & PLAYER_INPUT_SNEAK != 0 {
                                        return None;
                                    }
                                    let shooter = runtime.apis.mobs.uuid(rider)?;
                                    (shooter != [0; 16]).then_some((
                                        view.yaw,
                                        view.pitch,
                                        flags,
                                        shooter,
                                        view.kind & ENTITY_PLAYER != 0,
                                    ))
                                })
                                .flatten()
                        });
                        // Shared vehicle steering and movement precede the ballista's
                        // look-based aim update in the release's tick order.
                        let motion = machine.movement(
                            control.map_or(0, |(_, _, flags, _, _)| flags),
                            control.is_some(),
                        );
                        let (trigger, shooter) = if let Some((_, _, flags, shooter, _)) = control {
                            if flags & PLAYER_INPUT_SNEAK == 0
                                && let Some(range) = machine.adjust_range_from_input(flags)
                                && range.fract() == 0.0
                                && let Some(driver) = driver
                            {
                                let _ = runtime.apis.entities.with_entity(
                                    event.world,
                                    driver,
                                    |rider| {
                                        runtime.apis.mobs.message(
                                            rider,
                                            &format!("Catapult range: {range:.0}%"),
                                            true,
                                        )
                                    },
                                );
                            }
                            (Some(flags & PLAYER_INPUT_JUMP != 0), shooter)
                        } else {
                            (None, [0; 16])
                        };
                        vehicle_interactions::move_vehicle(
                            runtime,
                            event.world,
                            event.actor,
                            machine.yaw,
                            machine.speed,
                            motion,
                        );
                        if let Some((yaw, pitch, _, _, player)) = control {
                            let previous_yaw = machine.yaw;
                            machine.update_rider_aim(yaw, pitch, player);
                            if machine.yaw != previous_yaw {
                                vehicle_interactions::orient(event.actor.entity, machine.yaw);
                            }
                        }
                        // The host may clip movement against blocks. Launch and
                        // save from the actual post-movement carrier location.
                        let moved_position = event
                            .actor
                            .entity
                            .view()
                            .map_or(position, |view| view.position);
                        let position_changed = position_changed || moved_position != position;
                        let position = moved_position;
                        let launch_height = if machine.kind() == WeaponKind::Catapult {
                            3.75
                        } else {
                            1.3
                        };
                        let origin = [position[0], position[1] + launch_height, position[2]];
                        let was_ready = machine.ready_for_ammunition();
                        let before_weapon = machine.weapon.clone();
                        let before_cooldown = machine.cooldown;
                        let shots = machine.tick_with_input(trigger, origin, shooter);
                        let draw_sound = audio::draw(
                            &before_weapon,
                            &machine.weapon,
                            before_cooldown,
                            machine.triggering,
                        );
                        let catapult_release = matches!(
                            before_weapon,
                            physics::Weapon::Catapult {
                                phase: physics::CatapultPhase::ProjectileLoaded,
                                ..
                            }
                        ) && matches!(
                            machine.weapon,
                            physics::Weapon::Catapult {
                                phase: physics::CatapultPhase::Shooting,
                                ..
                            }
                        );
                        let draw_finished = !was_ready && machine.ready_for_ammunition();
                        let mut record = MachineRecord {
                            dimension,
                            position,
                            machine,
                        };
                        // The durable publication interface accepts root actors
                        // without serialized passengers. Player passengers are
                        // saved separately; a mounted NPC still needs the
                        // existing live-only path until the host supports it.
                        let npc_driver = !shots.is_empty()
                            && driver.is_some_and(|id| {
                                runtime
                                    .apis
                                    .entities
                                    .with_entity(event.world, id, |rider| {
                                        rider
                                            .view()
                                            .is_some_and(|view| view.kind & ENTITY_PLAYER == 0)
                                    })
                                    .unwrap_or(false)
                            });
                        if !shots.is_empty() && !npc_driver {
                            if publish_launch(
                                runtime,
                                event.world,
                                event.actor,
                                &bytes,
                                &key,
                                &record,
                                &shots,
                            ) && record.machine.kind() == WeaponKind::Ballista
                            {
                                let (sound, volume) = audio::shot(WeaponKind::Ballista);
                                play_sound(runtime, event.world, position, sound, volume);
                            }
                            // Rejection leaves both source preimages intact.
                            // Never fall back to individual spawns or write a
                            // spent/restored state after an unsuccessful CAS.
                            if let Some(record) = cache_get(&key) {
                                draw_machine(
                                    runtime,
                                    event.world,
                                    event.actor.uuid,
                                    position,
                                    &record.machine,
                                );
                            }
                            return true;
                        }
                        let index_saved = cache_machine(
                            runtime,
                            event.world,
                            key.clone(),
                            record.clone(),
                            record.machine.revision != previous_revision
                                || position_changed
                                || !shots.is_empty(),
                        );
                        let actor_saved = encode_actor(&ActorData::Machine(record.machine.clone()))
                            .is_some_and(|data| event.actor.set_data(&data));
                        if let Some(sound) = draw_sound {
                            play_sound(
                                runtime,
                                event.world,
                                [position[0], position[1] + 4.0, position[2]],
                                &sound,
                                5.3,
                            );
                        }
                        if catapult_release && index_saved && actor_saved {
                            let (sound, volume) = audio::shot(WeaponKind::Catapult);
                            play_sound(runtime, event.world, position, sound, volume);
                        }
                        if !shots.is_empty() {
                            let count = shots.len();
                            // Publish consumption before spawning anything. A
                            // failed publication must not produce projectiles.
                            let accepted = record.machine.emit_shots(
                                shots,
                                index_saved && actor_saved,
                                |shot| {
                                    spawn_projectile(runtime, event.world, shot, event.actor.uuid)
                                },
                            );
                            if accepted == 0 {
                                let restored_index = cache_machine(
                                    runtime,
                                    event.world,
                                    key.clone(),
                                    record.clone(),
                                    true,
                                );
                                let restored_actor =
                                    encode_actor(&ActorData::Machine(record.machine.clone()))
                                        .is_some_and(|data| event.actor.set_data(&data));
                                if !restored_index || !restored_actor {
                                    moddedmc_api::warn(
                                        "siegeweapons: failed to publish restored loaded round",
                                    );
                                }
                                if let Some(driver) = driver {
                                    let _ = runtime.apis.entities.with_entity(
                                        event.world,
                                        driver,
                                        |rider| {
                                            runtime.apis.mobs.message(
                                                rider,
                                                "Shot rejected; ammunition remains loaded.",
                                                true,
                                            )
                                        },
                                    );
                                }
                            } else {
                                if record.machine.kind() == WeaponKind::Ballista {
                                    let (sound, volume) = audio::shot(WeaponKind::Ballista);
                                    play_sound(runtime, event.world, position, sound, volume);
                                }
                                if accepted < count {
                                    moddedmc_api::warn(
                                        "siegeweapons: partial cluster launch; round spent",
                                    );
                                }
                            }
                        }
                        if draw_finished && let Some(driver) = driver {
                            let _ =
                                runtime
                                    .apis
                                    .entities
                                    .with_entity(event.world, driver, |rider| {
                                        runtime.apis.mobs.message(
                                            rider,
                                            "Siege weapon ready for ammunition.",
                                            true,
                                        )
                                    });
                        }
                        if let Some(record) = cache_get(&key) {
                            draw_machine(
                                runtime,
                                event.world,
                                event.actor.uuid,
                                position,
                                &record.machine,
                            );
                        }
                    }
                    true
                }
                ActorData::Projectile(mut projectile) => {
                    if !projectile.validate() || projectile.recovered {
                        event.actor.entity.discard();
                        return true;
                    }
                    if event.phase == Phase::Loaded {
                        if projectile.on_actor_loaded(config::get())
                            && let Some(data) =
                                encode_actor(&ActorData::Projectile(projectile.clone()))
                        {
                            let _ = event.actor.set_data(&data);
                        }
                        draw_projectile(runtime, event.world, event.actor.uuid, &projectile);
                        return true;
                    }
                    if tick_projectile(runtime, event.world, event.actor, &mut projectile) {
                        draw_projectile(runtime, event.world, event.actor.uuid, &projectile);
                    }
                    true
                }
                ActorData::Cart(mut cart) => {
                    if !cart.validate() {
                        event.actor.entity.discard();
                        return true;
                    }
                    if cart.health == 0.0 {
                        if cart.kind == CartKind::SmallHorse {
                            if event.phase == Phase::Loaded {
                                vehicle_interactions::configure_cart_seats(event.actor, &cart);
                            }
                            cart_inventory::queue_discard(event.world, event.actor.uuid, bytes);
                        } else if event.phase == Phase::Tick {
                            event.actor.entity.discard();
                        }
                        return true;
                    }
                    if event.phase == Phase::Loaded {
                        vehicle_interactions::configure_cart_seats(event.actor, &cart);
                        if let Some(name) = &cart.custom_name {
                            let _ = event.actor.entity.set_custom_name(name);
                        }
                        if cart.kind == CartKind::SmallHorse {
                            cart_inventory::loaded(event.world, event.actor.uuid);
                        }
                        let position = event
                            .actor
                            .entity
                            .view()
                            .map_or([0.0; 3], |view| view.position);
                        draw_cart(runtime, event.world, event.actor.uuid, position, &cart);
                        return true;
                    }
                    let passengers = runtime.apis.mobs.passengers(event.actor.entity);
                    let mut driver = None;
                    let mut horse_attached = false;
                    for id in passengers {
                        let Some((is_horse, kind, flags)) = runtime
                            .apis
                            .entities
                            .with_entity(event.world, id, |entity| {
                                let kind = entity.type_id();
                                let view = entity.view()?;
                                if entity.flags() & ENTITY_ALIVE == 0 {
                                    return None;
                                }
                                Some((
                                    is_horse_type(kind),
                                    view.kind,
                                    runtime
                                        .apis
                                        .actor_controls
                                        .input(event.actor.entity, entity),
                                ))
                            })
                            .flatten()
                        else {
                            continue;
                        };
                        horse_attached |= is_horse && event.actor.passenger_seat(id) == Some(1);
                        if can_drive_seat(kind, cart.kind == CartKind::SmallHorse)
                            && event.actor.passenger_seat(id) == Some(0)
                            && let Some(flags) = flags
                            && flags & PLAYER_INPUT_SNEAK == 0
                        {
                            driver = Some(flags);
                        }
                    }
                    if cart.kind == CartKind::SmallHorse {
                        let _ = cart.set_horse_attached(horse_attached);
                    }
                    let motion = cart.tick(driver.unwrap_or(0), driver.is_some());
                    vehicle_interactions::move_vehicle(
                        runtime,
                        event.world,
                        event.actor,
                        cart.yaw,
                        cart.speed,
                        motion,
                    );
                    if cart.kind == CartKind::SmallHorse {
                        let gallop = event.actor.entity.view().is_some_and(|view| view.on_ground)
                            && event
                                .actor
                                .entity
                                .age()
                                .is_some_and(|age| horse_gallop_due(cart.speed, age));
                        for id in runtime.apis.mobs.passengers(event.actor.entity) {
                            if event.actor.passenger_seat(id) == Some(1) {
                                runtime.apis.entities.with_entity(event.world, id, |horse| {
                                    if is_horse_type(horse.type_id()) {
                                        vehicle_interactions::orient_horse(horse, &cart);
                                        if gallop && let Some(view) = horse.view() {
                                            let _ = runtime.apis.effects.play_sound(
                                                event.world,
                                                view.position,
                                                "minecraft:entity.horse.gallop",
                                                moddedmc_api::abi::SOUND_NEUTRAL,
                                                0.4,
                                                rand::random_range(0.85..1.15),
                                            );
                                        }
                                    }
                                });
                            }
                        }
                    }
                    if let Some(data) = encode_actor(&ActorData::Cart(cart.clone())) {
                        let _ = event.actor.set_data(&data);
                    }
                    let position = event
                        .actor
                        .entity
                        .view()
                        .map_or([0.0; 3], |view| view.position);
                    draw_cart(runtime, event.world, event.actor.uuid, position, &cart);
                    true
                }
            }
        }
        Phase::Unloaded => {
            vehicle_interactions::cancel_pending(event.actor.uuid);
            cart_inventory::unloaded(event.world, event.actor.uuid);
            clear_visuals(runtime, event.world, event.actor.uuid);
            true
        }
        Phase::Removed => {
            vehicle_interactions::cancel_pending(event.actor.uuid);
            // The cart's journal handles its contents. Other removal paths
            // must not silently erase an authoritative archive.
            cart_inventory::unloaded(event.world, event.actor.uuid);
            clear_visuals(runtime, event.world, event.actor.uuid);
            let mut records = machine_cache();
            if records.remove(&key).is_some() && !write_machines(runtime, event.world, &records) {
                moddedmc_api::warn("siegeweapons: failed to persist removed weapon index cleanup");
            }
            true
        }
    }
}

fn place_weapon(ctx: &mut UseOnBlock<'_>) -> UseResult {
    if !matches!(
        ctx.item,
        CATAPULT_ITEM | BALLISTA_ITEM | TRANSPORT_CART_ITEM | SMALL_HORSE_CART_ITEM
    ) {
        return UseResult::Pass;
    }
    let Some(runtime) = RUNTIME.get().copied() else {
        return UseResult::Fail;
    };
    let Some(player) = ctx.player else {
        return UseResult::Fail;
    };
    let Some((mut hit, _)) = placement_position(ctx.position, ctx.hit) else {
        return UseResult::Fail;
    };
    if matches!(
        ctx.item,
        CATAPULT_ITEM | BALLISTA_ITEM | SMALL_HORSE_CART_ITEM
    ) && let Some(mut eye) = player.view().map(|view| view.position)
        && let Some(height) = player.eye_height()
    {
        eye[1] += height;
        hit = nearest_fluid(runtime, ctx.world, eye, hit).unwrap_or(hit);
    }
    if !place_vehicle(
        runtime,
        ctx.world,
        player,
        ctx.item,
        &mut ctx.stack,
        ctx.creative,
        hit,
    ) {
        return UseResult::Fail;
    }
    ctx.action_bar("Siege vehicle placed. Right-click it to mount or attach a horse.");
    UseResult::Consume
}

fn nearest_fluid(
    runtime: Runtime,
    world: World<'_>,
    from: [f64; 3],
    to: [f64; 3],
) -> Option<[f64; 3]> {
    // Item use has a short, bounded reach; inspect only the swept cell box.
    if !from.iter().chain(&to).all(|v| v.is_finite()) || squared_distance(from, to) > 64.0 {
        return None;
    }
    let min: [i32; 3] = std::array::from_fn(|i| from[i].min(to[i]).floor() as i32);
    let max: [i32; 3] = std::array::from_fn(|i| from[i].max(to[i]).floor() as i32);
    let mut closest = squared_distance(from, to);
    let mut hit = None;
    for x in min[0]..=max[0] {
        for y in min[1]..=max[1] {
            for z in min[2]..=max[2] {
                let Some(point) = runtime.apis.fluid.clip(world, Pos { x, y, z }, from, to) else {
                    continue;
                };
                let distance = squared_distance(from, point);
                if distance < closest {
                    hit = Some(point);
                    closest = distance;
                }
            }
        }
    }
    hit
}

fn item_placement_hit(runtime: Runtime, world: World<'_>, player: Entity<'_>) -> Option<[f64; 3]> {
    let view = player.view()?;
    let mut eye = view.position;
    eye[1] += player.eye_height()?;
    let yaw = f64::from(view.yaw).to_radians();
    let pitch = f64::from(view.pitch).to_radians();
    // 1.20.1 Item.getPlayerPOVHitResult uses the player's block reach.
    let reach = player
        .attribute_value("minecraft:block_interaction_range")
        .unwrap_or(5.0)
        .clamp(0.0, 8.0);
    let end = [
        eye[0] - yaw.sin() * pitch.cos() * reach,
        eye[1] - pitch.sin() * reach,
        eye[2] + yaw.cos() * pitch.cos() * reach,
    ];
    let outline = world.outline(eye, end)?;
    nearest_fluid(runtime, world, eye, outline.location.0)
        .or_else(|| outline.hit.then_some(outline.location.0))
}

fn place_vehicle(
    runtime: Runtime,
    world: World<'_>,
    player: Entity<'_>,
    item: &str,
    stack: &mut Stack<'_>,
    creative: bool,
    hit: [f64; 3],
) -> bool {
    let placement = match item {
        CATAPULT_ITEM => {
            let (width, height) = WeaponKind::Catapult.dimensions();
            (Some(WeaponKind::Catapult), None, width, height)
        }
        BALLISTA_ITEM => {
            let (width, height) = WeaponKind::Ballista.dimensions();
            (Some(WeaponKind::Ballista), None, width, height)
        }
        TRANSPORT_CART_ITEM => (None, Some(CartKind::Transport), 3.0, 3.0),
        SMALL_HORSE_CART_ITEM => (None, Some(CartKind::SmallHorse), 2.5, 1.5),
        _ => return false,
    };
    let Some(owner) = runtime.apis.mobs.uuid(player) else {
        return false;
    };
    if stack.count() == 0 || !player.may_build() {
        return false;
    }
    let Some(view) = player.view() else {
        return false;
    };
    let position = [hit[0], hit[1] + 1.0, hit[2]];
    let actor_data = if let Some(kind) = placement.0 {
        // Both release placement items deploy a drawn weapon rotated 90 degrees.
        Machine::new_configured(kind, owner, view.yaw + 90.0, config::get()).map(ActorData::Machine)
    } else {
        placement
            .1
            .and_then(|kind| Cart::new(kind, owner, view.yaw + 90.0))
            .map(ActorData::Cart)
    };
    let Some(actor_data) = actor_data else {
        return false;
    };
    let Some(data) = encode_actor(&actor_data) else {
        return false;
    };
    let uuid = new_actor_uuid();
    let key = uuid_key(&uuid);
    if let ActorData::Machine(machine) = &actor_data {
        let mut cache = machine_cache();
        let mut records = cache.clone();
        records.extend(read_machines(runtime, world));
        if records.len() >= MAX_MACHINES {
            return false;
        }
        let dimension = world
            .dimension_id()
            .unwrap_or("minecraft:overworld")
            .to_owned();
        records.insert(
            key.clone(),
            MachineRecord {
                dimension,
                position,
                machine: machine.clone(),
            },
        );
        if !write_machines(runtime, world, &records) {
            return false;
        }
        *cache = records;
    }
    let spawn = Spawn {
        uuid,
        position,
        width: placement.2,
        height: placement.3,
        physics: true,
        data: &data,
    };
    if !runtime
        .apis
        .actors
        .spawn(&world, runtime.actor_kind, &spawn)
    {
        if matches!(actor_data, ActorData::Machine(_)) {
            let mut records = machine_cache();
            records.remove(&key);
            let _ = write_machines(runtime, world, &records);
        }
        return false;
    }
    if !creative {
        stack.shrink(1);
    }
    let _ = runtime.apis.effects.emit_game_event(
        world,
        "minecraft:entity_place",
        hit,
        Some(player.id()),
    );
    true
}

/// The release uses the ray's actual block hit, offset one block upward,
/// rather than the center of the clicked block or the selected face.
fn placement_position(block: Pos, local: [f32; 3]) -> Option<([f64; 3], [f64; 3])> {
    if !local.iter().all(|v| (0.0..=1.0).contains(v)) {
        return None;
    }
    let hit = [
        f64::from(block.x) + f64::from(local[0]),
        f64::from(block.y) + f64::from(local[1]),
        f64::from(block.z) + f64::from(local[2]),
    ];
    Some((hit, [hit[0], hit[1] + 1.0, hit[2]]))
}

fn use_cart_actor(runtime: Runtime, event: Event<'_>, cart: &mut Cart) {
    let Some(player) = event.player else { return };
    let Some(flags) =
        player.with_entity_context(|_, rider| runtime.apis.mobs.player_input(rider).unwrap_or(0))
    else {
        return;
    };
    let passengers = runtime.apis.mobs.passengers(event.actor.entity);
    let horse = passengers
        .iter()
        .filter(|&&id| event.actor.passenger_seat(id) == Some(1))
        .find_map(|id| {
            runtime
                .apis
                .entities
                .with_entity(event.world, *id, |entity| {
                    is_horse_type(entity.type_id()).then_some(entity.id())
                })
                .flatten()
        });
    if flags & PLAYER_INPUT_SNEAK != 0 {
        if cart.kind != CartKind::SmallHorse {
            // The release's transport cart has no inventory GUI.
            return;
        }
        if let Some(horse) = horse {
            let detached = runtime
                .apis
                .entities
                .with_entity(event.world, horse, |entity| {
                    vehicle_interactions::detach_horse(event.actor, entity)
                })
                .unwrap_or(false);
            if !detached {
                return;
            }
            let _ = cart.set_horse_attached(false);
            cart.steering = 0.0;
            player.action_bar("Horse detached from the cart.");
            if let Some(data) = encode_actor(&ActorData::Cart(cart.clone())) {
                let _ = event.actor.set_data(&data);
            }
            return;
        }
        cart_inventory::loaded(event.world, event.actor.uuid);
        if !cart_inventory::open(runtime, event.world, event.actor.uuid, &player) {
            player.action_bar("Cart inventory is unavailable.");
        }
        return;
    }
    if cart.kind == CartKind::SmallHorse
        && horse.is_none()
        && let (Some(view), Some(body)) = (event.actor.entity.view(), event.actor.entity.body())
    {
        let min = body.min.map(|axis| axis - 3.5);
        let max = body.max.map(|axis| axis + 3.5);
        let nearest = runtime
            .apis
            .entities
            .entities_matching(
                event.world,
                min,
                max,
                event.actor.entity.id(),
                ENTITY_NO_PHYSICS | ENTITY_PUSH_IGNORED,
            )
            .into_iter()
            .filter_map(|id| {
                runtime
                    .apis
                    .entities
                    .with_entity(event.world, id, |entity| {
                        if !is_horse_type(entity.type_id())
                            || entity.flags() & ENTITY_ALIVE == 0
                            || entity.vehicle().is_some()
                            || !runtime.apis.mobs.passengers(entity).is_empty()
                        {
                            return None;
                        }
                        let position = entity.view()?.position;
                        let distance = (0..3)
                            .map(|axis| (position[axis] - view.position[axis]).powi(2))
                            .sum::<f64>();
                        Some((id, distance))
                    })
                    .flatten()
            })
            .min_by(|left, right| left.1.total_cmp(&right.1));
        if let Some((horse_id, _)) = nearest {
            let attached = runtime
                .apis
                .entities
                .with_entity(event.world, horse_id, |horse| {
                    event.actor.mount_seat(horse, 1, false)
                })
                .unwrap_or(false);
            if attached {
                let _ = cart.set_horse_attached(true);
                if let Some(data) = encode_actor(&ActorData::Cart(cart.clone())) {
                    let _ = event.actor.set_data(&data);
                }
                player.action_bar("Horse attached. Right-click again to drive the cart.");
                return;
            }
        }
    }
    if passengers
        .iter()
        .any(|&id| event.actor.passenger_seat(id) == Some(0))
    {
        return;
    }
    let mounted = player
        .with_entity_context(|_, rider| vehicle_interactions::mount(event.actor, rider, 0))
        .unwrap_or(false);
    if mounted {
        player.action_bar("Mounted. W/S accelerates and brakes; A/D steers.");
    }
}

fn is_horse_type(kind: &str) -> bool {
    matches!(
        kind,
        "minecraft:horse"
            | "minecraft:donkey"
            | "minecraft:mule"
            | "minecraft:skeleton_horse"
            | "minecraft:zombie_horse"
    )
}

fn use_siege_item(ctx: &mut ItemUse<'_>) -> ItemUseResult {
    if ctx.phase != ItemUsePhase::Start {
        return ItemUseResult::Handled;
    }
    let Some(runtime) = RUNTIME.get().copied() else {
        return ItemUseResult::Handled;
    };
    if ctx.item == BALLISTA_BOLT {
        return vehicle_interactions::load_mounted_bolt(ctx, runtime);
    }
    if matches!(
        ctx.item,
        CATAPULT_ITEM | BALLISTA_ITEM | SMALL_HORSE_CART_ITEM
    ) && let Some(player) = ctx.player
        && let Some(hit) = item_placement_hit(runtime, ctx.world, player)
        && place_vehicle(
            runtime,
            ctx.world,
            player,
            ctx.item,
            &mut ctx.stack,
            ctx.creative,
            hit,
        )
    {
        ctx.action_bar("Siege vehicle placed. Right-click it to mount or attach a horse.");
        return ItemUseResult::Handled;
    }
    ItemUseResult::Pass
}

fn squared_distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

fn horse_gallop_due(speed: f32, age: i32) -> bool {
    let speed = speed.abs();
    speed > 0.005 && (age as u32).is_multiple_of(((22.0 - speed * 80.0) as u32).max(8))
}

fn play_sound(runtime: Runtime, world: World<'_>, position: [f64; 3], sound: &str, volume: f32) {
    let pitch = rand::random_range(0.8..1.2);
    let pitch = if matches!(
        sound,
        "siegeweapons:ballista_shot" | "siegeweapons:ballista_loaded"
    ) {
        1.0 / pitch
    } else {
        pitch
    };
    let _ = runtime.apis.effects.play_sound(
        world,
        position,
        sound,
        moddedmc_api::abi::SOUND_NEUTRAL,
        volume,
        pitch,
    );
}

struct VisualPart {
    state: u32,
    translation: [f32; 3],
    rotation: [f32; 4],
    scale: [f32; 3],
}

fn draw_machine(
    runtime: Runtime,
    world: World<'_>,
    uuid: [u8; 16],
    position: [f64; 3],
    machine: &Machine,
) {
    let planks = runtime.apis.content.state("minecraft:oak_planks");
    let log = runtime.apis.content.state("minecraft:oak_log");
    let Some(planks) = planks else { return };
    let Some(log) = log else { return };
    let stone = runtime
        .apis
        .content
        .state("minecraft:stone")
        .unwrap_or(planks);
    let yaw = yaw_quaternion(machine.yaw);
    let mut parts = Vec::with_capacity(5);
    let angle;
    match &machine.weapon {
        physics::Weapon::Catapult {
            angle: arm_angle,
            ammunition,
            ..
        } => {
            angle = *arm_angle;
            let ammo_state =
                (*ammunition).map_or(stone, |ammo| ammunition_state(runtime, ammo, stone));
            parts.push(VisualPart {
                state: planks,
                translation: [0.0, -0.55, 0.0],
                rotation: yaw,
                scale: [1.6, 0.35, 2.0],
            });
            parts.push(VisualPart {
                state: log,
                translation: [-0.8, -0.35, 0.0],
                rotation: yaw,
                scale: [0.25, 0.7, 0.25],
            });
            parts.push(VisualPart {
                state: log,
                translation: [0.8, -0.35, 0.0],
                rotation: yaw,
                scale: [0.25, 0.7, 0.25],
            });
            parts.push(VisualPart {
                state: log,
                translation: [0.0, 0.25, 0.25],
                rotation: yaw_pitch_quaternion(machine.yaw, arm_angle.to_degrees()),
                scale: [0.22, 1.6, 0.22],
            });
            parts.push(VisualPart {
                state: ammo_state,
                translation: [0.0, 1.0, 0.55],
                rotation: yaw,
                scale: if ammunition.is_some() {
                    [0.5, 0.25, 0.5]
                } else {
                    [0.001, 0.001, 0.001]
                },
            });
        }
        physics::Weapon::Ballista { ammunition, .. } => {
            angle = machine.pitch;
            let iron_bars = runtime
                .apis
                .content
                .state("minecraft:iron_bars")
                .unwrap_or(log);
            let bolt = (*ammunition).map_or(stone, |ammo| ammunition_state(runtime, ammo, stone));
            parts.push(VisualPart {
                state: planks,
                translation: [0.0, -0.55, 0.0],
                rotation: yaw,
                scale: [1.2, 0.35, 1.8],
            });
            parts.push(VisualPart {
                state: log,
                translation: [0.0, 0.1, 0.0],
                rotation: yaw_pitch_quaternion(machine.yaw, machine.pitch),
                scale: [0.22, 0.25, 1.5],
            });
            parts.push(VisualPart {
                state: iron_bars,
                translation: [-0.48, 0.3, 0.55],
                rotation: yaw,
                scale: [0.12, 0.7, 0.12],
            });
            parts.push(VisualPart {
                state: iron_bars,
                translation: [0.48, 0.3, 0.55],
                rotation: yaw,
                scale: [0.12, 0.7, 0.12],
            });
            parts.push(VisualPart {
                state: bolt,
                translation: [0.0, 0.3, 0.85],
                rotation: yaw_pitch_quaternion(machine.yaw, machine.pitch),
                scale: if ammunition.is_some() {
                    [0.1, 0.1, 0.5]
                } else {
                    [0.001, 0.001, 0.001]
                },
            });
        }
    }
    update_visuals(
        runtime,
        world,
        uuid,
        position,
        (machine.yaw, machine.pitch, angle),
        parts,
    );
}

fn draw_projectile(runtime: Runtime, world: World<'_>, uuid: [u8; 16], projectile: &Projectile) {
    let fallback = runtime.apis.content.state("minecraft:stone");
    let Some(fallback) = fallback else { return };
    let state = ammunition_state(runtime, projectile.ammunition, fallback);
    let yaw = projectile.velocity[0]
        .atan2(projectile.velocity[2])
        .to_degrees() as f32;
    let horizontal = projectile.velocity[0].hypot(projectile.velocity[2]);
    let pitch = (-projectile.velocity[1]).atan2(horizontal).to_degrees() as f32;
    let scale = if projectile.ammunition == Ammunition::BallistaBolt {
        [0.1, 0.1, 0.5]
    } else {
        [0.24, 0.24, 0.24]
    };
    update_visuals(
        runtime,
        world,
        uuid,
        projectile.position,
        (yaw, pitch, 0.0),
        vec![VisualPart {
            state,
            translation: [0.0; 3],
            rotation: yaw_pitch_quaternion(yaw, pitch),
            scale,
        }],
    );
}

fn draw_cart(runtime: Runtime, world: World<'_>, uuid: [u8; 16], position: [f64; 3], cart: &Cart) {
    let Some(planks) = runtime.apis.content.state("minecraft:oak_planks") else {
        return;
    };
    let Some(log) = runtime.apis.content.state("minecraft:oak_log") else {
        return;
    };
    let iron = runtime
        .apis
        .content
        .state("minecraft:iron_block")
        .unwrap_or(log);
    let yaw = yaw_quaternion(cart.yaw);
    let mut parts = vec![
        VisualPart {
            state: planks,
            translation: [0.0, -0.35, 0.0],
            rotation: yaw,
            scale: if cart.kind == CartKind::Transport {
                [1.2, 0.35, 1.8]
            } else {
                [1.1, 0.35, 1.6]
            },
        },
        VisualPart {
            state: log,
            translation: [-0.55, -0.15, -0.55],
            rotation: yaw,
            scale: [0.2, 0.35, 0.2],
        },
        VisualPart {
            state: log,
            translation: [0.55, -0.15, -0.55],
            rotation: yaw,
            scale: [0.2, 0.35, 0.2],
        },
        VisualPart {
            state: log,
            translation: [-0.55, -0.15, 0.55],
            rotation: yaw,
            scale: [0.2, 0.35, 0.2],
        },
        VisualPart {
            state: log,
            translation: [0.55, -0.15, 0.55],
            rotation: yaw,
            scale: [0.2, 0.35, 0.2],
        },
    ];
    if cart.kind == CartKind::SmallHorse {
        parts.push(VisualPart {
            state: iron,
            translation: [0.0, 0.0, 1.0],
            rotation: yaw,
            scale: [0.16, 0.16, 1.1],
        });
    }
    update_visuals(
        runtime,
        world,
        uuid,
        position,
        (cart.yaw, 0.0, cart.steering),
        parts,
    );
}

fn ammunition_state(runtime: Runtime, ammunition: Ammunition, fallback: u32) -> u32 {
    let block = match ammunition {
        Ammunition::Cobble => "minecraft:cobblestone",
        Ammunition::Cluster => "minecraft:gravel",
        Ammunition::FirePot => "minecraft:fire",
        Ammunition::ExplosivePot => "minecraft:tnt",
        Ammunition::BallistaBolt => "minecraft:iron_block",
    };
    runtime.apis.content.state(block).unwrap_or(fallback)
}

fn yaw_quaternion(yaw: f32) -> [f32; 4] {
    let half = yaw.to_radians() * 0.5;
    [0.0, half.sin(), 0.0, half.cos()]
}

fn yaw_pitch_quaternion(yaw: f32, pitch: f32) -> [f32; 4] {
    let yaw_half = yaw.to_radians() * 0.5;
    let pitch_half = pitch.to_radians() * 0.5;
    let (sy, cy) = yaw_half.sin_cos();
    let (sp, cp) = pitch_half.sin_cos();
    [cy * sp, sy * cp, -sy * sp, cy * cp]
}

fn update_visuals(
    runtime: Runtime,
    world: World<'_>,
    uuid: [u8; 16],
    position: [f64; 3],
    (yaw, pitch, angle): (f32, f32, f32),
    parts: Vec<VisualPart>,
) {
    let mut visuals = VISUALS
        .get_or_init(|| Mutex::new(BTreeMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if visuals.len() >= MAX_ACTIVE_VISUALS && !visuals.contains_key(&uuid) {
        return;
    }
    let visual = visuals.entry(uuid).or_insert_with(|| VisualSet {
        ids: vec![0; parts.len()],
        states: vec![0; parts.len()],
        position: [f64::NAN; 3],
        yaw: f32::NAN,
        pitch: f32::NAN,
        angle: f32::NAN,
    });
    if visual.ids.len() != parts.len() {
        visual.ids.resize(parts.len(), 0);
        visual.states.resize(parts.len(), 0);
    }
    let changed = visual.position != position
        || visual.yaw != yaw
        || visual.pitch != pitch
        || visual.angle != angle
        || parts
            .iter()
            .enumerate()
            .any(|(index, part)| visual.states[index] != part.state || visual.ids[index] == 0);
    if !changed {
        return;
    }
    for (index, part) in parts.into_iter().enumerate() {
        let display = BlockDisplay {
            position,
            translation: part.translation,
            rotation: part.rotation,
            scale: part.scale,
            transform_interpolation: 2,
            position_interpolation: 2,
            brightness: -1,
        };
        let id = visual.ids[index];
        if id != 0 {
            if visual.states[index] != part.state {
                let _ = runtime.apis.displays.set_state(world, id, part.state);
            }
            if runtime.apis.displays.update(world, id, &display) {
                visual.states[index] = part.state;
                continue;
            }
        }
        if let Some(id) = runtime.apis.displays.spawn(world, part.state, &display) {
            visual.ids[index] = id;
            visual.states[index] = part.state;
        }
    }
    visual.position = position;
    visual.yaw = yaw;
    visual.pitch = pitch;
    visual.angle = angle;
}

fn clear_visuals(runtime: Runtime, world: World<'_>, uuid: [u8; 16]) {
    let visual = VISUALS
        .get_or_init(|| Mutex::new(BTreeMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&uuid);
    if let Some(visual) = visual {
        for id in visual.ids.into_iter().filter(|id| *id != 0) {
            runtime.apis.displays.remove(world, id);
        }
    }
}

fn is_water_fluid(id: &str) -> bool {
    matches!(id, "minecraft:water" | "minecraft:flowing_water")
}

/// Match the fluid contact test against the slightly inset entity body, not
/// the block containing its origin. A partially filled water cell only counts
/// when its actual surface reaches the bottom of the body.
fn projectile_water_contact(
    position: [f64; 3],
    size: f32,
    mut water_height: impl FnMut(Pos) -> Option<f32>,
) -> bool {
    let half = f64::from(size) / 2.0;
    let min = [
        position[0] - half + 0.001,
        position[1] + 0.001,
        position[2] - half + 0.001,
    ];
    let max = [
        position[0] + half - 0.001,
        position[1] + f64::from(size) - 0.001,
        position[2] + half - 0.001,
    ];
    let low = min.map(|v| v.floor() as i32);
    let high = max.map(|v| v.ceil() as i32);
    for x in low[0]..high[0] {
        for y in low[1]..high[1] {
            for z in low[2]..high[2] {
                if water_height(Pos { x, y, z }).is_some_and(|height| {
                    height > 0.0 && f64::from(y) + f64::from(height) >= min[1]
                }) {
                    return true;
                }
            }
        }
    }
    false
}

// A mounted target is checked through its controller; an unmounted target
// is checked directly only when the causing entity is living.
#[derive(Clone, Copy)]
enum ControllerSelection {
    FirstPassenger,
    DriverSeat { player_only: bool },
}

fn can_drive_seat(kind: u8, player_only: bool) -> bool {
    if player_only {
        kind & ENTITY_PLAYER != 0
    } else {
        kind & (ENTITY_LIVING | ENTITY_PLAYER) != 0
    }
}

fn team_check_target(
    owner_living: bool,
    target: i32,
    passengers: &[i32],
    selection: ControllerSelection,
    mut seat: impl FnMut(i32) -> Option<usize>,
    mut kind: impl FnMut(i32) -> u8,
) -> Option<i32> {
    if passengers.is_empty() {
        return owner_living.then_some(target);
    }
    match selection {
        ControllerSelection::FirstPassenger => passengers
            .first()
            .copied()
            .filter(|&id| can_drive_seat(kind(id), false)),
        ControllerSelection::DriverSeat { player_only } => passengers
            .iter()
            .copied()
            .find(|&id| seat(id) == Some(0) && can_drive_seat(kind(id), player_only)),
    }
}

fn projectile_team_allows(runtime: Runtime, world: World<'_>, owner: i32, target: i32) -> bool {
    let entities = runtime.apis.entities;
    let owner_living = entities
        .with_entity(world, owner, |entity| {
            entity
                .view()
                .is_some_and(|view| view.kind & (ENTITY_LIVING | ENTITY_PLAYER) != 0)
        })
        .unwrap_or(false);
    let checked = entities
        .with_entity(world, target, |entity| {
            let passengers = runtime.apis.mobs.passengers(entity);
            let selection = if passengers.is_empty() {
                ControllerSelection::FirstPassenger
            } else {
                match runtime
                    .apis
                    .actors
                    .data(entity)
                    .filter(|bytes| bytes.len() <= 16 * 1024)
                    .and_then(|bytes| serde_json::from_slice::<ActorData>(&bytes).ok())
                {
                    Some(ActorData::Machine(_)) => {
                        ControllerSelection::DriverSeat { player_only: false }
                    }
                    Some(ActorData::Cart(cart)) => ControllerSelection::DriverSeat {
                        player_only: cart.kind == CartKind::SmallHorse,
                    },
                    _ => ControllerSelection::FirstPassenger,
                }
            };
            team_check_target(
                owner_living,
                target,
                &passengers,
                selection,
                |id| runtime.apis.actors.passenger_seat(entity, id),
                |id| {
                    entities
                        .with_entity(world, id, |rider| rider.view().map_or(0, |view| view.kind))
                        .unwrap_or(0)
                },
            )
        })
        .flatten();
    // The release checks the owner's scoreboard team against the actual
    // target (or its controlling passenger). Generic mob alliances alone
    // must not confer immunity to a projectile.
    checked.is_none_or(|id| runtime.apis.effects.teams_allow_damage(world, owner, id))
}

fn tick_projectile(
    runtime: Runtime,
    world: World<'_>,
    actor: native_entity::Actor<'_>,
    projectile: &mut Projectile,
) -> bool {
    if projectile.age >= MAX_PROJECTILE_AGE {
        actor.entity.discard();
        return false;
    }
    if let Some(embedded) = projectile.embedded.as_ref() {
        let [x, y, z] = embedded.block;
        let Some(shape) = world.collision_shape(Pos { x, y, z }) else {
            return true;
        };
        let local =
            std::array::from_fn::<_, 3, _>(|i| embedded.impact[i] - f64::from(embedded.block[i]));
        let supported = shape.iter().any(|bounds| {
            (0..3).all(|i| local[i] >= bounds.min[i] - 1e-7 && local[i] <= bounds.max[i] + 1e-7)
        });
        if !projectile.tick_embedded(supported)
            || (supported
                && projectile.allows_pickup()
                && recover_bolt(runtime, world, actor, projectile))
        {
            actor.entity.discard();
            return false;
        }
        if let Some(data) = encode_actor(&ActorData::Projectile(projectile.clone())) {
            let _ = actor.set_data(&data);
        }
        return true;
    }
    let previous = projectile.position;
    let incoming = projectile.velocity;
    let causing = runtime
        .apis
        .mobs
        .by_uuid(world, &projectile.causing_owner());
    if projectile.age == 0 {
        let _ = runtime.apis.effects.emit_game_event(
            world,
            "minecraft:projectile_shoot",
            previous,
            causing,
        );
    }
    if !projectile.left_owner {
        let (min, max) = projectile.owner_clearance_bounds();
        projectile.left_owner =
            runtime
                .apis
                .effects
                .projectile_left_owner(world, causing.unwrap_or(-1), min, max);
    }
    let speed = projectile
        .velocity
        .iter()
        .map(|v| v * v)
        .sum::<f64>()
        .sqrt();
    let in_water =
        projectile_water_contact(previous, projectile.ammunition.projectile_size(), |pos| {
            world
                .fluid_id(pos)
                .as_deref()
                .is_some_and(is_water_fluid)
                .then(|| runtime.apis.fluid.heights(world, pos))
                .flatten()
                .map(|heights| heights.height)
        });
    if !projectile.advance(in_water) {
        actor.entity.discard();
        return false;
    }
    if projectile.first_splash(in_water) {
        let _ = runtime.apis.effects.play_sound(
            world,
            projectile.position,
            "minecraft:entity.generic.splash",
            moddedmc_api::abi::SOUND_BLOCKS,
            3.3,
            rand::random_range(0.8..1.2),
        );
    }
    let end = projectile.position;
    let mut block = block_hit(world, previous, end);
    let block_t = block.map_or(f64::INFINITY, |contact| contact.fraction);
    let size = f64::from(projectile.ammunition.projectile_size());
    let half = size / 2.0;
    let min = [
        previous[0].min(end[0]) - half - 1.0,
        previous[1].min(end[1]) - 1.0,
        previous[2].min(end[2]) - half - 1.0,
    ];
    let max = [
        previous[0].max(end[0]) + half + 1.0,
        previous[1].max(end[1]) + size + 1.0,
        previous[2].max(end[2]) + half + 1.0,
    ];
    let ids = runtime.apis.entities.entities_matching(
        world,
        min,
        max,
        actor.entity.id(),
        ENTITY_NO_PHYSICS,
    );
    let mut hits = Vec::new();
    for id in ids {
        if let Some(Some((t, target_id))) = runtime.apis.entities.with_entity(world, id, |target| {
            if target.flags() & ENTITY_ALIVE == 0 {
                return None;
            }
            if !runtime.apis.effects.projectile_can_hit(
                world,
                causing.unwrap_or(-1),
                id,
                projectile.left_owner,
            ) {
                return None;
            }
            let target_id = runtime
                .apis
                .mobs
                .uuid(target)
                .unwrap_or_else(|| (target.id() as u128).to_le_bytes());
            let body = target.body()?;
            let t = target_hit(
                projectile,
                target_id,
                target.type_id() == "minecraft:interaction",
                previous,
                end,
                body,
                block_t,
            )?;
            Some((t, target_id))
        }) {
            hits.push((t, target_id, id));
        }
    }
    order_projectile_contacts(projectile.ammunition, &mut hits, &mut block);
    for (fraction, target_id, target_entity) in hits {
        // Both release entity-hit overrides return early when their owner
        // cannot be resolved. This also applies to nonliving siege targets.
        let Some(shooter) = causing else { break };
        let damage_type = if projectile.ammunition == Ammunition::BallistaBolt {
            "minecraft:arrow"
        } else {
            "minecraft:mob_projectile"
        };
        let hurt = runtime
            .apis
            .entities
            .with_entity(world, shooter, |owner| {
                runtime
                    .apis
                    .entities
                    .with_entity(world, target_entity, |target| {
                        let allowed =
                            projectile_team_allows(runtime, world, shooter, target_entity);
                        projectile_contact_damage(projectile.ammunition, allowed, || {
                            if projectile.ammunition != Ammunition::BallistaBolt
                                && owner.view().is_some_and(|view| {
                                    view.kind & (ENTITY_LIVING | ENTITY_PLAYER) != 0
                                })
                                && runtime.apis.mobs.passengers(target).is_empty()
                            {
                                let _ = runtime.apis.effects.play_sound(
                                    world,
                                    [previous[0], previous[1] + 4.0, previous[2]],
                                    "minecraft:entity.generic.explode",
                                    moddedmc_api::abi::SOUND_NEUTRAL,
                                    3.3,
                                    rand::random_range(0.8..1.2),
                                );
                            }
                            let accepted = runtime.apis.mobs.hurt_from(
                                target,
                                actor.entity,
                                owner,
                                damage_type,
                                projectile.impact_damage(speed),
                            );
                            if accepted == Some(true)
                                && projectile.ammunition == Ammunition::BallistaBolt
                                && let Some(view) = target.view()
                                && view.kind & (ENTITY_LIVING | ENTITY_PLAYER) != 0
                                && let Some(motion) = bolt_knockback(
                                    view.motion,
                                    incoming,
                                    target
                                        .attribute_value("minecraft:knockback_resistance")
                                        .unwrap_or(0.0),
                                )
                            {
                                let _ = target.change(&moddedmc_api::abi::EntityChange {
                                    mask: moddedmc_api::abi::SET_MOTION,
                                    motion,
                                    ..Default::default()
                                });
                            }
                            accepted
                        })
                    })
                    .flatten()
            })
            .flatten();
        if hurt == Some(false) && projectile.ammunition == Ammunition::BallistaBolt {
            if !projectile.bounce(previous, incoming, fraction) {
                if projectile.allows_pickup()
                    && let Some(stack) = bolt_stack()
                {
                    let _ = runtime
                        .apis
                        .stacks
                        .spawn(world, projectile.position, [0.0; 3], &stack);
                }
                actor.entity.discard();
                return false;
            }
            actor.entity.set_position(projectile.position);
            if let Some(data) = encode_actor(&ActorData::Projectile(projectile.clone())) {
                let _ = actor.set_data(&data);
            }
            return true;
        }
        if hurt.is_some() {
            let impact = std::array::from_fn(|i| previous[i] + (end[i] - previous[i]) * fraction);
            let _ = runtime.apis.effects.emit_game_event(
                world,
                "minecraft:projectile_land",
                impact,
                Some(actor.entity.id()),
            );
        }
        if !projectile.record_entity_contact(target_id, hurt) {
            continue;
        }
        if projectile.hit_count >= projectile.entity_hit_limit() {
            actor.entity.discard();
            return false;
        }
    }
    if let Some(contact) = block {
        if !contact.loaded {
            // Resolve the known prefix first, but never keep an expired
            // submerged shot alive merely because the remaining path is unloaded.
            if projectile.expires_after_sweep(in_water) {
                actor.entity.discard();
                return false;
            }
            projectile.defer_step(previous, incoming);
            if let Some(data) = encode_actor(&ActorData::Projectile(projectile.clone())) {
                let _ = actor.set_data(&data);
            }
            return true;
        }
        let hit = contact.position;
        let t = contact.fraction;
        let impact = std::array::from_fn(|i| previous[i] + (end[i] - previous[i]) * t);
        let _ = runtime.apis.effects.emit_game_event(
            world,
            "minecraft:projectile_land",
            impact,
            Some(actor.entity.id()),
        );
        if projectile.ammunition == Ammunition::BallistaBolt {
            projectile.embed([hit.x, hit.y, hit.z], impact, incoming);
            actor.entity.set_position(projectile.position);
            if let Some(data) = encode_actor(&ActorData::Projectile(projectile.clone())) {
                let _ = actor.set_data(&data);
            }
            return true;
        }
        projectile_impact(runtime, world, hit, previous, projectile, in_water);
        if let Some(sound) = catapult_impact_sound(projectile.ammunition) {
            let _ = runtime.apis.effects.play_sound(
                world,
                previous,
                sound,
                moddedmc_api::abi::SOUND_NEUTRAL,
                3.0,
                1.0 / rand::random_range(0.8..1.2),
            );
        }
        actor.entity.discard();
        return false;
    }
    if projectile.expires_after_sweep(in_water) {
        actor.entity.discard();
        return false;
    }
    actor.entity.set_position(projectile.position);
    if let Some(data) = encode_actor(&ActorData::Projectile(projectile.clone())) {
        let _ = actor.set_data(&data);
    }
    true
}

// Release bolts have vanilla Punch I. Apply the inherited arrow impulse only
// after an accepted living-entity hit, using the pre-impact horizontal heading.
fn bolt_knockback(motion: [f64; 3], incoming: [f64; 3], resistance: f64) -> Option<[f64; 3]> {
    let strength = 0.6 * (1.0 - resistance.clamp(0.0, 1.0));
    let horizontal = incoming[0].hypot(incoming[2]);
    if strength <= 0.0 || horizontal < 1e-4 {
        return None;
    }
    Some([
        motion[0] + incoming[0] / horizontal * strength,
        motion[1] + 0.1,
        motion[2] + incoming[2] / horizontal * strength,
    ])
}

#[test]
fn bolt_punch_respects_resistance_and_preserves_existing_motion() {
    let motion = bolt_knockback([0.2, -0.1, 0.4], [3.0, -8.0, 4.0], 0.5).unwrap();
    for (actual, expected) in motion.into_iter().zip([0.38, 0.0, 0.64]) {
        assert!((actual - expected).abs() < 1e-9);
    }
    assert!(bolt_knockback([0.0; 3], [3.0, 0.0, 4.0], 1.0).is_none());
    assert!(bolt_knockback([0.0; 3], [0.0, 4.0, 0.0], 0.0).is_none());
}

fn catapult_impact_sound(ammunition: Ammunition) -> Option<&'static str> {
    match ammunition {
        Ammunition::Cobble => Some("minecraft:block.stone.break"),
        Ammunition::Cluster => Some("minecraft:block.stone.hit"),
        Ammunition::FirePot | Ammunition::ExplosivePot => {
            Some("minecraft:block.decorated_pot.fall")
        }
        Ammunition::BallistaBolt => None,
    }
}

/// A protected ally rejects a bolt (which bounces), but catapult rounds
/// ignore the contact without consuming any damage or blast power.
fn projectile_contact_damage(
    ammunition: Ammunition,
    team_allowed: bool,
    hurt: impl FnOnce() -> Option<bool>,
) -> Option<bool> {
    if team_allowed {
        hurt()
    } else if ammunition == Ammunition::BallistaBolt {
        Some(false)
    } else {
        None
    }
}

fn bolt_stack() -> Option<Vec<u8>> {
    #[derive(Serialize)]
    struct BoltStack<'a> {
        id: &'a str,
        count: i32,
    }
    fastnbt::to_bytes(&BoltStack {
        id: BALLISTA_BOLT,
        count: 1,
    })
    .ok()
}

fn recover_bolt(
    runtime: Runtime,
    world: World<'_>,
    actor: native_entity::Actor<'_>,
    projectile: &Projectile,
) -> bool {
    let Some(stack) = bolt_stack() else {
        return false;
    };
    let Some(expected) = actor.data() else {
        return false;
    };
    let mut recovered = projectile.clone();
    recovered.recovered = true;
    let Some(replacement) = encode_actor(&ActorData::Projectile(recovered)) else {
        return false;
    };
    let min = projectile.position.map(|v| v - 0.25);
    let max = projectile.position.map(|v| v + 0.25);
    runtime
        .apis
        .entities
        .entities_matching(
            world,
            min,
            max,
            actor.entity.id(),
            ENTITY_NO_PHYSICS | ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .any(|id| {
            runtime
                .apis
                .entities
                .with_entity(world, id, |target| {
                    if !target
                        .view()
                        .is_some_and(|view| view.kind & ENTITY_PLAYER != 0)
                        || target.flags() & ENTITY_ALIVE == 0
                        || runtime.apis.mobs.game_mode(target) == Some(3)
                    {
                        return false;
                    }
                    // Credit the entire stack and checkpoint the consumed marker
                    // together. A restart before discard cannot award it twice.
                    runtime.apis.bolt_pickup.give_actor(
                        world,
                        target,
                        &stack,
                        actor.entity,
                        &actor.uuid,
                        &expected,
                        &replacement,
                    )
                })
                .unwrap_or(false)
        })
}

#[derive(Clone, Copy)]
struct BlockContact {
    position: Pos,
    fraction: f64,
    loaded: bool,
}

fn order_projectile_contacts(
    ammunition: Ammunition,
    hits: &mut Vec<(f64, [u8; 16], i32)>,
    block: &mut Option<BlockContact>,
) {
    // Collision order must depend on geometry, not host iteration order.
    hits.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    // AbstractCatapultProjectile invokes ProjectileUtil once per tick. Only
    // the nearest entity OR block receives that hit; arrow piercing has its
    // own repeated entity-hit path. Preserve an unloaded boundary for safety.
    if ammunition != Ammunition::BallistaBolt && !hits.is_empty() {
        hits.truncate(1);
        if block.is_some_and(|contact| contact.loaded) {
            *block = None;
        }
    }
}

fn block_hit(world: World<'_>, from: [f64; 3], to: [f64; 3]) -> Option<BlockContact> {
    let low: [i32; 3] = std::array::from_fn(|i| from[i].min(to[i]).floor() as i32);
    let high: [i32; 3] = std::array::from_fn(|i| from[i].max(to[i]).floor() as i32);
    let mut nearest: Option<BlockContact> = None;
    // Check only cells intersected by the segment; the bounding volume is bounded
    // by the validated projectile velocity. Test each actual shape analytically.
    for x in low[0]..=high[0] {
        for y in low[1]..=high[1] {
            for z in low[2]..=high[2] {
                let pos = Pos { x, y, z };
                let base = [f64::from(x), f64::from(y), f64::from(z)];
                let Some(cell_t) = segment_aabb_hit(from, to, base, base.map(|v| v + 1.0), 0.0)
                else {
                    continue;
                };
                if nearest.is_some_and(|contact| cell_t > contact.fraction) {
                    continue;
                }
                let shape = world.collision_shape(pos);
                let loaded = shape.is_some();
                let hit = match shape {
                    Some(shape) => shape
                        .iter()
                        .filter_map(|bounds| {
                            let min = std::array::from_fn(|i| base[i] + bounds.min[i]);
                            let max = std::array::from_fn(|i| base[i] + bounds.max[i]);
                            segment_aabb_hit(from, to, min, max, 0.0)
                        })
                        .min_by(f64::total_cmp),
                    None => Some(cell_t),
                };
                if let Some(t) = hit.filter(|t| {
                    nearest.is_none_or(|old| {
                        *t < old.fraction || (*t == old.fraction && loaded && !old.loaded)
                    })
                }) {
                    nearest = Some(BlockContact {
                        position: pos,
                        fraction: t,
                        loaded,
                    });
                }
            }
        }
    }
    nearest
}

fn projectile_impact(
    runtime: Runtime,
    world: World<'_>,
    position: Pos,
    previous: [f64; 3],
    projectile: &Projectile,
    in_water: bool,
) {
    block_impact_effects(
        projectile,
        previous,
        in_water,
        |radius| ignite_area(runtime, world, position, radius),
        |center, power, fire, owner| {
            let causing = runtime.apis.mobs.by_uuid(world, &owner);
            let _ = runtime
                .apis
                .effects
                .mob_explosion(world, center, power, fire, causing);
        },
    );
}

/// AbstractCatapultProjectile.java:74–94,166–189: resolve the hit before
/// moving, ignite around the struck block, then explode at the old position.
fn block_impact_effects(
    projectile: &Projectile,
    previous: [f64; 3],
    in_water: bool,
    ignite: impl FnOnce(u8),
    explode: impl FnOnce([f64; 3], f32, bool, [u8; 16]),
) {
    if in_water {
        return;
    }
    let fire = projectile.ammunition == Ammunition::FirePot;
    if fire {
        ignite(projectile.fire_radius);
    }
    // shortcut: the native MOB operation rejects zero power, unlike the
    // upstream explosion invocation; retain the no-blast behavior at zero.
    if projectile.blast_power > 0.0 {
        explode(
            previous,
            projectile.blast_power,
            fire,
            projectile.causing_owner(),
        );
    }
}

/// Return the same vanilla candle/campfire state with only its lit property changed.
fn lit_fire_target(selector: &str) -> Option<String> {
    let (name, properties) = selector.split_once('[')?;
    let name = name.strip_prefix("minecraft:")?;
    if !matches!(
        name,
        "campfire" | "soul_campfire" | "candle" | "candle_cake"
    ) && !name.ends_with("_candle")
        && !name.ends_with("_candle_cake")
    {
        return None;
    }
    let properties = properties.strip_suffix(']')?;
    if !properties.split(',').any(|p| p == "lit=false")
        || properties.split(',').any(|p| p == "waterlogged=true")
    {
        return None;
    }
    Some(selector.replace("lit=false", "lit=true"))
}

/// The release's floor branch is isAir() || BlockTags.SNOW, not the
/// generic material-replaceable property. Membership includes datapack tags.
fn floor_ignition_target(selector: &str, in_snow_tag: impl FnOnce(&str) -> bool) -> bool {
    let block = selector.split('[').next().unwrap_or(selector);
    matches!(
        block,
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    ) || in_snow_tag(block)
}

fn ignite_area(runtime: Runtime, world: World<'_>, center: Pos, radius: u8) {
    let Some(fire) = runtime.apis.content.state("minecraft:fire") else {
        return;
    };
    let air_states = ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"]
        .into_iter()
        .filter_map(|name| runtime.apis.content.state(name))
        .collect::<Vec<_>>();
    let radius = i32::from(radius);
    for dx in -radius..=radius {
        for dz in -radius..=radius {
            for dy in -3..=3 {
                let pos = Pos {
                    x: center.x + dx,
                    y: center.y + dy,
                    z: center.z + dz,
                };
                let mut state = [UNLOADED_STATE];
                if !world.read(&[pos], &mut state) || state[0] == UNLOADED_STATE {
                    continue;
                }
                let selector = runtime.apis.content.describe_state(state[0]);
                if selector.as_deref().and_then(lit_fire_target).is_some() {
                    let _ = runtime.apis.effects.ignite_at(world, pos, 1.0);
                    continue;
                }
                // Match the release's ordered adjacent placement search. Use
                // native survival and neighbor-shape checks, never collision
                // emptiness alone as permission to overwrite a block.
                for [x, y, z] in [
                    [0, -1, 0],
                    [0, 1, 0],
                    [0, 0, -1],
                    [0, 0, 1],
                    [-1, 0, 0],
                    [1, 0, 0],
                ] {
                    let adjacent = Pos {
                        x: pos.x + x,
                        y: pos.y + y,
                        z: pos.z + z,
                    };
                    let mut adjacent_state = [UNLOADED_STATE];
                    if !world.read(&[adjacent], &mut adjacent_state)
                        || !air_states.contains(&adjacent_state[0])
                    {
                        continue;
                    }
                    if runtime.apis.effects.ignite_at(world, adjacent, 2.0) {
                        break;
                    }
                }
                let below = Pos {
                    x: pos.x,
                    y: pos.y - 1,
                    z: pos.z,
                };
                if selector.as_deref().is_some_and(|selector| {
                    floor_ignition_target(selector, |id| {
                        runtime.apis.tags.contains("block", "minecraft:snow", id)
                    })
                }) && world
                    .block_movement_properties(pos)
                    .is_some_and(|properties| !properties.has_block_entity)
                    && world.fluid_id(pos).as_deref() == Some("minecraft:empty")
                    && world.block_solid_render(below) == Some(true)
                    && world.can_survive(pos, fire) == Some(true)
                {
                    // The separate floor branch writes default fire even
                    // when a snow-tagged state is not material-replaceable.
                    // Preserve a changed cell and publish the sound/event
                    // only for a successful exact loaded-state transition.
                    let point = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
                    if world.compare_transition(
                        moddedmc_api::abi::BlockUpdate {
                            position: pos,
                            state: fire,
                            flags: moddedmc_api::abi::UPDATE_ALL,
                        },
                        state[0],
                        Some(("minecraft:block_place", point, None)),
                    ) {
                        let _ = runtime.apis.effects.play_sound(
                            world,
                            point.map(|v| v + 0.5),
                            "minecraft:item.flintandsteel.use",
                            moddedmc_api::abi::SOUND_BLOCKS,
                            1.0,
                            rand::random_range(0.8..1.2),
                        );
                    }
                }
            }
        }
    }
}

fn target_hit(
    projectile: &Projectile,
    uuid: [u8; 16],
    actor: bool,
    from: [f64; 3],
    to: [f64; 3],
    body: moddedmc_api::abi::EntityBody,
    block_t: f64,
) -> Option<f64> {
    if projectile.is_launch_crew(uuid) || projectile.hit_entities.contains(&uuid) {
        return None;
    }
    let t = segment_aabb_hit(from, to, body.min, body.max, 0.15)?;
    // Legacy saved projectiles lack a launcher UUID; avoid hitting a vehicle
    // already surrounding the shot at the beginning of the sweep.
    (t < block_t && (!actor || t > 0.0 || projectile.source_machine.is_some())).then_some(t)
}

/// Return the first intersection fraction along the closed segment.
fn segment_aabb_hit(
    from: [f64; 3],
    to: [f64; 3],
    min: [f64; 3],
    max: [f64; 3],
    padding: f64,
) -> Option<f64> {
    let (mut enter, mut exit) = (0.0_f64, 1.0_f64);
    for i in 0..3 {
        let lo = min[i] - padding;
        let hi = max[i] + padding;
        let delta = to[i] - from[i];
        if delta == 0.0 {
            if from[i] < lo || from[i] > hi {
                return None;
            }
            continue;
        }
        let a = (lo - from[i]) / delta;
        let b = (hi - from[i]) / delta;
        enter = enter.max(a.min(b));
        exit = exit.min(a.max(b));
        if enter > exit {
            return None;
        }
    }
    Some(enter)
}

struct PreparedProjectile {
    shot: Shot,
    uuid: [u8; 16],
    data: Vec<u8>,
}

impl PreparedProjectile {
    fn spawn(&self) -> Spawn<'_> {
        Spawn {
            uuid: self.uuid,
            position: self.shot.origin,
            width: self.shot.ammunition.projectile_size(),
            height: self.shot.ammunition.projectile_size(),
            physics: false,
            data: &self.data,
        }
    }
}

fn prepare_projectile(
    shot: Shot,
    parent: [u8; 16],
    config: config::Config,
) -> Option<PreparedProjectile> {
    let mut projectile = Projectile::new_configured(shot, config)?;
    projectile.source_machine = Some(parent);
    Some(PreparedProjectile {
        shot,
        uuid: new_actor_uuid(),
        data: encode_actor(&ActorData::Projectile(projectile))?,
    })
}

/// Check the source payload and prepare every pellet before submitting the
/// single host decision. A partial or malformed batch cannot consume ammo.
fn prepare_launch(
    expected: &[u8],
    shots: &[Shot],
    parent: [u8; 16],
    config: config::Config,
) -> Option<Vec<PreparedProjectile>> {
    let ActorData::Machine(machine) = serde_json::from_slice(expected).ok()? else {
        return None;
    };
    if !machine.validate() || machine.health <= 0.0 {
        return None;
    }
    let ammunition = match machine.weapon {
        physics::Weapon::Catapult { ammunition, .. }
        | physics::Weapon::Ballista { ammunition, .. } => ammunition?,
    };
    if shots.len() != ammunition.pellets()
        || shots.iter().enumerate().any(|(index, shot)| {
            shot.ammunition != ammunition
                || usize::from(shot.pellet_index) != index
                || usize::from(shot.pellet_count) != shots.len()
        })
    {
        return None;
    }
    shots
        .iter()
        .map(|&shot| prepare_projectile(shot, parent, config))
        .collect()
}

fn publish_launch(
    runtime: Runtime,
    world: World<'_>,
    actor: native_entity::Actor<'_>,
    expected: &[u8],
    key: &str,
    record: &MachineRecord,
    shots: &[Shot],
) -> bool {
    let Some(prepared) = prepare_launch(expected, shots, actor.uuid, config::get()) else {
        return false;
    };
    let Some(replacement) = encode_actor(&ActorData::Machine(record.machine.clone())) else {
        return false;
    };
    let outputs: Vec<_> = prepared
        .iter()
        .map(|projectile| (runtime.actor_kind, projectile.spawn()))
        .collect();
    publish_machine_index(
        key,
        record,
        || runtime.apis.archives.read(world, runtime.machine_index),
        |before, after| {
            // The journal needs the current index on disk before it can
            // publish the spent round and every projectile together.
            if before.is_some_and(|bytes| {
                runtime
                    .apis
                    .saved
                    .commit(&world, runtime.machine_index, bytes)
                    != Some(true)
            }) {
                return false;
            }
            runtime.apis.actor_publication.compare_publish(
                world,
                actor.entity,
                actor.uuid,
                native_entity::PayloadEdit {
                    expected,
                    replacement: &replacement,
                },
                moddedmc_api::block_output::ArchiveEdit {
                    key: runtime.machine_index,
                    expected: before,
                    replacement: after,
                },
                &outputs,
            )
        },
    )
}

fn publish_machine_index(
    key: &str,
    record: &MachineRecord,
    read: impl FnOnce() -> Option<Option<Vec<u8>>>,
    publish: impl FnOnce(Option<&[u8]>, &[u8]) -> bool,
) -> bool {
    let mut cache = machine_cache();
    let Some(archive_before) = read() else {
        return false;
    };
    let mut records: BTreeMap<String, MachineRecord> = match archive_before.as_deref() {
        Some(bytes) if bytes.len() <= 4 * 1024 * 1024 => {
            let Ok(records) = serde_json::from_slice(bytes) else {
                return false;
            };
            records
        }
        Some(_) => return false,
        None => BTreeMap::new(),
    };
    if records
        .get(key)
        .is_some_and(|existing| existing.machine.revision >= record.machine.revision)
    {
        return false;
    }
    records.insert(key.to_owned(), record.clone());
    let Some(archive_after) = encode_machine_index(&records) else {
        return false;
    };
    if !publish(archive_before.as_deref(), &archive_after) {
        return false;
    }
    cache.insert(key.to_owned(), record.clone());
    true
}

fn spawn_projectile(runtime: Runtime, world: World<'_>, shot: Shot, parent: [u8; 16]) -> bool {
    let Some(projectile) = prepare_projectile(shot, parent, config::get()) else {
        return false;
    };
    runtime.apis.projectiles.spawn(
        world,
        projectile.shot.ammunition.projectile_id(),
        projectile.uuid,
        projectile.shot.origin,
        &projectile.data,
    )
}

fn read_machines(runtime: Runtime, world: World<'_>) -> BTreeMap<String, MachineRecord> {
    let Some(bytes) = runtime.apis.saved.read(&world, runtime.machine_index) else {
        return BTreeMap::new();
    };
    if bytes.len() > 4 * 1024 * 1024 {
        return BTreeMap::new();
    }
    let Ok(mut records) = serde_json::from_slice::<BTreeMap<String, MachineRecord>>(&bytes) else {
        return BTreeMap::new();
    };
    records.retain(|key, record| {
        key.len() == 32
            && key.bytes().all(|byte| byte.is_ascii_hexdigit())
            && !record.dimension.is_empty()
            && record.dimension.len() <= 128
            && record.position.iter().all(|value| value.is_finite())
            && record.machine.validate()
    });
    while records.len() > MAX_MACHINES {
        let Some(key) = records.keys().next_back().cloned() else {
            break;
        };
        records.remove(&key);
    }
    records
}

fn machine_cache() -> MutexGuard<'static, BTreeMap<String, MachineRecord>> {
    MACHINE_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn cache_get(key: &str) -> Option<MachineRecord> {
    machine_cache().get(key).cloned()
}

fn cache_machine(
    runtime: Runtime,
    world: World<'_>,
    key: String,
    record: MachineRecord,
    persist: bool,
) -> bool {
    let mut records = machine_cache();
    records.insert(key, record);
    !persist || write_machines(runtime, world, &records)
}

fn write_machines(
    runtime: Runtime,
    world: World<'_>,
    records: &BTreeMap<String, MachineRecord>,
) -> bool {
    encode_machine_index(records).is_some_and(|bytes| {
        runtime
            .apis
            .saved
            .write(&world, runtime.machine_index, &bytes)
    })
}

fn encode_machine_index(records: &BTreeMap<String, MachineRecord>) -> Option<Vec<u8>> {
    if records.len() > MAX_MACHINES
        || records.iter().any(|(key, record)| {
            key.len() != 32
                || !key.bytes().all(|byte| byte.is_ascii_hexdigit())
                || record.dimension.is_empty()
                || record.dimension.len() > 128
                || !record.position.iter().all(|value| value.is_finite())
                || !record.machine.validate()
        })
    {
        return None;
    }
    serde_json::to_vec(records)
        .ok()
        .filter(|bytes| bytes.len() <= 4 * 1024 * 1024)
}

fn encode_actor(data: &ActorData) -> Option<Vec<u8>> {
    let valid = match data {
        ActorData::Machine(machine) => machine.validate(),
        ActorData::Projectile(projectile) => projectile.validate(),
        ActorData::Cart(cart) => cart.validate(),
    };
    valid
        .then(|| serde_json::to_vec(data).ok())
        .flatten()
        .filter(|bytes| bytes.len() <= 16 * 1024)
}

fn uuid_key(uuid: &[u8; 16]) -> String {
    let mut out = String::with_capacity(32);
    for byte in uuid {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn new_actor_uuid() -> [u8; 16] {
    // Independent random UUIDs avoid tick/counter aliases, repeated pellet
    // indices and counter resets when the server restarts.
    let mut uuid = rand::random::<[u8; 16]>();
    uuid[6] = (uuid[6] & 0x0f) | 0x40;
    uuid[8] = (uuid[8] & 0x3f) | 0x80;
    uuid
}

moddedmc_api::export_mod!(SiegeWeapons);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floor_ignition_uses_release_snow_tag_not_generic_replaceability() {
        let tagged = |id: &str| {
            matches!(
                id,
                "minecraft:snow" | "minecraft:snow_block" | "test:tagged_floor"
            )
        };
        for selector in [
            "minecraft:air",
            "minecraft:cave_air",
            "minecraft:void_air",
            "minecraft:snow[layers=8]",
            "minecraft:snow_block",
            "test:tagged_floor[age=2]",
        ] {
            assert!(floor_ignition_target(selector, tagged), "{selector}");
        }
        for selector in [
            "minecraft:short_grass",
            "minecraft:tall_grass[half=lower]",
            "minecraft:water[level=0]",
            "minecraft:fire[age=0]",
        ] {
            assert!(!floor_ignition_target(selector, tagged), "{selector}");
        }
        assert!(!floor_ignition_target("minecraft:snow_block", |_| false));
    }

    #[test]
    fn durable_launch_requires_a_complete_loaded_round() {
        for (kind, ammo) in [
            (WeaponKind::Catapult, Ammunition::Cluster),
            (WeaponKind::Ballista, Ammunition::BallistaBolt),
        ] {
            let owner = [1; 16];
            let parent = [2; 16];
            let origin = [10.0, 64.0, -2.0];
            let mut machine = Machine::new(kind, owner, 0.0).unwrap();
            assert!(machine.load_ammunition(ammo));
            let loaded = encode_actor(&ActorData::Machine(machine.clone())).unwrap();
            let shots = (0..40)
                .map(|_| machine.tick(true, origin, owner))
                .find(|shots| !shots.is_empty())
                .unwrap();
            let config = config::Config::default();
            let prepared = prepare_launch(&loaded, &shots, parent, config).unwrap();
            assert_eq!(prepared.len(), ammo.pellets());
            assert_eq!(
                prepared
                    .iter()
                    .map(|p| p.uuid)
                    .collect::<std::collections::BTreeSet<_>>()
                    .len(),
                shots.len()
            );
            for output in &prepared {
                let ActorData::Projectile(projectile) =
                    serde_json::from_slice(&output.data).unwrap()
                else {
                    panic!("expected projectile");
                };
                assert_eq!(projectile.source_machine, Some(parent));
                assert_eq!(projectile.ammunition, ammo);
                assert_eq!(projectile.position, origin);
            }
            assert!(prepare_launch(&loaded, &shots[..shots.len() - 1], parent, config).is_none());
            let mut invalid = shots.clone();
            invalid[0].pellet_count = 0;
            assert!(prepare_launch(&loaded, &invalid, parent, config).is_none());
            let spent = encode_actor(&ActorData::Machine(machine)).unwrap();
            assert!(prepare_launch(&spent, &shots, parent, config).is_none());
        }
    }

    #[test]
    fn launches_in_two_dimensions_preserve_both_spent_rounds() {
        use std::{sync::mpsc, thread};

        let loaded: Vec<_> = ["minecraft:overworld", "minecraft:the_nether"]
            .into_iter()
            .enumerate()
            .map(|(i, dimension)| {
                let owner = [1 + i as u8; 16];
                let mut machine = Machine::new(WeaponKind::Ballista, owner, 0.0).unwrap();
                assert!(machine.load_ammunition(Ammunition::BallistaBolt));
                (
                    uuid_key(&owner),
                    MachineRecord {
                        dimension: dimension.into(),
                        position: [0.0, 64.0, 0.0],
                        machine,
                    },
                )
            })
            .collect();
        assert!(!publish_machine_index(
            &loaded[0].0,
            &loaded[0].1,
            || None,
            |_, _| panic!("unavailable index cannot publish a launch"),
        ));
        let archive = encode_machine_index(&loaded.iter().cloned().collect()).unwrap();
        let durable = Mutex::new((archive, Vec::new()));
        let mut launched = loaded.clone();
        for (_, record) in &mut launched {
            let shots = record
                .machine
                .tick(true, record.position, record.machine.owner);
            assert_eq!(shots.len(), 1);
            assert_eq!(shots[0].ammunition, Ammunition::BallistaBolt);
        }

        let read = || Some(Some(durable.lock().unwrap().0.clone()));
        let publish = |key: &str, before: Option<&[u8]>, after: &[u8]| {
            let mut durable = durable.lock().unwrap();
            let (archive, outputs) = &mut *durable;
            assert_eq!(before, Some(archive.as_slice()));
            *archive = after.to_vec();
            outputs.push(key.to_owned());
            true
        };
        let (captured, wait_for_capture) = mpsc::channel();
        let (contender, wait_for_contender) = mpsc::channel::<bool>();
        thread::scope(|scope| {
            scope.spawn(|| {
                assert!(publish_machine_index(
                    &launched[0].0,
                    &launched[0].1,
                    move || {
                        let snapshot = read();
                        captured.send(()).unwrap();
                        // Hold the first writer just after its read, where a
                        // second writer used to be able to capture the same bytes.
                        assert!(wait_for_contender.recv().unwrap());
                        snapshot
                    },
                    |before, after| publish(&launched[0].0, before, after),
                ));
            });
            wait_for_capture.recv().unwrap();
            let blocked = matches!(
                MACHINE_CACHE.try_lock(),
                Err(std::sync::TryLockError::WouldBlock)
            );
            contender.send(blocked).unwrap();
            assert!(publish_machine_index(
                &launched[1].0,
                &launched[1].1,
                read,
                |before, after| publish(&launched[1].0, before, after),
            ));
        });

        let (archive, outputs) = durable.into_inner().unwrap();
        assert_eq!(outputs, vec![launched[0].0.clone(), launched[1].0.clone()]);
        let saved: BTreeMap<String, MachineRecord> = serde_json::from_slice(&archive).unwrap();
        let mut cache = machine_cache();
        for (key, record) in launched {
            let spent = &saved[&key];
            assert_eq!(spent.dimension, record.dimension);
            assert_eq!(spent.machine.revision, record.machine.revision);
            assert_eq!(spent.machine.weapon, record.machine.weapon);
            assert_eq!(
                cache.remove(&key).unwrap().machine.weapon,
                spent.machine.weapon
            );
        }
    }

    #[test]
    fn horse_gallop_tracks_speed_and_tick_cadence() {
        assert!(!horse_gallop_due(0.005, 22));
        assert!(horse_gallop_due(0.01, 21));
        assert!(!horse_gallop_due(0.01, 20));
        assert!(horse_gallop_due(0.3, 8));
        assert!(horse_gallop_due(-0.3, 16));
        assert!(!horse_gallop_due(0.3, 9));
    }

    #[test]
    fn catapult_impact_sound_matches_each_release_projectile() {
        assert_eq!(
            catapult_impact_sound(Ammunition::Cobble),
            Some("minecraft:block.stone.break")
        );
        assert_eq!(
            catapult_impact_sound(Ammunition::Cluster),
            Some("minecraft:block.stone.hit")
        );
        assert_eq!(
            catapult_impact_sound(Ammunition::FirePot),
            Some("minecraft:block.decorated_pot.fall")
        );
        assert_eq!(
            catapult_impact_sound(Ammunition::ExplosivePot),
            catapult_impact_sound(Ammunition::FirePot)
        );
        assert_eq!(catapult_impact_sound(Ammunition::BallistaBolt), None);
    }

    #[test]
    fn placement_uses_exact_hit_and_vertical_offset_for_any_face() {
        let block = Pos { x: -2, y: 63, z: 7 };
        assert_eq!(
            placement_position(block, [0.25, 1.0, 0.75]),
            Some(([-1.75, 64.0, 7.75], [-1.75, 65.0, 7.75]))
        );
        assert_eq!(
            placement_position(block, [0.0, 0.5, 0.25]),
            Some(([-2.0, 63.5, 7.25], [-2.0, 64.5, 7.25]))
        );
        assert_eq!(placement_position(block, [f32::NAN, 0.0, 0.0]), None);
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn catapult_block_impact_dispatches_release_explosions() {
        // FirePotProjectile.java:15–36; ExplosionPotProjectile.java:16–37;
        // CatapultCobbleProjectile.java:21–42; CatapultCobbleClusterProjectile.java:21–29.
        // AbstractCatapultProjectile.java:74–94,166–189,238–240: old position,
        // water suppression, ignition before explosion and halved blast after contact.
        let origin = [10.25, 64.5, -3.75];
        let owner = [1; 16];
        let launcher = [2; 16];
        for (ammunition, power, fire) in [
            (Ammunition::FirePot, 1.5, true),
            (Ammunition::ExplosivePot, 3.5, false),
            (Ammunition::Cobble, 2.5, false),
            (Ammunition::Cluster, 0.0, false),
        ] {
            let mut projectile = Projectile::new(Shot {
                ammunition,
                origin,
                velocity: [1.0, 0.0, 0.0],
                owner,
                team_owner: owner,
                pellet_index: 0,
                pellet_count: ammunition.pellets() as u8,
            })
            .unwrap();
            projectile.source_machine = Some(launcher);
            assert!(projectile.advance(false));
            assert_ne!(projectile.position, origin);
            for (wet, expected_power) in [(true, power), (false, power), (false, power / 2.0)] {
                let ignition = std::cell::Cell::new(None);
                let blast = std::cell::Cell::new(None);
                block_impact_effects(
                    &projectile,
                    origin,
                    wet,
                    |radius| ignition.set(Some(radius)),
                    |center, power, fire, source| {
                        assert_eq!(ignition.get(), fire.then_some(2));
                        blast.set(Some((center, power, fire, source)));
                    },
                );
                assert_eq!(ignition.get(), (!wet && fire).then_some(2));
                let source = if ammunition == Ammunition::Cobble {
                    launcher
                } else {
                    owner
                };
                assert_eq!(
                    blast.get(),
                    (!wet && expected_power > 0.0).then_some((
                        origin,
                        expected_power,
                        fire,
                        source
                    ))
                );
                if !wet && expected_power == power {
                    let _ = projectile.damage_for_next_hit();
                }
            }
        }
    }

    #[test]
    fn projectile_team_target_uses_live_controller_and_living_owner_rules() {
        let kinds = |id| match id {
            2 => ENTITY_LIVING,
            3 => ENTITY_PLAYER,
            _ => 0,
        };
        let first = ControllerSelection::FirstPassenger;
        let no_seat = |_| None;
        assert_eq!(
            team_check_target(true, 10, &[], first, no_seat, kinds),
            Some(10)
        );
        assert_eq!(
            team_check_target(false, 10, &[], first, no_seat, kinds),
            None
        );
        assert_eq!(
            team_check_target(false, 10, &[2, 3], first, no_seat, kinds),
            Some(2)
        );
        assert_eq!(
            team_check_target(true, 10, &[1, 3], first, no_seat, kinds),
            None
        );
        let horse_cart = ControllerSelection::DriverSeat { player_only: true };
        let seats = |id| match id {
            2 => Some(1),
            3 => Some(0),
            _ => None,
        };
        assert_eq!(
            team_check_target(true, 10, &[2, 3], horse_cart, seats, kinds),
            Some(3)
        );
        assert_eq!(
            team_check_target(true, 10, &[2], horse_cart, seats, kinds),
            None
        );
        assert_eq!(
            team_check_target(true, 10, &[3, 2], horse_cart, seats, kinds),
            Some(3)
        );
        let transport = ControllerSelection::DriverSeat { player_only: false };
        assert_eq!(
            team_check_target(
                true,
                10,
                &[3, 2],
                transport,
                |id| (id == 2).then_some(0),
                kinds
            ),
            Some(2)
        );
        assert_eq!(
            team_check_target(
                true,
                10,
                &[3, 2],
                horse_cart,
                |id| (id == 2).then_some(0),
                kinds
            ),
            None
        );
        assert!(can_drive_seat(ENTITY_LIVING, false));
        assert!(!can_drive_seat(ENTITY_LIVING, true));
    }

    #[test]
    fn protected_allies_reject_bolts_without_damaging_or_spending_catapult_rounds() {
        let mut damage_calls = 0;
        for ammunition in [Ammunition::BallistaBolt, Ammunition::Cobble] {
            let result = projectile_contact_damage(ammunition, false, || {
                damage_calls += 1;
                Some(true)
            });
            assert_eq!(
                result,
                if ammunition == Ammunition::BallistaBolt {
                    Some(false)
                } else {
                    None
                }
            );
        }
        assert_eq!(damage_calls, 0);
        assert_eq!(
            projectile_contact_damage(Ammunition::BallistaBolt, true, || {
                damage_calls += 1;
                Some(true)
            }),
            Some(true)
        );
        assert_eq!(damage_calls, 1);
    }

    #[test]
    fn projectile_water_detection_includes_flowing_water() {
        assert!(is_water_fluid("minecraft:water"));
        assert!(is_water_fluid("minecraft:flowing_water"));
        assert!(!is_water_fluid("minecraft:empty"));
        assert!(!is_water_fluid("minecraft:lava"));
        assert!(!is_water_fluid("minecraft:flowing_lava"));
    }

    #[test]
    fn water_contact_uses_fluid_height_and_the_projectile_body() {
        let water_at = |x, y, z, height| {
            move |pos: Pos| (pos.x == x && pos.y == y && pos.z == z).then_some(height)
        };
        let size = Ammunition::FirePot.projectile_size();
        // A shot above the surface of flowing water is dry.
        assert!(!projectile_water_contact(
            [0.5, 0.5, 0.5],
            size,
            water_at(0, 0, 0, 0.25)
        ));
        assert!(projectile_water_contact(
            [0.5, 0.2, 0.5],
            size,
            water_at(0, 0, 0, 0.25)
        ));
        // The origin may be in air while the body touches adjacent water.
        assert!(projectile_water_contact(
            [0.9, 0.2, 0.5],
            size,
            water_at(1, 0, 0, 1.0)
        ));
        // A smaller cluster pellet at the same origin can remain dry.
        assert!(!projectile_water_contact(
            [0.6, 0.2, 0.5],
            Ammunition::Cluster.projectile_size(),
            water_at(1, 0, 0, 1.0)
        ));
        assert!(projectile_water_contact(
            [0.6, 0.2, 0.5],
            size,
            water_at(1, 0, 0, 1.0)
        ));
        // Merely touching the water cell face does not overlap its volume.
        assert!(!projectile_water_contact(
            [0.75, 0.2, 0.5],
            Ammunition::Cluster.projectile_size(),
            water_at(1, 0, 0, 1.0)
        ));
        assert!(projectile_water_contact(
            [-0.1, 0.8, -0.1],
            size,
            water_at(-1, 1, -1, 0.125)
        ));
        assert!(!projectile_water_contact(
            [0.5, 1.0, 0.5],
            size,
            water_at(0, 0, 0, 1.0)
        ));
    }

    #[test]
    fn fire_pot_lights_dry_vanilla_fixtures_without_changing_other_properties() {
        for (before, after) in [
            (
                "minecraft:campfire[facing=west,lit=false,signal_fire=true,waterlogged=false]",
                "minecraft:campfire[facing=west,lit=true,signal_fire=true,waterlogged=false]",
            ),
            (
                "minecraft:soul_campfire[lit=false,waterlogged=false]",
                "minecraft:soul_campfire[lit=true,waterlogged=false]",
            ),
            (
                "minecraft:red_candle[candles=4,lit=false,waterlogged=false]",
                "minecraft:red_candle[candles=4,lit=true,waterlogged=false]",
            ),
            (
                "minecraft:candle_cake[lit=false]",
                "minecraft:candle_cake[lit=true]",
            ),
            (
                "minecraft:blue_candle_cake[lit=false]",
                "minecraft:blue_candle_cake[lit=true]",
            ),
        ] {
            assert_eq!(lit_fire_target(before).as_deref(), Some(after));
        }
        for state in [
            "minecraft:campfire[lit=false,waterlogged=true]",
            "minecraft:candle[candles=1,lit=true,waterlogged=false]",
            "minecraft:redstone_lamp[lit=false]",
            "minecraft:furnace[facing=north,lit=false]",
            "other:red_candle[lit=false]",
            "minecraft:air",
        ] {
            assert!(lit_fire_target(state).is_none());
        }
    }

    #[test]
    fn new_actor_ids_are_independent_and_registry_keys_round_trip() {
        let mut ids = std::collections::BTreeSet::new();
        // The same origin and pellet indices are reused for every cluster.
        for _ in 0..256 {
            for _ in 0..12 {
                let uuid = new_actor_uuid();
                assert_eq!(uuid[6] >> 4, 4);
                assert_eq!(uuid[8] >> 6, 2);
                assert!(ids.insert(uuid));
                let key = uuid_key(&uuid);
                assert_eq!(key.len(), 32);
                assert_eq!(u128::from_str_radix(&key, 16).unwrap().to_be_bytes(), uuid);
            }
        }
    }

    #[test]
    fn serialized_machine_record_keeps_dimension_and_owner() {
        let machine = Machine::new(WeaponKind::Ballista, [3; 16], 180.0).unwrap();
        let record = MachineRecord {
            dimension: "minecraft:the_nether".into(),
            position: [12.5, 70.0, -9.5],
            machine,
        };
        let encoded = serde_json::to_vec(&record).unwrap();
        let decoded: MachineRecord = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded.dimension, "minecraft:the_nether");
        assert_eq!(decoded.position, [12.5, 70.0, -9.5]);
        assert_eq!(decoded.machine.owner, [3; 16]);
    }

    #[test]
    fn all_crafting_resources_have_registered_outputs_and_valid_ingredients() {
        use std::{collections::BTreeSet, fs, path::Path};

        let registered = [
            SIEGE_TABLE,
            COBBLE_SHOT,
            REPAIR_KIT,
            TRANSPORT_CART_ITEM,
            SMALL_HORSE_CART_ITEM,
        ]
        .into_iter()
        .collect::<BTreeSet<_>>();
        let directory =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/data/siegeweapons/recipe");
        let mut files = fs::read_dir(&directory)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .collect::<Vec<_>>();
        files.sort();
        assert_eq!(files.len(), 5);
        for path in files {
            let recipe: serde_json::Value =
                serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            let output = recipe["result"]["id"].as_str().unwrap();
            let count = recipe["result"]["count"].as_u64().unwrap();
            assert!(
                registered.contains(output),
                "unregistered recipe output {output}"
            );
            assert!((1..=64).contains(&count));
            let mut ingredients = Vec::new();
            match recipe["type"].as_str().unwrap() {
                "minecraft:crafting_shaped" => {
                    let pattern = recipe["pattern"].as_array().unwrap();
                    let key = recipe["key"].as_object().unwrap();
                    let used = pattern
                        .iter()
                        .flat_map(|row| row.as_str().unwrap().chars())
                        .filter(|symbol| *symbol != ' ')
                        .map(|symbol| symbol.to_string())
                        .collect::<BTreeSet<_>>();
                    let defined = key.keys().cloned().collect::<BTreeSet<_>>();
                    assert_eq!(used, defined, "recipe key mismatch in {}", path.display());
                    ingredients.extend(key.values());
                }
                "minecraft:crafting_shapeless" => {
                    ingredients.extend(recipe["ingredients"].as_array().unwrap());
                }
                other => panic!("unsupported recipe type {other}"),
            }
            for ingredient in ingredients {
                let id = ingredient["item"]
                    .as_str()
                    .or_else(|| ingredient["tag"].as_str())
                    .unwrap();
                assert!(
                    id.starts_with("minecraft:")
                        || id == "c:chests/wooden"
                        || registered.contains(id)
                );
            }
            if output == SIEGE_TABLE {
                assert_eq!(recipe["key"]["x"]["tag"], "c:chests/wooden");
                assert_eq!(count, 1);
            }
        }
    }

    #[test]
    fn siege_table_block_recipe_matches_release() {
        let recipe: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/siegeweapons/recipe/siege_table_block.json"
        ))
        .unwrap();
        assert_eq!(
            recipe,
            serde_json::json!({
                "type": "minecraft:crafting_shaped",
                "pattern": ["lll", "lxl", "bbb"],
                "key": {
                    "l": { "item": "minecraft:iron_block" },
                    "x": { "tag": "c:chests/wooden" },
                    "b": { "item": "minecraft:crafting_table" }
                },
                "result": { "id": "siegeweapons:siege_table_block", "count": 1 }
            })
        );
    }

    #[test]
    fn projectile_sweep_detects_thin_shapes_and_orders_hits() {
        let from = [0.0; 3];
        let to = [2.0, 0.0, 0.0];
        let hit = |x: f64| {
            segment_aabb_hit(from, to, [x, -0.5, -0.5], [x + 0.001, 0.5, 0.5], 0.0).unwrap()
        };
        assert!((hit(0.91) - 0.455).abs() < 1e-9);
        assert!(hit(0.91) < hit(1.2));
        assert!(segment_aabb_hit(from, to, [0.9, 0.1, -0.5], [1.1, 0.5, 0.5], 0.0).is_none());
        assert_eq!(
            segment_aabb_hit(to, from, [0.9, -0.5, -0.5], [1.0, 0.5, 0.5], 0.0),
            Some(0.5)
        );
    }

    #[test]
    fn catapult_resolves_one_contact_per_tick_but_arrows_can_pierce() {
        let wall = BlockContact {
            position: Pos { x: 3, y: 0, z: 0 },
            fraction: 0.9,
            loaded: true,
        };
        let contacts = vec![(0.7, [2; 16], 2), (0.3, [1; 16], 1)];
        let mut hits = contacts.clone();
        let mut block = Some(wall);
        order_projectile_contacts(Ammunition::Cobble, &mut hits, &mut block);
        assert_eq!(hits, [(0.3, [1; 16], 1)]);
        assert!(block.is_none());

        let mut hits = contacts.clone();
        let mut block = Some(wall);
        order_projectile_contacts(Ammunition::BallistaBolt, &mut hits, &mut block);
        assert_eq!(hits, [(0.3, [1; 16], 1), (0.7, [2; 16], 2)]);
        assert!(block.is_some());

        let mut hits = contacts;
        let mut block = Some(BlockContact {
            loaded: false,
            ..wall
        });
        order_projectile_contacts(Ammunition::FirePot, &mut hits, &mut block);
        assert_eq!(hits.len(), 1);
        assert!(block.is_some_and(|contact| !contact.loaded));
    }

    #[test]
    fn machine_sweep_uses_release_height_excludes_launcher_and_respects_blocks() {
        let launcher = [1; 16];
        let near = [2; 16];
        let far = [3; 16];
        let owner = [7; 16];
        let targets = [
            (launcher, WeaponKind::Ballista, [0.0, 0.0, 0.0]),
            (near, WeaponKind::Ballista, [0.0, 0.0, 3.0]),
            (far, WeaponKind::Catapult, [0.0, 0.0, 7.0]),
        ];
        let mut projectile = Projectile::new(Shot {
            ammunition: Ammunition::BallistaBolt,
            origin: [0.0, 1.3, 0.0],
            velocity: [0.0, 0.0, 3.5],
            owner,
            team_owner: owner,
            pellet_index: 0,
            pellet_count: 1,
        })
        .unwrap();
        projectile.source_machine = Some(launcher);
        projectile = Projectile::decode(&projectile.encode().unwrap()).unwrap();
        assert_eq!(projectile.source_machine, Some(launcher));
        let from = projectile.position;
        let end = [0.0, 1.3, 8.0];
        let sweep = |projectile: &Projectile, from, end, block_t| {
            targets
                .iter()
                .filter_map(|&(uuid, kind, [x, y, z])| {
                    let (width, height) = kind.dimensions();
                    let half = f64::from(width) / 2.0;
                    let body = moddedmc_api::abi::EntityBody {
                        min: [x - half, y, z - half],
                        max: [x + half, y + f64::from(height), z + half],
                        ..Default::default()
                    };
                    target_hit(projectile, uuid, true, from, end, body, block_t).map(|t| (t, uuid))
                })
                .collect::<Vec<_>>()
        };
        let mut hits = sweep(&projectile, from, end, 1.0);
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(
            hits.iter().map(|hit| hit.1).collect::<Vec<_>>(),
            [near, far]
        );
        assert_eq!(sweep(&projectile, from, end, 0.5).len(), 1);
        assert!(projectile.mark_hit(near));
        let hits = sweep(&projectile, from, end, 1.0);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].1, far);
        let high = sweep(&projectile, [0.0, 3.75, 0.0], [0.0, 3.75, 8.0], 1.0);
        assert_eq!(high.len(), 1);
        assert_eq!(high[0].1, far);
    }
}
