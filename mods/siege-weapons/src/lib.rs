//! Native server-side Siege Weapons port, based on the pinned 0.2.5 release.
//! Upstream is ARR; this crate contains independently authored mechanics and
//! uses only vanilla client models and the published moddedMC ABI.

mod audio;
mod cart_inventory;
mod config;
mod physics;
mod release_visuals;
pub mod siege_table;
mod vehicle_interactions;

use std::{
    collections::{BTreeMap, BTreeSet},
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
    block_output::{self, ActorDiscardDrop, ArchiveDiscard, PositionedBlockOutput},
    content::{self, Block, BlockMaterial, Content, State, World, WorldExtension},
    effects::{self, Effects, ParticleOption},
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
    native_entity::{
        self, ActorKind, ActorPlayerTransaction, ActorPublication, Actors, Event, Phase, Spawn,
        StagedActorDebit, Transactions,
    },
    player_actions::{self, PlayerActions},
    player_transactions::{self, ArchiveTransfers},
    projectile_world::{self, NamedActors, NamedProjectileCommands, ProjectileFactory, Summon},
    saved_data::{self, Key, SavedData},
    stacks::{self, ItemStacks},
    tags::{self, Tags},
    text_localization::{self, TextLocalization},
};
use serde::{Deserialize, Serialize};

use physics::{
    Ammunition, BallistaPhase, Cart, CartKind, CatapultPhase, Machine, PendingBlast,
    PendingIgnition, Projectile, Shot, Weapon, WeaponKind,
};

const SIEGE_TABLE: &str = "siegeweapons:siege_table_block";
#[cfg(feature = "release-assets")]
const SIEGE_TABLE_MODEL: &str = "siegeweapons:block/siege_table_block";
#[cfg(not(feature = "release-assets"))]
const SIEGE_TABLE_MODEL: &str = "minecraft:block/barrel";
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
const SMALL_HORSE_CART: &str = "siegeweapons:small_horse_cart";
const SMALL_HORSE_CART_WIDTH: f32 = 2.5;
const SMALL_HORSE_CART_HEIGHT: f32 = 1.5;
const MACHINE_INDEX_KEY: &str = "machines";
const MAX_MACHINES: usize = 4096;
const MAX_ACTIVE_VISUALS: usize = 512;

static APIS: OnceLock<Apis> = OnceLock::new();
static RUNTIME: OnceLock<Runtime> = OnceLock::new();
// The machine index is shared across dimensions. Hold this lock through
// every archive write and through a launch's read, preflush and publication.
static MACHINE_CACHE: Mutex<BTreeMap<String, MachineRecord>> = Mutex::new(BTreeMap::new());
type RangeInputs = BTreeMap<[u8; 16], (i32, i16)>;
static RANGE_INPUTS: Mutex<RangeInputs> = Mutex::new(BTreeMap::new());
const AIM_USE: &str = "siegeweapons:aim_use";
const RANGE_UP: &str = "siegeweapons:range_up";
const RANGE_DOWN: &str = "siegeweapons:range_down";

static VISUALS: OnceLock<Mutex<BTreeMap<[u8; 16], VisualSet>>> = OnceLock::new();
type PendingBoltDrops = BTreeMap<String, BTreeSet<[u8; 16]>>;
static BOLT_DROPS: Mutex<PendingBoltDrops> = Mutex::new(BTreeMap::new());

#[derive(Clone, Copy)]
struct Apis {
    content: Content,
    effects: Effects,
    player_actions: PlayerActions,
    fluid: FluidGeometry,
    tags: Tags,
    hoppers: moddedmc_api::containers::ActorHopper,
    interaction: Interaction,
    items: Items,
    mobs: Mobs,
    entities: Entities,
    actors: Actors,
    projectile_commands: NamedProjectileCommands,
    named_actors: NamedActors,
    projectile_contact: projectile_world::ActorProjectileContact,
    actor_controls: native_entity::Controls,
    actor_transactions: Transactions,
    actor_publication: ActorPublication,
    held_actor_transaction: ActorPlayerTransaction,
    staged_placement: StagedActorDebit,
    displays: BlockDisplays,
    item_displays: stacks::Displays,
    saved: SavedData,
    stacks: ItemStacks,
    archive_discard: ArchiveDiscard,
    table_output: PositionedBlockOutput,
    archives: ArchiveTransfers,
    cart_menus: Managed,
    table_transactions: moddedmc_api::player_transactions::Transactions,
    bolt_pickup: moddedmc_api::player_transactions::DurableGive,
    bolt_drop: ActorDiscardDrop,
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
    controls: Option<ControlDisplay>,
    wheel_angle: f32,
}

#[derive(Clone, Copy)]
struct ControlDisplay {
    id: i32,
    position: [f64; 3],
    loading: bool,
}

struct SiegeWeapons;

const CATAPULT: &str = "siegeweapons:catapult";
const BALLISTA: &str = "siegeweapons:ballista";
const TRANSPORT_CART: &str = "siegeweapons:transport_cart";

impl ActorData {
    fn registry_id(&self) -> &'static str {
        match self {
            Self::Machine(machine) => match machine.kind() {
                WeaponKind::Catapult => CATAPULT,
                WeaponKind::Ballista => BALLISTA,
            },
            Self::Cart(cart) => match cart.kind {
                CartKind::Transport => TRANSPORT_CART,
                CartKind::SmallHorse => SMALL_HORSE_CART,
            },
            Self::Projectile(projectile) => projectile.ammunition.projectile_id(),
        }
    }
}

struct SiegeVehicleFactory;

impl ProjectileFactory for SiegeVehicleFactory {
    fn default_payload(kind: &str, _position: [f64; 3]) -> Option<Vec<u8>> {
        encode_actor(&summoned_vehicle(kind, None)?)
    }

    fn summon_payload(kind: &str, summon: Summon<'_>) -> Option<Vec<u8>> {
        encode_actor(&summoned_vehicle(kind, Some(summon))?)
    }
}

fn summoned_vehicle(kind: &str, summon: Option<Summon<'_>>) -> Option<ActorData> {
    let number = |key| {
        summon
            .and_then(|nbt| nbt.number(key))
            .filter(|value| value.is_finite())
    };
    let owner = summon
        .and_then(|nbt| nbt.uuid("Owner"))
        .filter(|id| *id != [0; 16])
        .unwrap_or_else(new_actor_uuid);
    let rotation = summon
        .and_then(|nbt| fastnbt::from_bytes::<VehicleRotation>(nbt.nbt()).ok())
        .map_or([0.; 2], |nbt| nbt.rotation);
    let [yaw, pitch] = rotation;
    let health = number("health").map(|value| value as f32);
    let state = number("state").map(|value| value as i32);
    if let Some(weapon) = match kind {
        CATAPULT => Some(WeaponKind::Catapult),
        BALLISTA => Some(WeaponKind::Ballista),
        _ => None,
    } {
        let mut machine = Machine::new_configured(weapon, owner, yaw, config::get())?;
        if let Some(health) = health {
            machine.health = health.clamp(0.0, machine.max_health());
        }
        match &mut machine.weapon {
            Weapon::Catapult {
                phase,
                angle,
                range,
                ammunition,
                loading_ticks,
            } => {
                *range = number("range").map_or(100.0, |range| range.clamp(0., 100.) as f32);
                *phase = match state.unwrap_or(4) {
                    0 => CatapultPhase::Loading,
                    1 => CatapultPhase::Loaded,
                    2 => CatapultPhase::ProjectileLoaded,
                    3 => CatapultPhase::Shooting,
                    4 => CatapultPhase::Shot,
                    _ => return None,
                };
                if matches!(
                    *phase,
                    CatapultPhase::ProjectileLoaded | CatapultPhase::Shooting
                ) {
                    *ammunition = Some(match number("projectile").unwrap_or(1.) as i32 {
                        1 => Ammunition::Cobble,
                        2 => Ammunition::FirePot,
                        3 => Ammunition::ExplosivePot,
                        4 => Ammunition::Cluster,
                        _ => return None,
                    });
                }
                if !matches!(
                    *phase,
                    CatapultPhase::Loaded | CatapultPhase::ProjectileLoaded
                ) {
                    *angle = number("angle").map_or(-0.65, |angle| angle.clamp(-0.65, 0.65) as f32);
                }
                if matches!(*phase, CatapultPhase::Loading | CatapultPhase::Shot) {
                    *loading_ticks =
                        number("loadingTime").map_or(0, |ticks| ticks.clamp(0., 261.) as u16);
                }
            }
            Weapon::Ballista {
                phase, ammunition, ..
            } => {
                *phase = match state.unwrap_or(0) {
                    0 | 1 => BallistaPhase::Unloaded,
                    2 => BallistaPhase::Loaded,
                    3 => BallistaPhase::ProjectileLoaded,
                    _ => return None,
                };
                *ammunition =
                    (*phase == BallistaPhase::ProjectileLoaded).then_some(Ammunition::BallistaBolt);
                machine.pitch = pitch.clamp(-40., 40.);
            }
        }
        return machine.validate().then_some(ActorData::Machine(machine));
    }
    let mut cart = Cart::new(
        match kind {
            TRANSPORT_CART => CartKind::Transport,
            SMALL_HORSE_CART => CartKind::SmallHorse,
            _ => return None,
        },
        owner,
        yaw,
    )?;
    if let Some(health) = health {
        cart.health = health.clamp(0.0, cart.max_health());
    }
    cart.validate().then_some(ActorData::Cart(cart))
}

#[derive(Deserialize)]
struct VehicleRotation {
    #[serde(default, rename = "Rotation")]
    rotation: [f32; 2],
}

struct SiegeProjectileFactory;

impl ProjectileFactory for SiegeProjectileFactory {
    fn default_payload(kind: &str, position: [f64; 3]) -> Option<Vec<u8>> {
        factory_payload(kind, position, config::get())
    }

    fn summon_payload(kind: &str, summon: Summon<'_>) -> Option<Vec<u8>> {
        let ammo = Ammunition::ALL
            .into_iter()
            .find(|ammo| ammo.projectile_id() == kind)?;
        let mut projectile = Projectile::new_ownerless(ammo, summon.position(), config::get())?;
        projectile.velocity = summon.motion();
        projectile.owner = summon.uuid("Owner").unwrap_or_default();
        projectile.left_owner = summon.number("LeftOwner").is_some_and(|n| n != 0.);
        if ammo == Ammunition::BallistaBolt {
            let piercing = summon.number("PierceLevel").unwrap_or(0.);
            let pickup = summon.number("pickup").unwrap_or_else(|| {
                if summon.number("player").is_some_and(|n| n != 0.) {
                    1.
                } else {
                    0.
                }
            });
            if !(0.0..=127.0).contains(&piercing)
                || piercing.fract() != 0.0
                || !(0.0..=2.0).contains(&pickup)
                || pickup.fract() != 0.0
            {
                return None;
            }
            projectile.set_summoned_arrow(
                summon.number("damage"),
                summon.number("crit").is_some_and(|n| n != 0.),
                piercing as u8,
                pickup as u8,
            );
        }
        if !projectile.validate() {
            return None;
        }
        encode_actor(&ActorData::Projectile(projectile))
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
            assert_eq!(projectile.impact_damage(1.), 2.0);
            assert!(!projectile.bolt_has_punch());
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
            WorldExtension::OutlineWithFluids,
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
            EntitiesExtension::RidingQueries,
            EntitiesExtension::EquineControl,
            EntitiesExtension::ArrowHitFeedback,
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
        effects.require_queued_mob_explosion()?;
        effects.require_game_events()?;
        effects.require_particle_options()?;
        effects.require_projectile_owner()?;
        effects.require_ignition()?;
        let cart_menus = inventory_menu::require_managed()?;
        cart_menus.require_open_view()?;
        inventory_menu::require_before_slots()?;
        let _ = APIS.set(Apis {
            content,
            effects,
            player_actions: player_actions::require()?,
            fluid: fluid_world::require_geometry()?,
            tags: tags::require()?,
            hoppers: moddedmc_api::containers::require_actor_hopper_automation()?,
            interaction,
            items: items::require()?,
            mobs,
            entities,
            actors,
            projectile_commands: projectile_world::require_named_commands()?,
            named_actors: projectile_world::require_named_actors()?,
            projectile_contact: projectile_world::require_actor_contact()?,
            actor_controls: native_entity::require_controls()?,
            actor_transactions: native_entity::require_transactions()?,
            actor_publication: native_entity::require_actor_publication()?,
            held_actor_transaction: native_entity::require_actor_player_transaction()?,
            staged_placement: native_entity::require_staged_actor_debit()?,
            displays,
            item_displays: stacks::require_displays()?,
            saved,
            stacks: stacks::require()?,
            archive_discard: block_output::require_archive_discard()?,
            table_output: block_output::require_positioned()?,
            archives: player_transactions::require_archive_transfers()?,
            cart_menus,
            table_transactions: moddedmc_api::player_transactions::require()?,
            bolt_pickup: moddedmc_api::player_transactions::require_durable_give()?,
            bolt_drop: block_output::require_actor_discard_drop()?,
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
        apis.hoppers.register(registry, cart_inventory::hopper)?;
        for ammo in Ammunition::ALL {
            apis.projectile_commands
                .register::<SiegeProjectileFactory>(
                    registry,
                    ammo.projectile_id(),
                    ammo.projectile_size(),
                    ammo.projectile_size(),
                )?;
        }
        for (kind, (width, height)) in [
            (CATAPULT, WeaponKind::Catapult.dimensions()),
            (BALLISTA, WeaponKind::Ballista.dimensions()),
            (TRANSPORT_CART, (3.0, 3.0)),
            (
                SMALL_HORSE_CART,
                (SMALL_HORSE_CART_WIDTH, SMALL_HORSE_CART_HEIGHT),
            ),
        ] {
            apis.named_actors
                .register_physical::<SiegeVehicleFactory>(registry, kind, width, height)?;
        }
        moddedmc_api::services::siege_operator::publish(registry, inspect_operator_machine)?;
        moddedmc_api::services::siege_operator::publish_supplies(
            registry,
            vehicle_interactions::supply_operator,
        )?;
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
            model: SIEGE_TABLE_MODEL,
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
                item_model: SIEGE_TABLE_MODEL,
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
                "minecraft:block/cobblestone",
            ),
            (
                COBBLE_CLUSTER,
                "Cobble Cluster",
                "minecraft:cobblestone",
                "minecraft:block/cobblestone",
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
                "minecraft:block/tnt",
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

        release_visuals::register(apis.items, registry)?;
        apis.interaction.on_use_block(registry, siege_table::used)?;
        apis.content.on_tick(registry, tick_content)?;
        apis.interaction.on_use_on_block(registry, place_weapon)?;
        apis.interaction.on_item_use(registry, use_siege_item)?;
        apis.interaction
            .on_block_item_placed(registry, siege_table::placed)?;
        apis.player_actions.add(
            registry,
            "siegeweapons:aim_preview",
            "key.siegeweapons.aim_preview",
            "key.keyboard.r",
            player_actions::ACTION_PRESSED | player_actions::ACTION_HELD,
            mounted_action,
        )?;
        for (action, phases) in [
            (
                AIM_USE,
                player_actions::ACTION_PRESSED | player_actions::ACTION_HELD,
            ),
            (RANGE_UP, player_actions::ACTION_PRESSED),
            (RANGE_DOWN, player_actions::ACTION_PRESSED),
        ] {
            apis.player_actions.add(
                registry,
                action,
                action,
                "moddedmc:mount_control",
                phases,
                mounted_action,
            )?;
        }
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
    drop_pending_bolts(world);
    siege_table::tick(world, tick, events);
}

fn queue_bolt_drop(world: World<'_>, uuid: [u8; 16]) {
    if let (Some(dimension), Ok(mut queued)) = (world.dimension_id(), BOLT_DROPS.lock()) {
        queued.entry(dimension.into()).or_default().insert(uuid);
    }
}

fn drop_pending_bolts(world: World<'_>) {
    let queued = {
        let Ok(mut all) = BOLT_DROPS.lock() else {
            return;
        };
        if all.is_empty() {
            return;
        }
        let Some(dimension) = world.dimension_id() else {
            return;
        };
        all.remove(dimension)
    };
    let Some(runtime) = RUNTIME.get() else {
        return;
    };
    let Some(queued) = queued else {
        return;
    };
    let Some(stack) = bolt_stack() else {
        return;
    };
    for uuid in queued {
        let Some(id) = runtime.apis.mobs.by_uuid(world, &uuid) else {
            continue;
        };
        runtime.apis.entities.with_entity(world, id, |actor| {
            if runtime.apis.mobs.uuid(actor) != Some(uuid) {
                return;
            }
            let Some(payload) = runtime.apis.actors.data(actor) else {
                return;
            };
            if let Ok(ActorData::Projectile(projectile)) = serde_json::from_slice(&payload)
                && projectile.validate()
                && projectile.drop_pending
            {
                let _ = runtime
                    .apis
                    .bolt_drop
                    .discard(world, actor, &payload, &stack);
            }
        });
    }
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
                        let mounted = event.actor.entity.seat_occupant(0).is_none()
                            && player
                                .with_entity_context(|_, rider| {
                                    vehicle_interactions::mount(event.actor, rider, 0)
                                })
                                .unwrap_or(false);
                        if mounted {
                            player.action_bar(match machine.kind() {
                                WeaponKind::Catapult => "Mounted. W/S moves, A/D turns, and jump draws or fires. Hold use to aim and scroll for range.",
                                WeaponKind::Ballista => "Mounted. Look to aim and use a held bolt to load. Jump draws or fires. Hold use to sight.",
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
            if event.phase == Phase::Loaded {
                let _ = runtime
                    .apis
                    .named_actors
                    .assign(event.actor.entity, data.registry_id());
            }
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
                            draw_machine(runtime, event.world, event.actor, position, &machine);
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
                        let driver = event.actor.entity.seat_occupant(0);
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
                        let scroll = RANGE_INPUTS
                            .lock()
                            .ok()
                            .and_then(|mut inputs| inputs.remove(&event.actor.uuid))
                            .filter(|(player, _)| Some(*player) == driver)
                            .map(|(_, change)| f32::from(change));
                        if let Some(delta) = scroll {
                            let _ = machine.adjust_range(delta);
                        }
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
                        let origin = [
                            position[0],
                            position[1] + machine.launch_height(),
                            position[2],
                        ];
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
                        let record = MachineRecord {
                            dimension,
                            position,
                            machine,
                        };
                        if !shots.is_empty() {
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
                                    event.actor,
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
                            record.machine.revision != previous_revision || position_changed,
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
                            if record.machine.health < record.machine.max_health() * 0.5 {
                                smoke_if_due(runtime, &event, position);
                            }
                            draw_machine(
                                runtime,
                                event.world,
                                event.actor,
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
                    if projectile.drop_pending {
                        queue_bolt_drop(event.world, event.actor.uuid);
                        clear_visuals(runtime, event.world, event.actor.uuid);
                        return true;
                    }
                    if event.phase == Phase::Loaded {
                        if projectile.on_actor_loaded(config::get())
                            && let Some(data) =
                                encode_actor(&ActorData::Projectile(projectile.clone()))
                        {
                            let _ = event.actor.set_data(&data);
                        }
                        if projectile.ignition.is_none() && projectile.pending_blast.is_none() {
                            draw_projectile(runtime, event.world, event.actor, &projectile);
                        }
                        return true;
                    }
                    if tick_projectile(runtime, event.world, event.actor, &mut projectile)
                        && projectile.ignition.is_none()
                        && projectile.pending_blast.is_none()
                    {
                        draw_projectile(runtime, event.world, event.actor, &projectile);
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
                        draw_cart(runtime, event.world, event.actor, position, &cart);
                        return true;
                    }
                    let driver = event.actor.entity.seat_occupant(0).and_then(|id| {
                        runtime
                            .apis
                            .entities
                            .with_entity(event.world, id, |rider| {
                                if rider.flags() & ENTITY_ALIVE == 0
                                    || (cart.kind == CartKind::SmallHorse
                                        && rider.as_player().is_none())
                                    || rider.is_equine()
                                {
                                    return None;
                                }
                                runtime
                                    .apis
                                    .actor_controls
                                    .input(event.actor.entity, rider)
                                    .filter(|flags| flags & PLAYER_INPUT_SNEAK == 0)
                            })?
                    });
                    let horse = if cart.kind == CartKind::SmallHorse {
                        let horse = event.actor.entity.seat_occupant(1).filter(|&id| {
                            runtime.apis.entities.with_entity(event.world, id, |horse| {
                                horse.flags() & ENTITY_ALIVE != 0 && horse.is_equine()
                            }) == Some(true)
                        });
                        let _ = cart.set_horse_attached(horse.is_some());
                        horse
                    } else {
                        None
                    };
                    let motion = cart.tick(driver.unwrap_or(0), driver.is_some());
                    vehicle_interactions::move_vehicle(
                        runtime,
                        event.world,
                        event.actor,
                        cart.yaw,
                        cart.speed,
                        motion,
                    );
                    if let Some(id) = horse {
                        let gallop = event.actor.entity.view().is_some_and(|view| view.on_ground)
                            && event
                                .actor
                                .entity
                                .age()
                                .is_some_and(|age| horse_gallop_due(cart.speed, age));
                        runtime.apis.entities.with_entity(event.world, id, |horse| {
                            vehicle_interactions::drive_horse(
                                horse,
                                &cart,
                                motion,
                                driver.is_some(),
                            );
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
                        });
                    }
                    if let Some(data) = encode_actor(&ActorData::Cart(cart.clone())) {
                        let _ = event.actor.set_data(&data);
                    }
                    let position = event
                        .actor
                        .entity
                        .view()
                        .map_or([0.0; 3], |view| view.position);
                    if cart.health < cart.max_health() * 0.5 {
                        smoke_if_due(runtime, &event, position);
                    }
                    draw_cart(runtime, event.world, event.actor, position, &cart);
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
    ) && let Some(view) = player.view()
        && let Some(height) = player.eye_height()
    {
        let [x, y, z] = view.position;
        hit = ctx
            .world
            .outline_with_fluids([x, y + height, z], hit)
            .filter(|outline| outline.hit)
            .map_or(hit, |outline| outline.location.0);
    }
    if !place_vehicle(runtime, ctx.world, player, ctx.item, &mut ctx.stack, hit) {
        return UseResult::Fail;
    }
    ctx.action_bar("Siege vehicle placed. Right-click it to mount or attach a horse.");
    UseResult::Consume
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

fn item_placement_hit(world: World<'_>, player: Entity<'_>) -> Option<[f64; 3]> {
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
    let outline = world.outline_with_fluids(eye, end)?;
    outline.hit.then_some(outline.location.0)
}

fn place_vehicle(
    runtime: Runtime,
    world: World<'_>,
    player: Entity<'_>,
    item: &str,
    stack: &mut Stack<'_>,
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
        SMALL_HORSE_CART_ITEM => (
            None,
            Some(CartKind::SmallHorse),
            SMALL_HORSE_CART_WIDTH,
            SMALL_HORSE_CART_HEIGHT,
        ),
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
    if matches!(actor_data, ActorData::Machine(_))
        && read_machines(runtime, world).len() >= MAX_MACHINES
    {
        return false;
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
        .staged_placement
        .spawn(world, player, stack, runtime.actor_kind, &spawn)
    {
        return false;
    }
    let _ = runtime.apis.effects.emit_game_event(
        world,
        "minecraft:entity_place",
        hit,
        Some(player.id()),
    );
    true
}

fn use_cart_actor(runtime: Runtime, event: Event<'_>, cart: &mut Cart) {
    let Some(player) = event.player else { return };
    let Some(flags) =
        player.with_entity_context(|_, rider| runtime.apis.mobs.player_input(rider).unwrap_or(0))
    else {
        return;
    };
    let horse = event.actor.entity.seat_occupant(1);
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
        if !cart_inventory::open(
            runtime,
            event.world,
            event.actor.uuid,
            &player,
            cart.custom_name.as_deref(),
        ) {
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
                        if !entity.is_equine()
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
                    if !event.actor.mount_seat(horse, 1, false) {
                        return false;
                    }
                    let _ = horse.equine_control(true, None);
                    true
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
    if event.actor.entity.seat_occupant(0).is_some() {
        return;
    }
    let mounted = player
        .with_entity_context(|_, rider| vehicle_interactions::mount(event.actor, rider, 0))
        .unwrap_or(false);
    if mounted {
        player.action_bar("Mounted. W/S accelerates and brakes; A/D steers.");
    }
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
        CATAPULT_ITEM | BALLISTA_ITEM | TRANSPORT_CART_ITEM | SMALL_HORSE_CART_ITEM
    ) && let Some(player) = ctx.player
        && let Some(hit) = item_placement_hit(ctx.world, player)
        && place_vehicle(runtime, ctx.world, player, ctx.item, &mut ctx.stack, hit)
    {
        ctx.action_bar("Siege vehicle placed. Right-click it to mount or attach a horse.");
        return ItemUseResult::Handled;
    }
    ItemUseResult::Pass
}

fn squared_distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

fn mounted_action(world: World<'_>, player: Entity<'_>, action: &str, phase: u8) {
    let (Some(&runtime), Some(vehicle_id)) = (RUNTIME.get(), player.vehicle()) else {
        return;
    };
    let Some((machine, mut point, uuid)) = runtime
        .apis
        .entities
        .with_entity(world, vehicle_id, |actor| {
            if actor.seat_occupant(0) != Some(player.id()) {
                return None;
            }
            let data = runtime.apis.actors.data(actor)?;
            let ActorData::Machine(machine) = serde_json::from_slice(&data).ok()? else {
                return None;
            };
            if !machine.validate() || machine.health <= 0.0 {
                return None;
            }
            Some((
                machine,
                actor.view()?.position,
                runtime.apis.mobs.uuid(actor)?,
            ))
        })
        .flatten()
    else {
        return;
    };
    if matches!(action, RANGE_UP | RANGE_DOWN) {
        if machine.kind() == WeaponKind::Catapult
            && let Ok(mut inputs) = RANGE_INPUTS.lock()
        {
            let entry = inputs.entry(uuid).or_insert((player.id(), 0));
            if entry.0 != player.id() {
                *entry = (player.id(), 0);
            }
            let delta = if action == RANGE_UP { 2 } else { -2 };
            entry.1 = (entry.1 + delta).clamp(-100, 100);
        }
        return;
    }
    if action == AIM_USE
        && phase == player_actions::ACTION_PRESSED
        && vehicle_interactions::queue_mounted_bolt(runtime, world, player, None)
    {
        return;
    }
    let (mut velocity, gravity) = machine.aim_preview();
    point[1] += machine.launch_height();
    for tick in 0..48 {
        let next = std::array::from_fn(|axis| point[axis] + velocity[axis]);
        let contact = block_hit(runtime, world, point, next);
        if contact.is_some_and(|contact| !contact.loaded) {
            break;
        }
        let endpoint = contact.map_or(next, |contact| {
            std::array::from_fn(|axis| point[axis] + velocity[axis] * contact.fraction)
        });
        if tick % 2 == 0 || contact.is_some() {
            let _ = runtime.apis.effects.particles_with_options(
                world,
                "minecraft:dust",
                endpoint,
                [0.0; 3],
                0.0,
                1,
                ParticleOption::Dust {
                    rgb: [235, 50, 35],
                    scale: 0.75,
                },
                Some(player.id()),
            );
        }
        if contact.is_some() {
            break;
        }
        point = next;
        velocity = velocity.map(|axis| axis * 0.99);
        velocity[1] -= gravity;
    }
}

fn horse_gallop_due(speed: f32, age: i32) -> bool {
    let speed = speed.abs();
    speed > 0.005 && (age as u32).is_multiple_of(((22.0 - speed * 80.0) as u32).max(8))
}

fn smoke_if_due(runtime: Runtime, event: &Event<'_>, mut position: [f64; 3]) {
    if !event.actor.entity.age().is_some_and(|age| age % 4 == 0) {
        return;
    }
    position[1] += 1.0;
    let _ = runtime.apis.effects.particles(
        event.world,
        "minecraft:smoke",
        position,
        [0.25, 0.0, 0.25],
        0.0,
        4,
    );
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
    actor: native_entity::Actor<'_>,
    position: [f64; 3],
    machine: &Machine,
) {
    if release_visuals::machine(runtime, world, actor, position, machine) {
        update_visuals(
            runtime,
            world,
            actor.uuid,
            position,
            (machine.yaw, machine.pitch, 0.),
            Vec::new(),
        );
        draw_controls(runtime, world, actor, position, machine);
        return;
    }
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
    let roll = wheel_angle(actor.uuid, position, machine.speed);
    let spacing = if machine.kind() == WeaponKind::Catapult {
        0.96
    } else {
        0.66
    };
    draw_wheels(&mut parts, log, machine.yaw, roll, spacing);
    update_visuals(
        runtime,
        world,
        actor.uuid,
        position,
        (machine.yaw, machine.pitch, angle),
        parts,
    );
    draw_controls(runtime, world, actor, position, machine);
}

fn draw_controls(
    runtime: Runtime,
    world: World<'_>,
    actor: native_entity::Actor<'_>,
    position: [f64; 3],
    machine: &Machine,
) {
    let Some(visuals) = VISUALS.get() else { return };
    let Ok(mut visuals) = visuals.lock() else {
        return;
    };
    let Some(visual) = visuals.get_mut(&actor.uuid) else {
        return;
    };
    if actor.entity.seat_occupant(0).is_none() {
        if let Some(control) = visual.controls.take() {
            runtime.apis.item_displays.remove(world, control.id);
        }
        return;
    }
    let catapult = machine.kind() == WeaponKind::Catapult;
    let loading = !catapult && machine.ready_for_ammunition();
    let display = stacks::ItemDisplay {
        position,
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: 0.0,
        context: 0,
        interpolation: 2,
    };
    let stack = || {
        fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:stick",
            "count": 1i32,
            "components": {"minecraft:custom_data": {
                "moddedmc:control_mount": actor.entity.id(),
                "moddedmc:control_uuid": uuid_key(&actor.uuid),
                "moddedmc:mount_use": AIM_USE,
                "moddedmc:mount_scroll_up": if catapult { RANGE_UP } else { "" },
                "moddedmc:mount_scroll_down": if catapult { RANGE_DOWN } else { "" },
                "moddedmc:mount_camera": if catapult { "chase" } else { "aim" },
                "moddedmc:mount_load_item": if loading { BALLISTA_BOLT } else { "" },
            }}
        }))
        .ok()
    };
    if let Some(control) = &mut visual.controls {
        if control.position != position {
            if !runtime
                .apis
                .item_displays
                .update(world, control.id, &display)
            {
                visual.controls = None;
                return;
            }
            control.position = position;
        }
        if control.loading != loading
            && let Some(stack) = stack()
            && runtime
                .apis
                .item_displays
                .set_item(world, control.id, &stack)
        {
            control.loading = loading;
        }
    } else if let Some(id) = stack().and_then(|stack| {
        runtime
            .apis
            .item_displays
            .spawn_item(world, &stack, &display)
    }) {
        visual.controls = Some(ControlDisplay {
            id,
            position,
            loading,
        });
    }
}

fn draw_projectile(
    runtime: Runtime,
    world: World<'_>,
    actor: native_entity::Actor<'_>,
    projectile: &Projectile,
) {
    if release_visuals::projectile(runtime, world, actor, projectile) {
        update_visuals(
            runtime,
            world,
            actor.uuid,
            projectile.position,
            (0., 0., 0.),
            Vec::new(),
        );
        runtime
            .apis
            .projectile_commands
            .set_presentation(actor.entity, "", None);
        return;
    }
    let uuid = actor.uuid;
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
    let display = VISUALS.get().and_then(|visuals| {
        let visuals = visuals
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        visuals
            .get(&uuid)?
            .ids
            .first()
            .copied()
            .filter(|&id| id > 0)
    });
    runtime
        .apis
        .projectile_commands
        .set_presentation(actor.entity, "", display);
}

fn draw_cart(
    runtime: Runtime,
    world: World<'_>,
    actor: native_entity::Actor<'_>,
    position: [f64; 3],
    cart: &Cart,
) {
    let uuid = actor.uuid;
    if release_visuals::cart(runtime, world, actor, position, cart) {
        update_visuals(
            runtime,
            world,
            uuid,
            position,
            (cart.yaw, 0., cart.steering),
            Vec::new(),
        );
        return;
    }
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
    let roll = wheel_angle(uuid, position, cart.speed);
    draw_wheels(&mut parts, log, cart.yaw, roll, 0.74);
    update_visuals(
        runtime,
        world,
        uuid,
        position,
        (cart.yaw, 0.0, cart.steering),
        parts,
    );
}

fn wheel_angle(uuid: [u8; 16], position: [f64; 3], speed: f32) -> f32 {
    let Some(visuals) = VISUALS.get() else {
        return 0.0;
    };
    let Ok(mut visuals) = visuals.lock() else {
        return 0.0;
    };
    let Some(visual) = visuals.get_mut(&uuid) else {
        return 0.0;
    };
    let distance = (position[0] - visual.position[0]).hypot(position[2] - visual.position[2]);
    if distance <= 2.0 && speed.abs() > 0.005 {
        let degrees = (distance / 0.30).to_degrees() as f32;
        visual.wheel_angle = (visual.wheel_angle + degrees.copysign(speed)).rem_euclid(360.0);
    }
    visual.wheel_angle
}

fn draw_wheels(parts: &mut Vec<VisualPart>, state: u32, yaw: f32, roll: f32, spacing: f32) {
    let (sin, cos) = yaw.to_radians().sin_cos();
    for side in [-spacing, spacing] {
        for axle in [-0.55, 0.65] {
            parts.push(VisualPart {
                state,
                translation: [cos * side + sin * axle, -0.39, cos * axle - sin * side],
                rotation: yaw_pitch_quaternion(yaw, roll),
                scale: [0.20, 0.56, 0.51],
            });
        }
    }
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
        controls: None,
        wheel_angle: 0.0,
    });
    if visual.ids.len() != parts.len() {
        for id in visual
            .ids
            .iter()
            .skip(parts.len())
            .copied()
            .filter(|id| *id != 0)
        {
            runtime.apis.displays.remove(world, id);
        }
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
    release_visuals::remove(runtime, world, uuid);
    let visual = VISUALS
        .get_or_init(|| Mutex::new(BTreeMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&uuid);
    if let Some(visual) = visual {
        if let Some(control) = visual.controls {
            runtime.apis.item_displays.remove(world, control.id);
        }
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
fn team_check_target(
    owner_living: bool,
    target: i32,
    controller: Option<i32>,
    has_passengers: impl FnOnce() -> bool,
) -> Option<i32> {
    controller.or_else(|| (owner_living && !has_passengers()).then_some(target))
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
            let controller = entity.controlling_passenger().or_else(|| {
                let operator = entity.seat_occupant(0)?;
                // A siege station's driver seat supplies its controller.
                let bytes = runtime.apis.actors.data(entity)?;
                if bytes.len() > 16 * 1024 {
                    return None;
                }
                match serde_json::from_slice::<ActorData>(&bytes).ok()? {
                    ActorData::Machine(_) => Some(operator),
                    ActorData::Cart(cart) if cart.kind != CartKind::SmallHorse => Some(operator),
                    ActorData::Cart(_) => entities.with_entity(world, operator, |rider| {
                        rider.as_player().map(|_| operator)
                    })?,
                    ActorData::Projectile(_) => None,
                }
            });
            team_check_target(owner_living, target, controller, || {
                !runtime.apis.mobs.passengers(entity).is_empty()
            })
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
    if let Some(blast) = projectile.pending_blast {
        if runtime.apis.effects.queue_mob_explosion(
            world,
            actor.uuid,
            blast.center,
            blast.power,
            false,
            projectile.causing_owner(),
        ) {
            actor.entity.discard();
            return false;
        }
        return true;
    }
    if let Some(job) = &mut projectile.ignition {
        if tick_ignition(runtime, world, job, projectile.fire_radius) {
            let origin = job.explosion;
            let causing = runtime
                .apis
                .mobs
                .by_uuid(world, &projectile.causing_owner());
            let _ = runtime.apis.effects.mob_explosion(
                world,
                origin,
                projectile.blast_power,
                true,
                causing,
            );
            actor.entity.discard();
            return false;
        }
        if let Some(data) = encode_actor(&ActorData::Projectile(projectile.clone())) {
            let _ = actor.set_data(&data);
        }
        return true;
    }
    if projectile.flight_expired()
        || world
            .min_y()
            .is_some_and(|min_y| projectile.position[1] < f64::from(min_y) - 64.0)
    {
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
                && (projectile.allows_pickup() || projectile.creative_pickup())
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
    let mut block = block_hit(runtime, world, previous, end);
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
        let arrow = projectile.ammunition == Ammunition::BallistaBolt;
        let impact = std::array::from_fn(|i| previous[i] + (end[i] - previous[i]) * fraction);
        let mut pierce_exhausted = false;
        let mut ignore_deflection = false;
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
                            if projectile.bolt_pierces()
                                && projectile.hit_count >= projectile.entity_hit_limit()
                            {
                                pierce_exhausted = true;
                                return None;
                            }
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
                            let result = runtime.apis.projectile_contact.entity(
                                actor.entity,
                                owner,
                                target,
                                impact,
                                projectile.impact_damage(speed),
                                arrow,
                                projectile.bolt_pierces(),
                            );
                            ignore_deflection =
                                result == Some(projectile_world::EntityImpact::Continue);
                            let accepted = result
                                .map(|result| result == projectile_world::EntityImpact::Accepted);
                            if accepted == Some(true)
                                && projectile.bolt_has_punch()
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
                            if accepted == Some(true)
                                && projectile.ammunition == Ammunition::BallistaBolt
                            {
                                let _ = owner.notify_arrow_hit(target);
                                bolt_hit_sound(runtime, world, previous);
                            }
                            accepted
                        })
                    })
                    .flatten()
            })
            .flatten();
        if hurt.is_some() || pierce_exhausted {
            let _ = runtime.apis.effects.emit_game_event(
                world,
                "minecraft:projectile_land",
                impact,
                Some(actor.entity.id()),
            );
        }
        if pierce_exhausted {
            actor.entity.discard();
            return false;
        }
        if ignore_deflection {
            if projectile.bolt_pierces() {
                projectile.record_entity_contact(target_id, Some(true));
            }
            continue;
        }
        if hurt == Some(false) && arrow {
            if !projectile.bounce(previous, incoming, fraction) {
                if projectile.allows_pickup() {
                    projectile.drop_pending = true;
                    if let Some(data) = encode_actor(&ActorData::Projectile(projectile.clone()))
                        && actor.set_data(&data)
                    {
                        actor.entity.set_position(projectile.position);
                        clear_visuals(runtime, world, actor.uuid);
                        queue_bolt_drop(world, actor.uuid);
                    }
                } else {
                    actor.entity.discard();
                }
                return false;
            }
            actor.entity.set_position(projectile.position);
            if let Some(data) = encode_actor(&ActorData::Projectile(projectile.clone())) {
                let _ = actor.set_data(&data);
            }
            return true;
        }
        if !projectile.record_entity_contact(target_id, hurt) {
            continue;
        }
        if !projectile.bolt_pierces() && projectile.hit_count >= projectile.entity_hit_limit() {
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
        let arrow = projectile.ammunition == Ammunition::BallistaBolt;
        if !runtime
            .apis
            .projectile_contact
            .block(actor.entity, causing, arrow, hit, impact)
        {
            let _ = runtime.apis.effects.emit_game_event(
                world,
                "minecraft:projectile_land",
                impact,
                Some(actor.entity.id()),
            );
        }
        if arrow {
            let mut state = [UNLOADED_STATE];
            if world.read(&[hit], &mut state) && state[0] != UNLOADED_STATE {
                for segment in 0..8 {
                    let mut position = impact;
                    position[1] += f64::from(segment) * 0.3;
                    let _ = runtime.apis.effects.particles_with_options(
                        world,
                        "minecraft:block",
                        position,
                        [0.45, 0.55, 0.45],
                        0.05,
                        25,
                        ParticleOption::Block(state[0]),
                        None,
                    );
                }
            }
            bolt_hit_sound(runtime, world, impact);
            projectile.embed([hit.x, hit.y, hit.z], impact, incoming);
            actor.entity.set_position(projectile.position);
            if let Some(data) = encode_actor(&ActorData::Projectile(projectile.clone())) {
                let _ = actor.set_data(&data);
            }
            return true;
        }
        if !in_water && projectile.ammunition == Ammunition::FirePot && projectile.fire_radius > 8 {
            projectile.ignition = Some(PendingIgnition {
                block: [hit.x, hit.y, hit.z],
                explosion: previous,
                next_column: 0,
            });
            if let Some(data) = encode_actor(&ActorData::Projectile(projectile.clone()))
                && actor.set_data(&data)
            {
                clear_visuals(runtime, world, actor.uuid);
            }
            return true;
        }
        let queued_blast = !in_water && projectile.blast_power > 64.0;
        if !queued_blast {
            projectile_impact(runtime, world, hit, previous, projectile, in_water);
        }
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
        if queued_blast {
            projectile.pending_blast = Some(PendingBlast {
                center: previous,
                power: projectile.blast_power,
            });
            if let Some(payload) = encode_actor(&ActorData::Projectile(projectile.clone()))
                && actor.set_data(&payload)
            {
                clear_visuals(runtime, world, actor.uuid);
            }
            return true;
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

fn bolt_hit_sound(runtime: Runtime, world: World<'_>, position: [f64; 3]) {
    let _ = runtime.apis.effects.play_sound(
        world,
        position,
        "minecraft:entity.arrow.hit",
        moddedmc_api::abi::SOUND_NEUTRAL,
        1.0,
        1.2 / rand::random::<f32>().mul_add(0.2, 0.9),
    );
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
                    if projectile.creative_pickup() {
                        // Creative-only pickup removes the bolt without issuing
                        // an item; ordinary pickup still uses the durable claim.
                        return runtime.apis.mobs.game_mode(target) == Some(1);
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

fn block_hit(
    runtime: Runtime,
    world: World<'_>,
    from: [f64; 3],
    to: [f64; 3],
) -> Option<BlockContact> {
    runtime
        .apis
        .projectile_contact
        .sweep(world, from, to)
        .map(|contact| BlockContact {
            position: contact.block,
            fraction: contact.fraction,
            loaded: contact.loaded,
        })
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
        |radius| ignite_cells(runtime, world, ignition_cells(position, radius)),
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
    ignite: impl FnOnce(u16),
    explode: impl FnOnce([f64; 3], f32, bool, [u8; 16]),
) {
    if in_water {
        return;
    }
    let fire = projectile.ammunition == Ammunition::FirePot;
    if fire {
        ignite(projectile.fire_radius);
    }
    if projectile.ammunition != Ammunition::Cluster {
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

fn ignition_cells(center: Pos, radius: u16) -> impl Iterator<Item = Pos> {
    let radius = i32::from(radius);
    (-radius..=radius).flat_map(move |dx| {
        (-radius..=radius).flat_map(move |dz| {
            (-3..=3).map(move |dy| Pos {
                x: center.x + dx,
                y: center.y + dy,
                z: center.z + dz,
            })
        })
    })
}

fn tick_ignition(
    runtime: Runtime,
    world: World<'_>,
    job: &mut PendingIgnition,
    radius: u16,
) -> bool {
    const COLUMN_BUDGET: u32 = 96;
    let [x, y, z] = job.block;
    let radius = i32::from(radius);
    let side = (radius as u32) * 2 + 1;
    let columns = side * side;
    let mut cells = Vec::with_capacity(COLUMN_BUDGET as usize * 7);
    for _ in 0..COLUMN_BUDGET {
        if job.next_column == columns {
            break;
        }
        let column_z = job.next_column % side;
        let x = x - radius + (job.next_column / side) as i32;
        let z = z - radius + column_z as i32;
        let pos = Pos { x, y, z };
        let mut state = [UNLOADED_STATE];
        if world.read(&[pos], &mut state) && state[0] != UNLOADED_STATE {
            cells.extend((-3..=3).map(|dy| Pos { y: y + dy, ..pos }));
            job.next_column += 1;
            continue;
        }
        // Skip to the next loaded-chunk candidate in this row.
        job.next_column += ((16 - z.rem_euclid(16)) as u32).min(side - column_z);
    }
    ignite_cells(runtime, world, cells);
    job.next_column == columns
}

fn ignite_cells(runtime: Runtime, world: World<'_>, cells: impl IntoIterator<Item = Pos>) {
    let Some(fire) = runtime.apis.content.state("minecraft:fire") else {
        return;
    };
    let air_states = ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"]
        .into_iter()
        .filter_map(|name| runtime.apis.content.state(name))
        .collect::<Vec<_>>();
    for pos in cells {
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
    let t = segment_aabb_hit(from, to, body.min, body.max, 0.3)?;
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

fn inspect_operator_machine(
    actor: moddedmc_api::entities::Entity<'_>,
) -> Option<moddedmc_api::services::siege_operator::Machine> {
    use moddedmc_api::services::siege_operator as operator;
    let runtime = RUNTIME.get()?;
    let bytes = runtime.apis.actors.data(actor)?;
    let ActorData::Machine(machine) = serde_json::from_slice(&bytes).ok()? else {
        return None;
    };
    if !machine.validate() || machine.health <= 0.0 {
        return None;
    }
    let (kind, phase, range) = match machine.weapon {
        Weapon::Catapult { phase, range, .. } => (
            operator::CATAPULT,
            match phase {
                CatapultPhase::Shot | CatapultPhase::Loading => operator::DRAW,
                CatapultPhase::Loaded => operator::READY_FOR_AMMO,
                CatapultPhase::ProjectileLoaded => operator::LOADED,
                CatapultPhase::Shooting => operator::FIRING,
            },
            range,
        ),
        Weapon::Ballista { phase, .. } => (
            operator::BALLISTA,
            match phase {
                BallistaPhase::Unloaded => operator::DRAW,
                BallistaPhase::Loaded => operator::READY_FOR_AMMO,
                BallistaPhase::ProjectileLoaded => operator::LOADED,
            },
            0.0,
        ),
    };
    Some(operator::Machine {
        owner: machine.owner,
        yaw: machine.yaw,
        pitch: machine.pitch,
        range,
        kind,
        phase,
    })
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
            (Ammunition::Cobble, 0.0, false),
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
            projectile.blast_power = power;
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
                    (!wet && ammunition != Ammunition::Cluster).then_some((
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
    fn projectile_team_target_uses_live_controller_and_living_owner_rules() {
        assert_eq!(team_check_target(true, 10, None, || false), Some(10));
        assert_eq!(team_check_target(false, 10, None, || false), None);
        assert_eq!(team_check_target(true, 10, None, || true), None);
        assert_eq!(team_check_target(false, 10, Some(3), || true), Some(3));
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
