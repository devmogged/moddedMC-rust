use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    block_displays::{self, BlockDisplays},
    commands::{self, Argument, Commands, Node},
    containers::{self, Containers},
    content::{
        self, Block, BlockUpdate, Content, ContentEvent, Placement, ShapeBox, State, World,
        WorldExtension,
    },
    crafting::{self, Crafting},
    effects::{self, Effects},
    entities::{
        self, ENTITY_LIVING, ENTITY_PLAYER, Entities, EntitiesExtension, Entity, EntityChange,
    },
    interaction::{
        self, BlockUseResult, Interaction, InteractionExtension, ItemUse, ItemUseResult, UseBlock,
        UseOnBlock, UseResult,
    },
    item_input::{self, ItemInput},
    items::{self, Item, Items},
    resources::{self, Resources},
    stacks::{self, Displays, ItemStacks},
    tags::{self, Tags},
};
use serde::{Deserialize, Serialize};

mod addon_arm;
mod addon_arm_io;
mod addon_assembly;
mod addon_bearings;
mod addon_burner_hats;
mod addon_contraption;
mod addon_fan;
mod addon_heat;
mod addon_item_input;
mod addon_item_output;
mod addon_kinetics;
mod addon_mounted_energy;
mod addon_pumps;
mod addon_stationary_energy;
mod addon_stationary_item_output;
mod addon_transport;
mod addon_unpack;
mod addon_wrench;
mod advancements;
mod analog_lever;
mod arm;
mod arm_display;
mod attribute_filter;
mod basin;
mod basin_heat;
mod basin_inventory;
mod bearing;
mod belt;
mod belt_casing;
mod belt_inventory;
mod belt_movement;
mod belt_tunnel;
mod blaze_burner;
mod bracket;
mod brass_diodes;
mod brass_tunnel;
mod cart_assembler_mounted;
mod cart_assembler_movement;
mod cart_assembler_rail;
mod cart_couplings;
mod chain_drive;
mod chassis;
mod chute;
mod clipboard;
mod collider;
mod content_observer;
mod contraption;
mod contraption_controls;
mod crafter;
mod creative_crate;
mod crusher;
mod cuckoo_clock;
mod decor;
mod deployer;
mod depot;
mod desk_bell;
mod directed_detector;
mod display_board;
mod display_link;
mod display_model;
mod display_value_list;
mod diving;
mod door_control;
mod drill;
mod elevator;
mod encased_cogwheel;
mod experience_materials;
mod extendo_grip;
mod fan;
mod filtering;
mod food;
mod funnel;
mod item_hatch;
mod item_vault;
mod large_bells;
mod lectern_controller;
mod linked_controller;
mod mounted_bells;
mod mounted_burners;
mod mounted_contacts;
mod mounted_dispensing;
mod nixie_tube;
mod placard;
mod redstone_link;
mod redstone_memory;
mod release_armor;
mod release_block_components;
mod release_block_defaults;
mod release_block_landings;
mod release_block_shapes;
mod release_catalog;
mod release_comparators;
mod release_damage_keys;
mod release_drink_timing;
mod release_factories;
mod release_fluids;
mod release_item_maps;
mod release_item_stack_limits;
mod release_layouts;
mod release_machine_owners;
mod release_machine_recipes;
mod release_repair;
mod release_saved_fields;
mod release_scalar_components;
mod release_settings;
mod release_stress;
mod release_support;
mod release_tool_properties;
mod sequenced_gearshift;
mod server_settings;
mod signal_displays;
mod toolbox;
mod value_settings;
mod valve_handle;
mod wireless_inputs;
// WS-2 Create fluids
mod addon_polishing;
mod addon_recipe_conversion;
mod backtank;
mod fluids;
mod flywheel;
mod gantry;
mod glue;
mod goggles;
mod hand_crank;
mod harvester;
mod kinetic_gauge;
mod kinetic_gauge_visual;
mod kinetics;
mod large_water_wheel;
mod list_filter;
mod logistics_address;
mod logistics_categories;
mod logistics_chain;
mod logistics_chain_routes;
mod logistics_checkout;
mod logistics_config;
mod logistics_factory;
mod logistics_network;
mod logistics_order;
mod logistics_package;
mod logistics_package_entity;
mod logistics_packager;
mod logistics_port;
mod logistics_shop;
mod logistics_stock;
mod logistics_table;
mod logistics_transport;
mod manual_application;
mod manual_machine_pickup;
mod metal_ladder;
mod millstone;
mod mixer;
mod piston;
mod plough;
mod portable_interface;
mod portable_storage;
mod potato_cannon;
mod press;
mod processing_recipes;
mod pulley;
mod release_display_parts;
mod release_materials;
mod release_models;
mod release_simple_terrain;
mod sail;
mod sandpaper;
mod saw;
mod saw_processing;
mod schematic;
mod seat;
mod shaft_casing;
mod sliding_door;
mod sliding_door_service;
mod sliding_door_visual;
mod speed_controller;
mod steam_engine;
mod steam_whistle;
mod sticker;
mod symmetry_wand;
mod threshold_observables;
mod threshold_switch;
mod train_trapdoor;
mod trains;
mod water_wheel;
mod weighted_ejector;
mod worldgen;
mod wrench_rotate;
mod wrenchable;
mod zinc;

use kinetics::{Be, FACES, Kind, Kinetics, Level, face_axis, offset};

const AXES: [&str; 3] = ["x", "y", "z"];
const DIRECTIONS: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
const SHAFT: &str = "create:shaft";
const SMALL: &str = "create:cogwheel";
const LARGE: &str = "create:large_cogwheel";
const MOTOR: &str = "create:creative_motor";
const GEARBOX: &str = "create:gearbox";
const CLUTCH: &str = "create:clutch";
const GEARSHIFT: &str = "create:gearshift";
const ENCASED_SHAFT: &str = "create:andesite_encased_shaft";
const BRASS_ENCASED_SHAFT: &str = "create:brass_encased_shaft";
const CASING: &str = "create:andesite_casing";
const BRASS_CASING: &str = "create:brass_casing";
const RAILWAY_CASING: &str = "create:railway_casing";
const BRASS_INGOT: &str = "create:brass_ingot";
const ZINC_INGOT: &str = "create:zinc_ingot";
const COPPER_CASING: &str = "create:copper_casing";
const TURNTABLE: &str = "create:turntable";
const ANDESITE_ALLOY: &str = "create:andesite_alloy";
const WRENCH: &str = "create:wrench";
const BRACKETED: &str = "create:simple_kinetic";
/// `CreativeMotorBlockEntity.MAX_SPEED`.
const MAX_SPEED: i32 = 256;
/// `SharedProperties.stone()`.
const STONE: &str = "minecraft:andesite";

static CONTENT: OnceLock<Content> = OnceLock::new();
static COMMANDS: OnceLock<Commands> = OnceLock::new();
static ITEMS: OnceLock<Items> = OnceLock::new();
static ITEM_INPUT: OnceLock<ItemInput> = OnceLock::new();
static ENTITIES: OnceLock<Entities> = OnceLock::new();
static INTERACTION: OnceLock<Interaction> = OnceLock::new();
static CRAFTING: OnceLock<Crafting> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();
static DISPLAYS: OnceLock<Displays> = OnceLock::new();
static BLOCK_DISPLAYS: OnceLock<BlockDisplays> = OnceLock::new();
static EFFECTS: OnceLock<Effects> = OnceLock::new();
static CONTAINERS: OnceLock<Containers> = OnceLock::new();
static RESOURCES: OnceLock<Resources> = OnceLock::new();
static TAGS: OnceLock<Tags> = OnceLock::new();
static STATES: OnceLock<StateIds> = OnceLock::new();
/// Each loaded world's kinetic block entities and networks, by `World::id`.
static WORLDS: Mutex<Option<HashMap<usize, Kinetics>>> = Mutex::new(None);
/// Lock-free cache of world IDs confirmed to have no loaded Create kinetics or saved train data.
static EMPTY_WORLDS: [std::sync::atomic::AtomicUsize; 4] =
    [const { std::sync::atomic::AtomicUsize::new(0) }; 4];

fn is_empty_world(id: usize) -> bool {
    id != 0
        && EMPTY_WORLDS
            .iter()
            .any(|slot| slot.load(std::sync::atomic::Ordering::Acquire) == id)
}

fn mark_empty_world(id: usize) {
    if id == 0 || is_empty_world(id) {
        return;
    }
    if let Some(slot) = EMPTY_WORLDS
        .iter()
        .find(|slot| slot.load(std::sync::atomic::Ordering::Acquire) == 0)
    {
        slot.store(id, std::sync::atomic::Ordering::Release);
    } else {
        EMPTY_WORLDS[id % EMPTY_WORLDS.len()].store(id, std::sync::atomic::Ordering::Release);
    }
}

fn clear_empty_world(id: usize) {
    if id == 0 {
        return;
    }
    for slot in &EMPTY_WORLDS {
        if slot.load(std::sync::atomic::Ordering::Acquire) == id {
            slot.store(0, std::sync::atomic::Ordering::Release);
        }
    }
}

type Relay = fn(u8) -> Kind;
const RELAYS: [(&str, &str, Relay); 3] = [
    (SHAFT, "Shaft", Kind::Shaft),
    (SMALL, "Cogwheel", Kind::Small),
    (LARGE, "Large Cogwheel", Kind::Large),
];

/// `axis=` blockstate rotations Create's `axisBlock` generator writes: x, y, z.
const AXIS_ROTATIONS: [(i16, i16); 3] = [(90, 90), (0, 0), (90, 180)];

struct Create;

impl Mod for Create {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let content = content::require()?;
        goggles::start()?;
        addon_kinetics::require()?;
        worldgen::require()?;
        addon_bearings::require()?;
        addon_heat::require()?;
        addon_fan::require()?;
        addon_pumps::require()?;
        fluids::addon_tanks::require()?;
        content.require_extension(WorldExtension::ContentEntityTransaction)?;
        content.require_extension(WorldExtension::ContentEntityReplacement)?;
        content.require_replaced()?;
        content.require_block_material()?;
        content.require_block_itemless()?;
        content.require_block_entityless()?;
        content.require_comparator_output()?;
        content.require_dynamic_comparator_output()?;
        content.require_extension(WorldExtension::CompareTransition)?;
        decor::require()?;
        food::require()?;
        extendo_grip::require()?;
        release_armor::require()?;
        diving::require()?;
        release_catalog::require()?;
        schematic::cannon::require()?;
        weighted_ejector::custody::require()?;
        weighted_ejector::living::require()?;
        metal_ladder::require()?;
        fluids::tank_connectivity::require()?;
        fluids::open_end_runtime::require()?;
        water_wheel::require()?;
        press::require()?;
        content.require_extension(WorldExtension::NeighborSignal)?;
        content.require_extension(WorldExtension::GameTime)?;
        content.require_extension(WorldExtension::EntityTicking)?;
        content.require_extension(WorldExtension::BestNeighborSignal)?;
        content.require_extension(WorldExtension::Signal)?;
        content.require_extension(WorldExtension::Destroy)?;
        content.require_extension(WorldExtension::FaceSturdy)?;
        content.require_extension(WorldExtension::SupportFaces)?;
        content.require_extension(WorldExtension::CollisionShape)?;
        content.require_extension(WorldExtension::Outline)?;
        content.require_state_shapes()?;
        content.require_extension(WorldExtension::MovementProperties)?;
        content.require_extension(WorldExtension::DescribeState)?;
        content.require_extension(WorldExtension::FluidId)?;
        content.require_extension(WorldExtension::BlockEntities)?;
        content.require_extension(WorldExtension::Survival)?;
        content.require_extension(WorldExtension::Dimension)?;
        content.require_extension(WorldExtension::BlockDrops)?;
        content.require_extension(WorldExtension::BlockTransformer)?;
        content.require_extension(WorldExtension::RedstoneConductor)?;
        content.require_extension(WorldExtension::PlayerActorBlockDrops)?;
        content.require_extension(WorldExtension::NeighborShapes)?;
        content.require_extension(WorldExtension::DoorOpen)?;
        content.require_extension(WorldExtension::ContentEntityTransaction)?;
        let _ = CONTENT.set(content);
        // WS-3: save-global Create railway data through the generic ABI.
        trains::require_saved()?;
        let _ = COMMANDS.set(commands::require()?);
        release_fluids::start_bucket_items()?;
        let _ = ITEMS.set(items::require()?);
        experience_materials::require()?;
        crusher::require()?;
        large_bells::require()?;
        linked_controller::require()?;
        toolbox::require()?;
        logistics_package::require()?;
        logistics_package_entity::require()?;
        potato_cannon::require()?;
        moddedmc_api::player_transactions::require_durable_block_overflow_give()?;
        moddedmc_api::multi_entity_cas::require_player_cells()?;
        logistics_config::require()?;
        trains::schedule_mail::require()?;
        logistics_network::require()?;
        logistics_checkout::require()?;
        logistics_port::require(content)?;
        let entities = entities::require()?;
        entities.require_registry_id()?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::Players)?;
        entities.require_extension(EntitiesExtension::PlayerInventory)?;
        entities.require_extension(EntitiesExtension::PlayerFlight)?;
        entities.require_extension(EntitiesExtension::Movement)?;
        entities.require_extension(EntitiesExtension::Data)?;
        entities.require_extension(EntitiesExtension::MayBuild)?;
        entities.require_extension(EntitiesExtension::Carriers)?;
        entities.require_extension(EntitiesExtension::Damage)?;
        entities.require_extension(EntitiesExtension::PlayerFloatingTicks)?;
        let _ = ENTITIES.set(entities);
        let interaction = interaction::require()?;
        interaction.require_extension(InteractionExtension::BlockUse)?;
        interaction.require_extension(InteractionExtension::HandBlockTransaction)?;
        interaction.require_extension(InteractionExtension::HandBlockStateTransaction)?;
        interaction.require_extension(InteractionExtension::ItemUse)?;
        interaction.require_extension(InteractionExtension::VanillaItemUse)?;
        interaction.require_extension(InteractionExtension::PreBlockUse)?;
        interaction.require_extension(InteractionExtension::BlockAttackStart)?;
        interaction.require_extension(InteractionExtension::PreUseRay)?;
        interaction.require_extension(InteractionExtension::PreLivingUse)?;
        interaction.require_extension(InteractionExtension::PlaceHeldBlock)?;
        interaction.require_extension(InteractionExtension::Exhaustion)?;
        interaction.require_extension(InteractionExtension::Redstone)?;
        interaction.require_extension(InteractionExtension::PlayerWillDestroy)?;
        interaction.require_extension(InteractionExtension::PlayerDestroyed)?;
        interaction.require_extension(InteractionExtension::PlayerPlaced)?;
        let _ = INTERACTION.set(interaction);
        let effects = effects::require()?;
        effects.require_entity_sound()?;
        effects.require_block_hit_sound()?;
        let _ = drill::BREAK_PROGRESS.set(moddedmc_api::block_break_progress::require()?);
        effects.require_entity_audio()?;
        effects.require_block_explosion()?;
        effects.require_item_stack_particles()?;
        effects.require_particle_options()?;
        let _ = EFFECTS.set(effects);
        let item_stacks = stacks::require()?;
        item_stacks.require_extension(stacks::StacksExtension::Component)?;
        item_stacks.require_extension(stacks::StacksExtension::Fuel)?;
        item_stacks.require_damage()?;
        let _ = STACKS.set(item_stacks);
        let crafting = crafting::require()?;
        crafting.require_discover_recipe()?;
        let _ = CRAFTING.set(crafting);
        backtank::start()?;
        let item_input = item_input::require()?;
        item_input.require_output()?;
        let _ = ITEM_INPUT.set(item_input);
        let _ = DISPLAYS.set(stacks::require_displays()?);
        display_model::start()?;
        seat::require()?;
        deployer::start_display_alternatives();
        deployer::require()?;
        belt_inventory::start()?;
        let _ = BLOCK_DISPLAYS.set(block_displays::require()?);
        let _ = CONTAINERS.set(containers::require()?);
        let _ = RESOURCES.set(resources::require()?);
        let _ = TAGS.set(tags::require()?);
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let content = CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?;
        display_link::publish(registry)?;
        worldgen::register(registry)?;
        processing_recipes::read_server_settings();
        processing_recipes::milling_guide::publish(registry)?;
        processing_recipes::basin_guide::publish(registry)?;
        signal_displays::publish(registry)?;
        wireless_inputs::publish(registry)?;
        threshold_observables::publish(registry)?;
        value_settings::publish(registry)?;
        addon_kinetics::publish(registry)?;
        addon_mounted_energy::publish(registry)?;
        trains::schedule_conditions::publish(registry)?;
        trains::track_service::publish(registry)?;
        metal_ladder::publish(registry)?;
        flywheel::publish(registry)?;
        sliding_door_service::publish(registry)?;
        addon_contraption::publish(registry)?;
        addon_bearings::publish(registry)?;
        addon_heat::publish(registry)?;
        addon_burner_hats::publish(registry)?;
        addon_arm::publish(registry)?;
        addon_unpack::publish(registry)?;
        addon_arm_io::publish(registry)?;
        addon_fan::publish(registry)?;
        fluids::addon_open_pipe::publish(registry)?;
        crusher::publish(registry)?;
        addon_recipe_conversion::publish(registry)?;
        sandpaper::publish(registry)?;
        addon_polishing::publish(registry)?;
        addon_item_input::publish(registry)?;
        addon_item_output::publish(registry)?;
        addon_stationary_item_output::publish(registry)?;
        fluids::addon_exchange::publish(registry)?;
        addon_transport::publish(registry)?;
        belt_inventory::publish(registry)?;
        addon_assembly::publish(registry)?;
        addon_wrench::publish(registry)?;
        addon_stationary_energy::publish(registry)?;
        addon_pumps::publish(registry)?;
        fluids::addon_tanks::publish(registry)?;
        ITEMS
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .add_item(
                registry,
                &Item {
                    id: ANDESITE_ALLOY,
                    display_name: "Andesite Alloy",
                    carrier: "minecraft:iron_ingot",
                    model: "create:item/andesite_alloy",
                },
            )?;
        for (id, name, model) in [
            (BRASS_INGOT, "Brass Ingot", "create:item/brass_ingot"),
            (ZINC_INGOT, "Zinc Ingot", "create:item/zinc_ingot"),
        ] {
            ITEMS
                .get()
                .ok_or(RegistrationError::InvalidDefinition)?
                .add_item(
                    registry,
                    &Item {
                        id,
                        display_name: name,
                        carrier: "minecraft:iron_ingot",
                        model,
                    },
                )?;
        }
        ITEMS
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .add_item(
                registry,
                &Item {
                    id: "create:brass_nugget",
                    display_name: "Brass Nugget",
                    carrier: "minecraft:iron_nugget",
                    model: "create:item/brass_nugget",
                },
            )?;
        register_relays(content, registry)?;
        flywheel::register(*content, registry)?;
        register_motor(content, registry)?;
        crafter::register(*content, registry)?;
        water_wheel::register(*content, registry)?;
        large_water_wheel::register(*content, registry)?;
        hand_crank::register(*content, registry)?;
        valve_handle::register(*content, registry)?;
        speed_controller::register(*content, registry)?;
        encased_cogwheel::register(*content, registry)?;
        chain_drive::register(*content, registry)?;
        register_casings(content, registry)?;
        zinc::register(*content, registry)?;
        experience_materials::register(*content, registry)?;
        decor::register(*content, registry)?;
        release_item_maps::register(registry)?;
        food::register(registry)?;
        release_armor::register(registry)?;
        diving::register(registry)?;
        release_catalog::register(*content, registry)?;
        for &id in release_simple_terrain::ENTITYLESS {
            content.set_block_entityless(registry, id)?;
        }
        cart_assembler_mounted::register(registry)?;
        fluids::world_liquids::register(registry)?;
        metal_ladder::register(*content, registry)?;
        for (path, name) in [
            ("sturdy_sheet", "Sturdy Sheet"),
            ("unprocessed_obsidian_sheet", "Unprocessed Obsidian Sheet"),
        ] {
            ITEMS
                .get()
                .ok_or(RegistrationError::InvalidDefinition)?
                .add_item(
                    registry,
                    &Item {
                        id: &format!("create:{path}"),
                        display_name: name,
                        carrier: "minecraft:paper",
                        model: &format!("create:item/{path}"),
                    },
                )?;
        }
        // WS-3: official Create 6.0.10 track blockstates and placement.
        trains::register(content, registry)?;
        trains::register_saved(*content, registry)?;
        belt::register(content, registry)?;
        belt_tunnel::register(*content, registry)?;
        arm::register(*content, registry)?;
        threshold_switch::register(*content, registry)?;
        content_observer::register(*content, registry)?;
        redstone_link::register(*content, registry)?;
        lectern_controller::register(*content, registry)?;
        analog_lever::register(*content, registry)?;
        brass_diodes::register(*content, registry)?;
        redstone_memory::register(*content, registry)?;
        contraption_controls::register(*content, registry)?;
        sequenced_gearshift::register(*content, registry)?;
        desk_bell::register(*content, registry)?;
        large_bells::register(*content, registry)?;
        item_vault::register(*content, registry)?;
        item_hatch::register(*content, registry)?;
        creative_crate::register(*content, registry)?;
        toolbox::register(*content, registry)?;
        clipboard::register(*content, registry)?;
        placard::register(*content, registry)?;
        nixie_tube::register(*content, registry)?;
        display_link::register(*content, registry)?;
        display_board::register(*content, registry)?;
        logistics_packager::register(*content, registry)?;
        logistics_port::register(*content, registry)?;
        logistics_chain::register(*content, registry)?;
        logistics_stock::register(*content, registry)?;
        logistics_factory::register(*content, registry)?;
        logistics_table::register(*content, registry)?;
        logistics_network::register(registry)?;
        portable_interface::register(*content, registry)?;
        depot::register(*content, registry)?;
        weighted_ejector::custody::register(registry)?;
        schematic::register(registry)?;
        schematic::cannon::register(registry)?;
        weighted_ejector::stack_setting::register()?;
        deployer::register(*content, registry)?;
        chute::register(*content, registry)?;
        funnel::register(*content, registry)?;
        press::register(*content, registry)?;
        saw::register(*content, registry)?;
        basin::register(*content, registry)?;
        mixer::register(*content, registry)?;
        blaze_burner::register(*content, registry)?;
        // WS-2 Create fluids
        fluids::blocks::register(*content, registry)?;
        bracket::register(*content, registry)?;
        fluids::tank_runtime::register(*content, registry)?;
        fluids::tank_connectivity::register(registry)?;
        content.on_replaced(registry, content_replaced)?;
        fluids::item_drain::register(*content, registry)?;
        fluids::spout::register(*content, registry)?;
        fluids::valve::register(*content, registry)?;
        fluids::hose_pulley::register(*content, registry)?;
        fan::register(*content, registry)?;
        bearing::register(*content, registry)?;
        sail::register(*content, registry)?;
        piston::register(*content, registry)?;
        gantry::register(*content, registry)?;
        pulley::register(*content, registry)?;
        elevator::register(*content, registry)?;
        chassis::register(*content, registry)?;
        sticker::register(*content, registry)?;
        glue::register(registry)?;
        goggles::register(registry)?;
        backtank::register(*content, registry)?;
        kinetic_gauge::register(*content, registry)?;
        cuckoo_clock::register(*content, registry)?;
        // The SDK has one dynamic comparator callback per module. Register
        // every affected block together, after their content exists.
        let comparator_blocks: Vec<_> = [
            backtank::COPPER,
            backtank::NETHERITE,
            kinetic_gauge::SPEED,
            kinetic_gauge::STRESS,
            logistics_stock::REQUESTER,
            logistics_packager::PACKAGER,
            logistics_packager::REPACKAGER,
            depot::ID,
            basin::ID,
            item_vault::ID,
            trains::station::ID,
            fluids::tank_runtime::ID,
            fluids::tank_runtime::CREATIVE_ID,
        ]
        .into_iter()
        .chain(logistics_port::blocks())
        .chain(toolbox::blocks())
        .collect();
        content.on_comparator_output(registry, &comparator_blocks, |world, pos, state| {
            if fluids::runtime::is_tank(state) {
                return fluids::tank_runtime::comparator_output(world, pos);
            }
            if CONTENT
                .get()
                .is_some_and(|&content| trains::station::is_station_state(content, state))
            {
                return trains::station::comparator_output(world, pos);
            }
            let Some(states) = states() else { return 0 };
            match states.by_id.get(&state).map(|known| known.block) {
                Some(backtank::COPPER | backtank::NETHERITE) => {
                    backtank::comparator_output(world, pos, state)
                }
                Some(kinetic_gauge::SPEED | kinetic_gauge::STRESS) => {
                    kinetic_gauge::comparator_output(world, pos)
                }
                Some(depot::ID) => depot::comparator_output(world, pos),
                Some(basin::ID) => basin::comparator_output(world, pos),
                Some(item_vault::ID) => item_vault::comparator_output(world, pos, states),
                _ if toolbox::is_toolbox(state) => toolbox::comparator_output(world, pos),
                _ => logistics_stock::logistics_comparator(world, pos, state),
            }
        })?;
        seat::register(*content, registry)?;
        drill::register(*content, registry)?;
        harvester::register(*content, registry)?;
        plough::register(*content, registry)?;
        steam_engine::register(*content, registry)?;
        steam_whistle::register(*content, registry)?;
        millstone::register(*content, registry)?;
        let machine_io = ITEM_INPUT
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?;
        let millstone = millstone::automation(machine_io);
        let basin = millstone.map(|_| basin::ID);
        let input_blocks: Vec<_> = [
            crafter::ID,
            belt_tunnel::ID,
            belt_tunnel::BRASS,
            item_vault::ID,
            creative_crate::ID,
            logistics_packager::PACKAGER,
            logistics_packager::REPACKAGER,
            logistics_stock::TICKER,
            portable_interface::STORAGE,
            trains::station::ID,
        ]
        .into_iter()
        .chain(logistics_port::blocks())
        .chain(toolbox::blocks())
        .chain(millstone)
        .chain(basin)
        .collect();
        machine_io.register(registry, &input_blocks, receive_item)?;
        if let Some(block) = millstone {
            let blocks = std::iter::once(block).chain(basin).collect::<Vec<_>>();
            machine_io.register_hopper_transfer(registry, &blocks, |request| {
                if basin::automation::matches(request.state) {
                    request.dispatch(basin::automation::offer, basin::automation::take)
                } else {
                    request.dispatch(millstone::offer, millstone::take)
                }
            })?;
        }
        machine_io.register_outputs(
            registry,
            std::iter::once((item_vault::ID, item_vault::HOST_OUTPUT_SLOTS))
                .chain(millstone.map(|id| (id, release_layouts::MILLSTONE_OUTPUT.advertised())))
                .chain(basin.map(|block| (block, basin::automation::SLOTS)))
                .chain([(creative_crate::ID, 2)])
                .chain([(trains::station::ID, 1)])
                .chain([
                    (logistics_packager::PACKAGER, 1),
                    (logistics_packager::REPACKAGER, 1),
                    (logistics_stock::TICKER, logistics_checkout::CAPACITY as u32),
                    (
                        portable_interface::STORAGE,
                        portable_storage::HOST_OUTPUT_SLOTS,
                    ),
                ])
                .chain(logistics_port::blocks().map(|block| (block, 18)))
                .chain(toolbox::blocks().map(|block| (block, toolbox::SLOTS as u32))),
            extract_item,
        )?;
        // Pure item plans extend the input and output callbacks already staged above.
        basin::automation::register(registry, basin.is_some())?;
        let item_input = ITEM_INPUT
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?;
        if item_input.require_output_candidates().is_ok() {
            item_input.register_output_candidates(
                registry,
                &[portable_interface::STORAGE],
                portable_storage::output_candidates,
            )?;
        }
        crusher::register(*content, registry)?;
        moddedmc_api::block_physics::MaterialProfile::register(
            release_materials::MATERIALS,
            *content,
            registry,
        )?;
        ITEMS
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .add_item(
                registry,
                &Item {
                    id: WRENCH,
                    display_name: "Wrench",
                    carrier: "minecraft:stick",
                    model: "create:item/wrench",
                },
            )?;
        cart_assembler_mounted::portable::register(registry)?;
        cart_couplings::register(registry)?;
        ITEMS
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .add_item(
                registry,
                &Item {
                    id: belt::BELT_CONNECTOR,
                    display_name: "Mechanical Belt",
                    carrier: "minecraft:leather",
                    model: "create:item/belt_connector",
                },
            )?;
        let interaction = INTERACTION
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?;
        interaction.on_use_on_block(registry, use_on_block)?;
        interaction.on_pre_use_on_block(registry, pre_use_on_block)?;
        interaction.on_pre_use_living(registry, |context| {
            let result = trains::use_conductor(context);
            if result == UseResult::Pass {
                logistics_stock::use_seated_keeper(context)
            } else {
                result
            }
        })?;
        interaction.on_block_attack_start(registry, |ctx| {
            clipboard::attack_start(ctx) || toolbox::attack_start(ctx)
        })?;
        interaction.on_pre_use_ray(registry, |context| {
            weighted_ejector::targeting::use_ray(context)
                || cart_assembler_rail::pre_use(context)
                || logistics_chain::pre_use_ray(context)
                || schematic::use_ray(context)
                || symmetry_wand::use_ray(context)
                || trains::relocation::pre_use_ray(context)
                || trains::portable::pre_use_ray(context)
                || trains::pre_use_cab_ray(context)
                || logistics_stock::use_cooler_keeper(context)
        })?;
        interaction.on_item_use(registry, item_use)?;
        sandpaper::register(registry)?;
        list_filter::register(registry)?;
        linked_controller::register(registry)?;
        trains::register_cab_instruments(registry)?;
        attribute_filter::register(registry)?;
        logistics_package::register(registry)?;
        logistics_package_entity::register(registry)?;
        potato_cannon::register(registry)?;
        symmetry_wand::register(registry)?;
        extendo_grip::register_mining(registry)?;
        interaction.on_vanilla_use_on_block(registry, manual_application::use_on_block)?;
        interaction.on_use_block(registry, use_block)?;
        interaction.on_redstone(registry, redstone_signal, redstone_connects)?;
        interaction.on_player_will_destroy(registry, player_will_destroy)?;
        interaction.on_player_destroyed(registry, toolbox::player_destroyed)?;
        interaction.on_player_placed(registry, player_placed)?;
        interaction.on_block_item_placed(registry, backtank::placed_stack)?;
        goggles::register_providers(registry)?;
        content.on_tick(registry, tick)?;
        ENTITIES
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .on_entity_inside(registry, entity_inside)?;

        COMMANDS
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .add(
                registry,
                "kinetics",
                "Read a kinetic block or change a creative motor's RPM",
                2,
                &[
                    number(None, "x", -30_000_000, 30_000_000, None),
                    number(Some(0), "y", -2_048, 2_047, None),
                    number(Some(1), "z", -30_000_000, 30_000_000, Some(0)),
                    number(Some(2), "rpm", -MAX_SPEED, MAX_SPEED, Some(1)),
                ],
            )?;
        // WS-2: read Create's exact pipe state for behavioral scenarios.
        // WS-3: read-only track state inspection for placement/restart scenarios.
        COMMANDS
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .add(
                registry,
                "fluidpipe",
                "Inspect the registered state of a Create fluid pipe or pump",
                2,
                &[
                    number(None, "x", -30_000_000, 30_000_000, None),
                    number(Some(0), "y", -2_048, 2_047, None),
                    number(Some(1), "z", -30_000_000, 30_000_000, Some(200)),
                ],
            )?;
        COMMANDS
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .add(
                registry,
                "track",
                "Inspect a loaded Create railway track blockstate",
                2,
                &[
                    number(None, "x", -30_000_000, 30_000_000, None),
                    number(Some(0), "y", -2_048, 2_047, None),
                    number(Some(1), "z", -30_000_000, 30_000_000, Some(2)),
                ],
            )?;
        // WS-3: read the saved railway root, or rebuild at a known-dimension
        // admin command position while world callback dimension is unavailable.
        for (name, help, tag) in [
            ("railway", "Inspect stored Create railway networks", 3),
            (
                "railwaybuild",
                "Build and save a Create railway at a rail position",
                4,
            ),
            (
                "station",
                "Inspect a Create train station and its track connection",
                5,
            ),
            (
                "trainsignal",
                "Inspect a Create train signal and its aspect",
                6,
            ),
            (
                "traindisplay",
                "Inspect the live data available to Create train display sources",
                7,
            ),
        ] {
            COMMANDS
                .get()
                .ok_or(RegistrationError::InvalidDefinition)?
                .add(
                    registry,
                    name,
                    help,
                    2,
                    &[
                        number(None, "x", -30_000_000, 30_000_000, None),
                        number(Some(0), "y", -2_048, 2_047, None),
                        number(Some(1), "z", -30_000_000, 30_000_000, Some(tag)),
                    ],
                )?;
        }
        Ok(())
    }

    fn menu_click(&self, player: moddedmc_api::Player<'_>, action: &str) {
        door_control::click(&player, action);
        linked_controller::click(&player, action);
        toolbox::click(&player, action);
        display_link::click(&player, action);
        value_settings::click(&player, action);
        brass_diodes::click(&player, action);
        sequenced_gearshift::click(&player, action);
        contraption_controls::floors::click(&player, action);
        clipboard::click(&player, action);
        schematic::click(&player, action);
        symmetry_wand::click(&player, action);
        schematic::cannon::click(&player, action);
        logistics_config::click(&player, action);
        trains::schedule_mail::click(&player, action);
        trains::train_names::click(&player, action);
        logistics_stock::click(&player, action);
        logistics_shop::click(&player, action);
        logistics_factory::click(&player, action);
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let Some((content, commands)) = CONTENT.get().zip(COMMANDS.get()) else {
            return 0;
        };
        let (Some(x), Some(y), Some(z)) = (
            commands.integer(&command, "x"),
            commands.integer(&command, "y"),
            commands.integer(&command, "z"),
        ) else {
            return 0;
        };
        let Some(world) = content.command_world(&command) else {
            return 0;
        };
        let pos = Pos { x, y, z };
        if tag == 200 {
            match fluids::runtime::inspect(world, pos) {
                Some(selector) => command.reply(&format!(
                    "{selector} at {x} {y} {z}{}",
                    fluids::runtime::pressure_text(world, pos)
                )),
                None => command.reply("There is no loaded Create fluid block at that position"),
            }
            return 1;
        }
        if tag == 7 {
            return with_world(world, |kinetics| {
                let runtime = &kinetics.train_runtime;
                let station = runtime.station_name(pos);
                let predictions = station
                    .map(|name| trains::display_data::prepare(name, 16))
                    .unwrap_or_default();
                let data = serde_json::json!({
                    "station": station,
                    "present": runtime.present_train(pos),
                    "observed": runtime.observed_train_name(pos),
                    "predictions": predictions,
                });
                command.reply(&format!("Train display: {data}"));
                1
            });
        }
        if tag == 5 {
            if let Some(description) = trains::station::describe(world, *content, pos) {
                command.reply(&description);
                return 1;
            }
            command.reply("There is no loaded Create train station at that position");
            return 0;
        }
        if tag == 6 {
            if let Some(description) = trains::signal::describe(world, *content, pos) {
                command.reply(&description);
                return 1;
            }
            command.reply("There is no loaded Create train signal at that position");
            return 0;
        }
        if tag == 3 || tag == 4 {
            let result = if tag == 3 {
                trains::summary(&world)
            } else {
                trains::rebuild_at(&world, &command, *content, pos)
            };
            match result {
                Ok(message) => {
                    command.reply(&message);
                    return 1;
                }
                Err(message) => {
                    command.reply(&message);
                    return 0;
                }
            }
        }
        let mut state = [0];
        if !world.read(&[pos], &mut state) {
            return 0;
        }
        // WS-3: exact internal Create track selector, without vanilla command parsing.
        if tag == 2 {
            if let Some(selector) = trains::describe_state(*content, state[0]) {
                command.reply(&format!("{selector} at {x} {y} {z}"));
                return 1;
            }
            command.reply("There is no loaded Create track at that position");
            return 0;
        }
        let Some(states) = states() else {
            return 0;
        };
        let Some(known) = states.by_id.get(&state[0]).filter(|s| s.kind.is_some()) else {
            command.reply("There is no loaded kinetic block at that position");
            return 0;
        };
        with_world(world, |kinetics| {
            if tag == 1 {
                let Some(rpm) = commands.integer(&command, "rpm") else {
                    return 0;
                };
                if !matches!(known.kind, Some(Kind::Motor(_))) {
                    command.reply("Only creative motors generate rotation");
                    return 0;
                }
                kinetics.set_generated(&mut WorldLevel { world, states }, pos, rpm);
                flush(world, kinetics);
            }
            let Some(be) = kinetics.get(pos) else {
                command.reply("Kinetic block entity is unavailable");
                return 0;
            };
            let overstressed = if be.overstressed { " Overstressed" } else { "" };
            command.reply(&format!(
                "{} at {x} {y} {z} Speed={} Stress={} Capacity={}{overstressed}",
                known.selector, be.speed, be.stress, be.capacity
            ));
            1
        })
    }
}

fn with_world<T>(world: World<'_>, f: impl FnOnce(&mut Kinetics) -> T) -> T {
    let id = world.id();
    clear_empty_world(id);
    let mut worlds = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
    f(worlds
        .get_or_insert_with(HashMap::new)
        .entry(id)
        .or_default())
}

fn register_relays(
    content: &Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for (id, name, relay) in RELAYS {
        let path = &id["create:".len()..];
        let item_model = format!("create:item/{path}");
        let rotating_model = format!("create:block/{path}");
        let selectors: Vec<_> = [1, 0, 2]
            .into_iter()
            .flat_map(|axis| {
                let name = AXES[axis];
                [false, true].map(move |wet| {
                    (
                        format!("axis={name},waterlogged={wet}"),
                        format!("minecraft:iron_chain[axis={name},waterlogged={wet}]"),
                        relay(axis as u8),
                    )
                })
            })
            .collect();
        let shapes: Vec<_> = selectors
            .iter()
            .map(|(_, _, kind)| relay_shape(*kind))
            .collect();
        let states: Vec<_> = selectors
            .iter()
            .zip(&shapes)
            .map(|((properties, physical, kind), shape)| State {
                properties,
                physical,
                model: "",
                rotating_model: &rotating_model,
                x: 0,
                y: 0,
                orientation: relay_orientation(kind.axis()),
                shape,
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id,
                display_name: name,
                entity: BRACKETED,
                item_model: &item_model,
                states: &states,
            },
            Some(placed_state),
        )?;
    }
    Ok(())
}

fn register_motor(content: &Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let model = "create:block/creative_motor/block";
    let vertical = "create:block/creative_motor/block_vertical";
    let motor_faces = [2, 3, 4, 5, 1, 0];
    let motor_shapes = motor_faces.map(|face| [motor_shape(face)]);
    let motor_states = [
        ("facing=north", model, 0, 180),
        ("facing=south", model, 0, 0),
        ("facing=west", model, 0, 90),
        ("facing=east", model, 0, 270),
        ("facing=up", vertical, 0, 0),
        ("facing=down", vertical, 180, 0),
    ];
    let motor_states: Vec<_> = motor_states
        .into_iter()
        .zip(motor_faces)
        .zip(&motor_shapes)
        .map(|(((properties, model, x, y), face), shape)| State {
            properties,
            physical: "minecraft:stone",
            model,
            rotating_model: "create:block/shaft_half",
            x,
            y,
            orientation: motor_orientation(face),
            shape,
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: MOTOR,
            display_name: "Creative Motor",
            entity: "create:motor",
            item_model: "create:item/creative_motor",
            states: &motor_states,
        },
        Some(placed_state),
    )
}

/// Properties, model, x and y rotation, and the axis the rotating part turns about.
type StateRow = (String, String, i16, i16, u8);

/// The gearbox, the split shafts, the encased shaft, the casing and the turntable.
fn register_casings(
    content: &Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let axis_states = |model: &str| -> Vec<StateRow> {
        [1u8, 0, 2]
            .into_iter()
            .map(|axis| {
                let (x, y) = AXIS_ROTATIONS[usize::from(axis)];
                (
                    format!("axis={}", AXES[usize::from(axis)]),
                    model.to_owned(),
                    x,
                    y,
                    axis,
                )
            })
            .collect()
    };
    let add = |registry: &mut Registry<'_>,
               id: &str,
               name: &str,
               entity: &str,
               rotating: &str,
               states: &[StateRow],
               shape: &[ShapeBox],
               physical: &str|
     -> Result<(), RegistrationError> {
        let states: Vec<_> = states
            .iter()
            .map(|(properties, model, x, y, axis)| State {
                properties,
                physical,
                model,
                rotating_model: rotating,
                x: *x,
                y: *y,
                orientation: relay_orientation(*axis),
                shape,
            })
            .collect();
        let item_model = format!("create:item/{}", &id["create:".len()..]);
        content.add_block(
            registry,
            &Block {
                id,
                display_name: name,
                entity,
                item_model: &item_model,
                states: &states,
            },
            Some(placed_state),
        )
    };
    add(
        registry,
        GEARBOX,
        "Gearbox",
        "create:gearbox",
        "",
        &axis_states("create:block/gearbox/block"),
        &[],
        STONE,
    )?;
    for (id, name, entity, folder) in [
        (CLUTCH, "Clutch", "create:clutch", "clutch"),
        (GEARSHIFT, "Gearshift", "create:gearshift", "gearshift"),
    ] {
        let states: Vec<_> = [1u8, 0, 2]
            .into_iter()
            .flat_map(|axis| {
                let (x, y) = AXIS_ROTATIONS[usize::from(axis)];
                [false, true].map(|powered| {
                    let suffix = if powered { "_powered" } else { "" };
                    (
                        format!("axis={},powered={powered}", AXES[usize::from(axis)]),
                        format!("create:block/{folder}/block{suffix}"),
                        x,
                        y,
                        axis,
                    )
                })
            })
            .collect();
        add(registry, id, name, entity, "", &states, &[], STONE)?;
    }
    for (id, name, item, model) in [
        (
            ENCASED_SHAFT,
            "Andesite Encased Shaft",
            "create:item/andesite_encased_shaft",
            "create:block/encased_shaft/block_andesite",
        ),
        (
            BRASS_ENCASED_SHAFT,
            "Brass Encased Shaft",
            "create:item/brass_encased_shaft",
            "create:block/encased_shaft/block_brass",
        ),
    ] {
        add(
            registry,
            id,
            name,
            "create:encased_shaft",
            item,
            &axis_states(model),
            &[],
            STONE,
        )?;
    }
    let single = |model: &str| vec![(String::new(), model.to_owned(), 0, 0, 1)];
    add(
        registry,
        CASING,
        "Andesite Casing",
        "",
        "",
        &single("create:block/andesite_casing"),
        &[],
        STONE,
    )?;
    content.set_state_map_color(registry, CASING, "podzol")?;
    add(
        registry,
        COPPER_CASING,
        "Copper Casing",
        "",
        "",
        &single("create:block/copper_casing"),
        &[],
        "minecraft:copper_block",
    )?;
    content.set_state_map_color(registry, COPPER_CASING, "terracotta_light_gray")?;
    add(
        registry,
        BRASS_CASING,
        "Brass Casing",
        "",
        "",
        &single("create:block/brass_casing"),
        &[],
        STONE,
    )?;
    content.set_state_map_color(registry, BRASS_CASING, "terracotta_brown")?;
    add(
        registry,
        RAILWAY_CASING,
        "Train Casing",
        "",
        "create:item/railway_casing",
        &single("create:block/railway_casing"),
        &[],
        STONE,
    )?;
    content.set_state_map_color(registry, RAILWAY_CASING, "terracotta_cyan")?;
    // AllShapes.TURNTABLE_SHAPE.
    add(
        registry,
        TURNTABLE,
        "Turntable",
        "create:turntable",
        "create:block/turntable",
        &single(""),
        &[
            ShapeBox {
                min: [1, 4, 1],
                max: [15, 8, 15],
            },
            ShapeBox {
                min: [5, 0, 5],
                max: [11, 4, 11],
            },
        ],
        "minecraft:stripped_spruce_wood[axis=y]",
    )
}

// Create's AllShapes.SIX_VOXEL_POLE, SMALL_GEAR and LARGE_GEAR.
fn relay_shape(kind: Kind) -> Vec<ShapeBox> {
    let mut boxes = vec![ShapeBox {
        min: [5, 0, 5],
        max: [11, 16, 11],
    }];
    match kind {
        Kind::Small(_) => boxes.push(ShapeBox {
            min: [2, 6, 2],
            max: [14, 10, 14],
        }),
        Kind::Large(_) | Kind::Flywheel(_) => boxes.push(ShapeBox {
            min: [0, 6, 0],
            max: [16, 10, 16],
        }),
        _ => {}
    }
    for bounds in &mut boxes {
        bounds.min.swap(1, usize::from(kind.axis()));
        bounds.max.swap(1, usize::from(kind.axis()));
    }
    boxes
}

fn motor_shape(face: u8) -> ShapeBox {
    let mut bounds = ShapeBox {
        min: [3, 3, 3],
        max: [13, 13, 13],
    };
    let axis = usize::from(face_axis(face));
    (bounds.min[axis], bounds.max[axis]) = if face.is_multiple_of(2) {
        (2, 16)
    } else {
        (0, 14)
    };
    bounds
}

const HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;

const fn relay_orientation(axis: u8) -> [f32; 4] {
    match axis {
        0 => [0.0, 0.0, -HALF, HALF],
        2 => [HALF, 0.0, 0.0, HALF],
        _ => [0.0, 0.0, 0.0, 1.0],
    }
}

const fn motor_orientation(face: u8) -> [f32; 4] {
    match face {
        0 => [HALF, 0.0, 0.0, HALF],
        1 => [-HALF, 0.0, 0.0, HALF],
        2 => [0.0, 1.0, 0.0, 0.0],
        4 => [0.0, -HALF, 0.0, HALF],
        5 => [0.0, HALF, 0.0, HALF],
        _ => [0.0, 0.0, 0.0, 1.0],
    }
}

const fn number(parent: Option<u32>, name: &str, min: i32, max: i32, tag: Option<u64>) -> Node<'_> {
    Node {
        parent,
        name,
        argument: Argument::Integer { min, max },
        tag,
    }
}

struct KnownState {
    selector: String,
    block: &'static str,
    /// `None` for the casing, which has no kinetic behaviour.
    kind: Option<Kind>,
}

#[derive(Default)]
struct StateIds {
    contraption_blocks: contraption::BlockMovementChecks,
    steam_engines: HashMap<u32, steam_engine::EngineBlock>,
    steam_whistles: HashMap<u32, steam_whistle::WhistleBlock>,
    backtanks: HashMap<u32, backtank::BacktankState>,
    whistle_extensions: HashMap<u32, steam_whistle::Extension>,
    chutes: HashMap<u32, chute::ChuteState>,
    funnels: HashMap<u32, funnel::FunnelState>,
    tunnels: HashMap<u32, belt_tunnel::Tunnel>,
    contacts: HashMap<u32, elevator::Contact>,
    switches: HashMap<u32, threshold_switch::SwitchState>,
    observers: HashMap<u32, content_observer::ObserverState>,
    links: HashMap<u32, redstone_link::LinkState>,
    analog_levers: HashMap<u32, analog_lever::Mount>,
    brass_diodes: HashMap<u32, brass_diodes::Diode>,
    redstone_memory: HashMap<u32, redstone_memory::Control>,
    contraption_controls: HashMap<u32, contraption_controls::Control>,
    desk_bells: HashMap<u32, desk_bell::Bell>,
    large_bells: HashMap<u32, large_bells::Bell>,
    vaults: HashMap<u32, item_vault::Vault>,
    hatches: HashMap<u32, item_hatch::Hatch>,
    placards: HashMap<u32, placard::Placard>,
    nixies: HashMap<u32, nixie_tube::Nixie>,
    display_links: HashMap<u32, display_link::Link>,
    display_boards: HashMap<u32, display_board::Board>,
    clipboards: HashMap<u32, clipboard::Clipboard>,
    sliding_doors: HashMap<u32, sliding_door_visual::StationaryState>,
    crusher_controllers: HashMap<u32, (u8, bool)>,
    by_id: HashMap<u32, KnownState>,
    by_selector: HashMap<String, u32>,
    /// Vanilla blocks a belt may run through (`canBeReplaced`).
    replaceable: HashSet<u32>,
    wheel_replaceable: HashSet<u32>,
    wheel_parts: [Option<u32>; 6],
    /// Vanilla blocks with `getDestroySpeed == -1`.
    unbreakable: HashSet<u32>,
    /// States holding water: water itself and waterlogged content states.
    water: HashSet<u32>,
    /// Vanilla states the belt code writes, by selector.
    vanilla: HashMap<String, u32>,
}

impl StateIds {
    fn add(&mut self, content: Content, block: &'static str, properties: &str, kind: Option<Kind>) {
        let selector = if properties.is_empty() {
            block.to_owned()
        } else {
            format!("{block}[{properties}]")
        };
        if let Some(id) = content.state(&selector) {
            self.by_selector.insert(selector.clone(), id);
            self.by_id.insert(
                id,
                KnownState {
                    selector,
                    block,
                    kind,
                },
            );
        }
    }

    fn kind(&self, state: u32) -> Option<Kind> {
        self.by_id.get(&state)?.kind
    }

    fn refresh_impact(&self, kinetics: &mut Kinetics, event: &content::ContentEvent) {
        if matches!(event.reason, content::UNLOADED | content::NEIGHBOR_CHANGED) {
            return;
        }
        if let Some(new) = self.by_id.get(&event.state)
            && new.kind.is_some()
            && (event.reason == content::LOADED
                || self
                    .by_id
                    .get(&event.previous)
                    .is_none_or(|old| old.block != new.block))
        {
            kinetics.set_registered_impact(event.position, new.block);
        }
    }

    /// A content or recorded vanilla state by exact selector.
    fn lookup(&self, selector: &str) -> Option<u32> {
        self.by_selector
            .get(selector)
            .or_else(|| self.vanilla.get(selector))
            .copied()
    }

    /// `ProperWaterloggedBlock.withWater`: whether this state holds a water source.
    fn wet(&self, state: u32) -> bool {
        self.water.contains(&state)
    }

    /// The state for a relay reconfiguration.
    fn state_of(&self, kind: Kind) -> Option<u32> {
        let (block, axis, powered) = match kind {
            Kind::Clutch(axis, powered) => (CLUTCH, axis, powered),
            Kind::Gearshift(axis, powered) => (GEARSHIFT, axis, powered),
            Kind::ChainDrive(drive) => return self.lookup(&drive.selector()),
            Kind::SequencedGearshift(gear) => return self.lookup(&gear.selector()),
            _ => return None,
        };
        self.by_selector
            .get(&format!(
                "{block}[axis={},powered={powered}]",
                AXES[usize::from(axis)]
            ))
            .copied()
    }
}

fn states() -> Option<&'static StateIds> {
    let content = *CONTENT.get()?;
    Some(STATES.get_or_init(|| {
        let mut ids = StateIds::default();
        for (block, _, relay) in RELAYS {
            for (index, axis) in AXES.into_iter().enumerate() {
                for wet in [false, true] {
                    ids.add(
                        content,
                        block,
                        &format!("axis={axis},waterlogged={wet}"),
                        Some(relay(index as u8)),
                    );
                }
            }
        }
        for (face, name) in DIRECTIONS.into_iter().enumerate() {
            ids.add(
                content,
                MOTOR,
                &format!("facing={name}"),
                Some(Kind::Motor(face as u8)),
            );
            for wet in [false, true] {
                ids.add(
                    content,
                    "create:mechanical_pump",
                    &format!("facing={name},waterlogged={wet}"),
                    Some(Kind::Pump(face as u8)),
                );
            }
        }
        for valve in fluids::valve::variants() {
            ids.add(
                content,
                fluids::valve::ID,
                &valve.properties(),
                Some(Kind::Valve(valve.shaft_axis())),
            );
        }
        for facing in fluids::hose_pulley::FACINGS {
            ids.add(
                content,
                fluids::hose_pulley::ID,
                &format!("facing={}", DIRECTIONS[usize::from(facing)]),
                Some(Kind::HosePulley(facing)),
            );
        }
        flywheel::add_states(content, &mut ids);
        for (index, axis) in AXES.into_iter().enumerate() {
            let axis_index = index as u8;
            ids.add(
                content,
                GEARBOX,
                &format!("axis={axis}"),
                Some(Kind::Gearbox(axis_index)),
            );
            for block in [ENCASED_SHAFT, BRASS_ENCASED_SHAFT] {
                ids.add(
                    content,
                    block,
                    &format!("axis={axis}"),
                    Some(Kind::EncasedShaft(axis_index)),
                );
            }
            for powered in [false, true] {
                let properties = format!("axis={axis},powered={powered}");
                ids.add(
                    content,
                    CLUTCH,
                    &properties,
                    Some(Kind::Clutch(axis_index, powered)),
                );
                ids.add(
                    content,
                    GEARSHIFT,
                    &properties,
                    Some(Kind::Gearshift(axis_index, powered)),
                );
            }
        }
        ids.add(content, TURNTABLE, "", Some(Kind::Turntable));
        ids.add(content, CASING, "", None);
        for properties in ["waterlogged=false", "waterlogged=true"] {
            ids.add(content, depot::ID, properties, None);
        }
        belt::add_states(&mut ids, content);
        belt_tunnel::add_states(content, &mut ids);
        arm::add_states(content, &mut ids);
        threshold_switch::add_states(content, &mut ids);
        content_observer::add_states(content, &mut ids);
        redstone_link::add_states(content, &mut ids);
        lectern_controller::add_states(content, &mut ids);
        analog_lever::add_states(content, &mut ids);
        brass_diodes::add_states(content, &mut ids);
        redstone_memory::add_states(content, &mut ids);
        contraption_controls::add_states(content, &mut ids.contraption_controls);
        sequenced_gearshift::add_states(content, &mut ids);
        desk_bell::add_states(content, &mut ids);
        large_bells::add_states(content, &mut ids);
        item_vault::add_states(content, &mut ids);
        item_hatch::add_states(content, &mut ids);
        creative_crate::add_states(content, &mut ids);
        toolbox::add_states(content, &mut ids);
        placard::add_states(content, &mut ids);
        nixie_tube::add_states(content, &mut ids);
        display_link::add_states(content, &mut ids);
        display_board::add_states(content, &mut ids);
        logistics_packager::add_states(content, &mut ids);
        logistics_port::add_states(content, &mut ids);
        logistics_chain::add_states(content, &mut ids);
        logistics_stock::add_states(content, &mut ids);
        logistics_factory::add_states(content, &mut ids);
        clipboard::add_states(content, &mut ids);
        sliding_door::add_states(content, &mut ids);
        logistics_table::add_states(content, &mut ids);
        ids.add(content, fluids::item_drain::ID, "", None);
        chute::add_states(content, &mut ids);
        funnel::add_states(content, &mut ids);
        crafter::add_states(content, &mut ids);
        press::add_states(content, &mut ids);
        saw::add_states(content, &mut ids);
        water_wheel::add_states(content, &mut ids);
        large_water_wheel::add_states(content, &mut ids);
        hand_crank::add_states(content, &mut ids);
        valve_handle::add_states(content, &mut ids);
        speed_controller::add_states(content, &mut ids);
        encased_cogwheel::add_states(content, &mut ids);
        chain_drive::add_states(content, &mut ids);
        deployer::add_states(content, &mut ids);
        kinetic_gauge::add_states(content, &mut ids);
        cuckoo_clock::add_states(content, &mut ids);
        weighted_ejector::add_states(content, &mut ids);
        basin::add_states(content, &mut ids);
        ids.add(content, mixer::ID, "", Some(Kind::Mixer));
        fan::add_states(content, &mut ids);
        bearing::add_states(content, &mut ids);
        sail::add_states(content, &mut ids);
        seat::add_states(content, &mut ids);
        drill::add_states(content, &mut ids);
        harvester::add_states(content, &mut ids, harvester::ID);
        harvester::add_states(content, &mut ids, plough::ID);
        steam_engine::add_states(content, &mut ids);
        steam_whistle::add_states(content, &mut ids);
        piston::add_states(content, &mut ids);
        gantry::add_states(content, &mut ids);
        pulley::add_states(content, &mut ids);
        elevator::add_states(content, &mut ids);
        chassis::add_states(content, &mut ids);
        sticker::add_states(content, &mut ids);
        ids.contraption_blocks.register_states(content);
        millstone::add_states(content, &mut ids);
        backtank::add_states(content, &mut ids);
        crusher::add_states(content, &mut ids);
        for name in [
            "air",
            "cave_air",
            "void_air",
            "water",
            "short_grass",
            "fern",
            "dead_bush",
        ] {
            if let Some(id) = content.state(&format!("minecraft:{name}")) {
                ids.replaceable.insert(id);
                ids.vanilla.insert(format!("minecraft:{name}"), id);
            }
        }
        for name in [
            "bedrock",
            "barrier",
            "end_portal_frame",
            "reinforced_deepslate",
        ] {
            if let Some(id) = content.state(&format!("minecraft:{name}")) {
                ids.unbreakable.insert(id);
            }
        }
        ids.wheel_replaceable.extend(
            ["water", "lava"]
                .into_iter()
                .flat_map(|fluid| {
                    (0..16).map(move |level| format!("minecraft:{fluid}[level={level}]"))
                })
                .filter_map(|selector| content.state(&selector)),
        );
        ids.water = ids
            .by_id
            .iter()
            .filter(|(_, known)| known.selector.contains("waterlogged=true"))
            .map(|(id, _)| *id)
            .chain(content.state("minecraft:water"))
            .collect();
        ids
    }))
}

/// Each block's `getStateForPlacement`.
fn placed_state(args: Placement<'_>) -> Option<u32> {
    if let Some(state) = metal_ladder::assisted_state(args.position) {
        return Some(state);
    }
    if usize::from(args.face) >= FACES.len() {
        return None;
    }
    if let Some(state) = blaze_burner::placed(&args) {
        return Some(state);
    }
    if let Some(state) = portable_interface::placed(&args) {
        return Some(state);
    }
    // WS-2 fluid blocks choose connected faces, axis, and waterlogged state.
    if let Some(state) = fluids::runtime::placed_state(&args) {
        return Some(state);
    }
    // WS-3: train tracks use their own orientation and support checks.
    if let Some(track) = CONTENT.get().and_then(|&content| {
        trains::placed_state(&args, content)
            .or_else(|| trains::controls::placed_state(&args, content))
    }) {
        return Some(track);
    }
    let states = states()?;
    if states.contraption_controls.contains_key(&args.state) {
        return contraption_controls::place(&args);
    }
    if states.kind(args.state) == Some(Kind::ChainConveyor) {
        return logistics_chain::place(&args, states);
    }
    if let Some(state) = logistics_packager::place(&args) {
        return Some(state);
    }
    if let Some(state) = logistics_port::place(&args) {
        return Some(state);
    }
    if let Some(state) = logistics_stock::place(&args) {
        return Some(state);
    }
    if let Some(state) = logistics_factory::place(&args) {
        return Some(state);
    }
    if let Some(state) = toolbox::place(&args) {
        return Some(state);
    }
    if let Some(state) = logistics_table::place(&args) {
        return Some(state);
    }
    if states.links.contains_key(&args.state) {
        return redstone_link::place(&args, states);
    }
    if states.analog_levers.contains_key(&args.state) {
        return analog_lever::place(args);
    }
    if states.desk_bells.contains_key(&args.state) {
        return desk_bell::place(args);
    }
    if let Some(&bell) = states.large_bells.get(&args.state) {
        return large_bells::place(args, bell);
    }
    if states.vaults.contains_key(&args.state) {
        return item_vault::place(args);
    }
    if states.hatches.contains_key(&args.state) {
        return item_hatch::place(args);
    }
    if creative_crate::is_crate(states, args.state) {
        return creative_crate::place(args);
    }
    if states.placards.contains_key(&args.state) {
        return placard::place(args);
    }
    if let Some(&nixie) = states.nixies.get(&args.state) {
        return nixie_tube::place(args, nixie);
    }
    if states.display_links.contains_key(&args.state) {
        return display_link::place(args);
    }
    if states.display_boards.contains_key(&args.state) {
        return display_board::place(args, states);
    }
    if states.clipboards.contains_key(&args.state) {
        return clipboard::place(args, states);
    }
    if let Some(&control) = states.redstone_memory.get(&args.state) {
        return redstone_memory::place(&args, control);
    }
    if let Some(&diode) = states.brass_diodes.get(&args.state) {
        return brass_diodes::place(&args, diode);
    }
    if states.observers.contains_key(&args.state) {
        return content_observer::place(&args, states);
    }
    if states.switches.contains_key(&args.state) {
        return threshold_switch::place(&args, states);
    }
    if states.tunnels.contains_key(&args.state) {
        return belt_tunnel::placed_state(args);
    }
    if states.chutes.contains_key(&args.state) {
        return chute::placed_state(args, states);
    }
    if let Some(&default) = states.funnels.get(&args.state) {
        return funnel::placed_state(args, default, states);
    }
    let Some(placed) = states.by_id.get(&args.state) else {
        return release_catalog::placed(&args)
            .or_else(|| decor::placed_state(&args, *CONTENT.get()?));
    };
    if seat::is_seat(placed.block) {
        return seat::placed_state(args, placed.block);
    }
    if placed.block == steam_whistle::ID {
        return steam_whistle::place(args, states);
    }
    if placed.block == steam_engine::ID {
        return steam_engine::place(args);
    }
    if matches!(placed.block, harvester::ID | plough::ID) {
        return harvester::placed_state(
            placed.block,
            &args,
            nearest_looking_direction(args.yaw, 0.0),
        );
    }
    if placed.block == press::ID {
        return press::placed_state(args, states);
    }
    let mut positions = [args.position; 7];
    for (pos, step) in positions.iter_mut().zip(FACES) {
        *pos = offset(args.position, step);
    }
    let mut ids = [0; 7];
    if !args.world.read(&positions, &mut ids) {
        return None;
    }
    // RotatedPillarKineticBlock.getPreferredAxis
    let neighbor_kinds = addon_kinetics::loaded_kinds(
        args.world,
        states,
        std::array::from_fn::<_, 6, _>(|i| positions[i]),
        std::array::from_fn(|i| ids[i]),
    );
    let connects = |face: u8| {
        neighbor_kinds[usize::from(face)]
            .is_some_and(|neighbor| neighbor.has_shaft_towards(face ^ 1))
    };
    let connected = (0..6u8).filter(|&face| connects(face));
    let preferred = connected
        .clone()
        .next_back()
        .filter(|w| {
            connected
                .clone()
                .all(|face| face_axis(*w) == face_axis(face))
        })
        .map(face_axis);
    let look = nearest_looking_direction(args.yaw, args.pitch);
    let clicked_axis = face_axis(args.face);
    let wet = CONTENT.get()?.state("minecraft:water") == Some(ids[6]);
    // RotatedPillarKineticBlock.getStateForPlacement
    let pillar_axis = match (preferred, args.sneak) {
        (Some(axis), false) => axis,
        (Some(_), true) => clicked_axis,
        (None, _) => face_axis(look),
    };
    let selector = match placed.kind {
        Some(Kind::Backtank) => return backtank::placed(&args, states, placed.block),
        Some(Kind::Arm(_)) => return arm::placed(args, states),
        Some(Kind::Crafter(_)) => {
            return crafter::placed(
                states,
                ids[usize::from(args.face)],
                args.face ^ 1,
                nearest_looking_direction(args.yaw, 0.0),
                args.sneak,
            );
        }
        None if sail::is_sail(placed.block) => {
            let facing = if args.sneak {
                look ^ 1
            } else {
                sail::prefer_neighbor(states, ids[usize::from(args.face)], args.face)
                    .unwrap_or(look ^ 1)
            };
            format!(
                "{}[facing={}]",
                placed.block,
                DIRECTIONS[usize::from(facing)]
            )
        }
        Some(Kind::LargeWaterWheel(_)) => {
            return large_water_wheel::placed(
                args.world,
                states,
                args.position,
                ids[large_water_wheel::negative(pillar_axis)],
                pillar_axis,
            );
        }
        Some(Kind::HandCrank(_) | Kind::ValveHandle(_)) => {
            let face = if args.sneak || preferred.is_none() {
                args.face ^ 1
            } else {
                connected.clone().next_back()? ^ 1
            };
            if !hand_crank::supported(args.world, args.position, face)? {
                return None;
            }
            format!(
                "{}[facing={},waterlogged={wet}]",
                placed.block,
                DIRECTIONS[usize::from(face)]
            )
        }
        Some(Kind::Deployer { .. }) => return deployer::placed(&args, look, states, &ids),
        Some(Kind::Saw(_)) => return saw::placed(&args, look, states, &ids),
        Some(Kind::Gauge(gauge)) => return kinetic_gauge::placed(&args, gauge, look, states, &ids),
        Some(Kind::WeightedEjector(_)) => return release_catalog::placed(&args),
        Some(Kind::CuckooClock(_, mysterious)) => {
            return cuckoo_clock::place(states, connects, args.yaw, mysterious);
        }
        Some(Kind::HosePulley(_)) => {
            return fluids::hose_pulley::placed_state(&args, &ids, states);
        }
        None if placed.block == sticker::ID => {
            return sticker::placed_state(
                args.world,
                args.position,
                if args.sneak { look } else { look ^ 1 },
            );
        }
        None if chassis::is_chassis(placed.block) => {
            return chassis::placed_state(
                args.world,
                placed.block,
                args.position,
                args.face,
                face_axis(look),
                args.sneak,
            );
        }
        None if placed.block == elevator::CONTACT => {
            return elevator::placed_contact(&args, look, states);
        }
        Some(Kind::Elevator(_)) => return elevator::placed_pulley(args.yaw),
        Some(Kind::ChainDrive(drive)) => {
            let axis = if args.sneak { None } else { preferred }.unwrap_or(face_axis(look));
            return chain_drive::placed(args.world, states, args.position, drive, axis, &ids[..6]);
        }
        Some(Kind::SpeedController(_)) | Some(Kind::Pulley(_)) => {
            let horizontal = connected
                .filter(|&direction| face_axis(direction) != 1)
                .map(face_axis);
            let preferred = horizontal
                .clone()
                .next()
                .filter(|first| horizontal.clone().all(|axis| *first == axis));
            let look_axis = face_axis(nearest_looking_direction(args.yaw, 0.0));
            let axis = preferred.unwrap_or(look_axis ^ 2);
            if matches!(placed.kind, Some(Kind::SpeedController(_))) {
                return speed_controller::placed(states, ids[1], axis);
            }
            return pulley::placed_state(axis);
        }
        Some(Kind::GantryShaft(_)) => return gantry::place_shaft(args, states, &ids, look),
        Some(Kind::GantryCarriage(_)) => {
            return gantry::place_carriage(args.face ^ 1, states.kind(ids[usize::from(args.face)]));
        }
        Some(Kind::Piston(block)) => {
            let facing = if args.sneak { look } else { look ^ 1 };
            return piston::placed_state(args, facing, connected, block.sticky);
        }
        Some(Kind::Motor(_)) => {
            let face = release_stress::CREATIVE_MOTOR_PLACEMENT.facing(look, args.sneak, connects);
            format!("{MOTOR}[facing={}]", DIRECTIONS[usize::from(face)])
        }
        Some(Kind::Fan(_)) => {
            let toward_support = args.face;
            let face = if states
                .chutes
                .contains_key(&ids[usize::from(toward_support)])
            {
                toward_support
            } else if states
                .chutes
                .contains_key(&ids[usize::from(toward_support ^ 1)])
            {
                toward_support ^ 1
            } else {
                let direction = connected
                    .clone()
                    .next_back()
                    .filter(|_| preferred.is_some())
                    .unwrap_or(look);
                direction ^ u8::from(!args.sneak)
            };
            format!("{}[facing={}]", fan::ID, DIRECTIONS[usize::from(face)])
        }
        Some(
            Kind::Bearing(_)
            | Kind::Windmill(_)
            | Kind::Drill(_)
            | Kind::Clockwork(_)
            | Kind::WaterWheel(_),
        ) => {
            let face = if args.sneak {
                look
            } else {
                connected
                    .clone()
                    .next_back()
                    .filter(|_| preferred.is_some())
                    .unwrap_or(look)
                    ^ 1
            };
            if placed.block == water_wheel::ID
                && !water_wheel::can_place(states, &ids, face_axis(face))
            {
                return None;
            }
            let direction = DIRECTIONS[usize::from(face)];
            if placed.block == drill::ID {
                format!("{}[facing={direction},waterlogged={wet}]", placed.block)
            } else {
                format!("{}[facing={direction}]", placed.block)
            }
        }
        None if placed.block == piston::POLE => return piston::pole_placement(args, wet),
        Some(Kind::Shaft(_) | Kind::PoweredShaft(_)) => {
            return steam_engine::shaft_state(states, args.position, pillar_axis, wet);
        }
        Some(Kind::Small(_) | Kind::Large(_)) => {
            if placed.block == LARGE
                && !args.sneak
                && let Some(Kind::SpeedController(axis)) = states.kind(ids[0])
            {
                return states.lookup(&format!(
                    "{LARGE}[axis={},waterlogged={wet}]",
                    AXES[usize::from(axis ^ 2)]
                ));
            }
            // CogWheelBlock.getAxisForPlacement
            let against = states.kind(ids[usize::from(args.face ^ 1)]);
            let axis = if args.sneak {
                clicked_axis
            } else if let Some(cog) = against.filter(|kind| kind.small_cog()) {
                cog.axis()
            } else {
                preferred.unwrap_or(clicked_axis)
            };
            format!(
                "{}[axis={},waterlogged={wet}]",
                placed.block,
                AXES[usize::from(axis)]
            )
        }
        Some(Kind::EncasedCogwheel(cog)) => {
            return encased_cogwheel::placed(cog, states, &ids, args.face, pillar_axis);
        }
        Some(Kind::Wheel(_)) => {
            for face in 0..6u8 {
                let block = ids[usize::from(face)];
                if let Some(Kind::Wheel(other_axis)) = states.kind(block) {
                    if other_axis != pillar_axis || face_axis(face) != pillar_axis {
                        return None;
                    }
                } else if face_axis(face) != pillar_axis
                    && states.crusher_controllers.contains_key(&block)
                {
                    return None;
                }
            }
            format!("{}[axis={}]", crusher::ID, AXES[usize::from(pillar_axis)])
        }
        Some(Kind::Gearbox(_)) => format!("{GEARBOX}[axis=y]"),
        Some(Kind::Flywheel(_)) => {
            format!("{}[axis={}]", placed.block, AXES[usize::from(pillar_axis)])
        }
        // AbstractEncasedShaftBlock.getStateForPlacement
        Some(Kind::EncasedShaft(_)) => format!(
            "{}[axis={}]",
            placed.block,
            AXES[usize::from(encased_axis(preferred, pillar_axis, look, args.sneak))]
        ),
        Some(Kind::Clutch(..) | Kind::Gearshift(..)) => format!(
            "{}[axis={},powered={}]",
            placed.block,
            AXES[usize::from(encased_axis(preferred, pillar_axis, look, args.sneak))],
            args.world.has_neighbor_signal(args.position)
        ),
        Some(Kind::SequencedGearshift(_)) => {
            let axis = preferred.filter(|_| !args.sneak).unwrap_or(face_axis(look));
            sequenced_gearshift::placement(axis, args.yaw).selector()
        }
        None if placed.block == depot::ID => {
            format!("{}[waterlogged={}]", depot::ID, states.wet(ids[6]))
        }
        Some(Kind::Turntable | Kind::Belt(_) | Kind::Press(_) | Kind::Pump(_) | Kind::Valve(_))
        | Some(Kind::Millstone | Kind::Mixer | Kind::ChainConveyor | Kind::DisplayBoard(_))
        | Some(Kind::Addon { .. })
        | None => {
            return Some(args.state);
        }
    };
    states.by_selector.get(&selector).copied()
}

/// `AbstractEncasedShaftBlock.getStateForPlacement`: sneaking falls back to the pillar rule.
fn encased_axis(preferred: Option<u8>, pillar_axis: u8, look: u8, sneak: bool) -> u8 {
    if sneak {
        pillar_axis
    } else {
        preferred.unwrap_or_else(|| face_axis(look))
    }
}

fn nearest_looking_direction(yaw: f32, pitch: f32) -> u8 {
    let (sin_yaw, cos_yaw) = yaw.to_radians().sin_cos();
    let (sin_pitch, cos_pitch) = pitch.to_radians().sin_cos();
    let x = -sin_yaw * cos_pitch;
    let y = -sin_pitch;
    let z = cos_yaw * cos_pitch;
    // Direction.orderedByNearest chooses X and Z before Y at ties.
    if x.abs() >= y.abs() && x.abs() >= z.abs() {
        if x > 0.0 { 5 } else { 4 }
    } else if z.abs() >= y.abs() {
        if z > 0.0 { 3 } else { 2 }
    } else if y > 0.0 {
        1
    } else {
        0
    }
}

/// `KineticBlockEntity.write` and `read`, with Create's field names.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct KineticData {
    #[serde(skip_serializing_if = "Option::is_none")]
    owner: Option<fastnbt::IntArray>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bracket: Option<contraption::PaletteEntry>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    conveyor: Option<logistics_chain::Data>,
    #[serde(default)]
    speed: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    sequence: Option<sequenced_gearshift::Context>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sequence_program: Option<sequenced_gearshift::Program>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pointer: Option<fluids::valve::Pointer>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    powered_shaft: Option<steam_engine::PoweredShaftData>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    press: Option<press::PressingData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    deployer: Option<deployer::Deployer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    drill: Option<drill::Stationary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    saw_breaking: Option<drill::Stationary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    saw_processing: Option<saw_processing::SawData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    arm: Option<arm::Arm>,
    #[serde(skip_serializing_if = "Option::is_none")]
    crafter: Option<crafter::CrafterData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    basin_recipe: Option<String>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    mixer: Option<mixer::MixerData>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    millstone: Option<millstone::MillstoneData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bearing: Option<bearing::BearingData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    piston: Option<piston::PistonData>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    gantries: Vec<gantry::GantryContraption>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pulley: Option<pulley::PulleyData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<fastnbt::IntArray>,
    #[serde(skip_serializing_if = "Option::is_none")]
    network: Option<NetworkData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    flow_score: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    in_use: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    backwards: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scroll_value: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total_use_ticks: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_angle: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    target_angle: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    signal: Option<i32>,
    // BeltBlockEntity.write and read.
    #[serde(skip_serializing_if = "Option::is_none")]
    controller: Option<fastnbt::IntArray>,
    #[serde(skip_serializing_if = "Option::is_none")]
    is_controller: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    length: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    index: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    casing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    covered: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    inventory: Option<belt_inventory::BeltInventory>,
}

/// Borrowed mirror of [`KineticData`] used on the hot `flush` path so large contraption
/// block entities (bearings, pistons, gantries, pulleys) serialize directly without cloning.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct KineticSave<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    owner: Option<fastnbt::IntArray>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bracket: Option<contraption::PaletteEntry>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    conveyor: Option<&'a logistics_chain::Data>,
    speed: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    sequence: Option<sequenced_gearshift::Context>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sequence_program: Option<&'a sequenced_gearshift::Program>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pointer: Option<fluids::valve::Pointer>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    powered_shaft: Option<&'a steam_engine::PoweredShaftData>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    press: Option<press::PressingData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    deployer: Option<&'a deployer::Deployer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    drill: Option<drill::Stationary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    saw_breaking: Option<drill::Stationary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    saw_processing: Option<&'a saw_processing::SawData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    arm: Option<&'a arm::Arm>,
    #[serde(skip_serializing_if = "Option::is_none")]
    crafter: Option<&'a crafter::CrafterData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    basin_recipe: Option<&'a str>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    mixer: Option<&'a mixer::MixerData>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    millstone: Option<millstone::MillstoneData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bearing: Option<&'a bearing::BearingData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    piston: Option<&'a piston::PistonData>,
    #[serde(skip_serializing_if = "slice_is_empty")]
    gantries: &'a [gantry::GantryContraption],
    #[serde(skip_serializing_if = "Option::is_none")]
    pulley: Option<&'a pulley::PulleyData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<fastnbt::IntArray>,
    #[serde(skip_serializing_if = "Option::is_none")]
    network: Option<NetworkData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    flow_score: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    in_use: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    backwards: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scroll_value: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total_use_ticks: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_angle: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    target_angle: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    signal: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    controller: Option<fastnbt::IntArray>,
    #[serde(skip_serializing_if = "Option::is_none")]
    is_controller: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    length: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    index: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    casing: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    covered: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    inventory: Option<belt_inventory::BeltInventory>,
}

fn slice_is_empty<T>(slice: &&[T]) -> bool {
    slice.is_empty()
}

fn save_borrowed<'a>(
    pos: Pos,
    be: &'a Be,
    bracket: Option<contraption::PaletteEntry>,
    covered: Option<bool>,
) -> KineticSave<'a> {
    let is_belt = matches!(be.kind, Kind::Belt(_));
    KineticSave {
        owner: be
            .advancement_owner
            .as_ref()
            .map(|owner| advancements::encode_owner(owner.uuid)),
        bracket,
        conveyor: be.conveyor.as_ref().map(|c| &c.data),
        speed: be.speed,
        sequence: be.sequence,
        sequence_program: be.gearshift.as_deref(),
        pointer: be.valve,
        powered_shaft: be.powered_shaft.as_deref(),
        press: be.press.as_ref().map(|press| press.data),
        deployer: be.deployer.as_deref(),
        drill: be
            .block_breaking
            .filter(|_| matches!(be.kind, Kind::Drill(_))),
        saw_breaking: be
            .block_breaking
            .filter(|_| matches!(be.kind, Kind::Saw(_))),
        saw_processing: be.saw_processing.as_ref().map(|saw| &saw.data),
        arm: be.arm.as_deref(),
        crafter: be.crafter.as_deref().map(|crafter| &crafter.data),
        basin_recipe: be
            .press
            .as_ref()
            .and_then(|press| press.basin_recipe.as_deref()),
        mixer: be.mixer.as_ref().map(|mixer| &mixer.data),
        millstone: be.millstone.as_ref().map(|millstone| millstone.save()),
        bearing: be.bearing.as_ref().map(|bearing| &bearing.data),
        piston: be.piston.as_ref().map(|piston| &piston.data),
        gantries: &be.gantries,
        pulley: be.pulley.as_ref().map(|pulley| &pulley.data),
        source: be
            .source
            .map(|pos| fastnbt::IntArray::new(vec![pos.x, pos.y, pos.z])),
        network: be.network.map(|id| NetworkData {
            id,
            stress: be.stress,
            capacity: be.capacity,
            size: be.network_size,
            added_stress: be.last_stress_applied,
            added_capacity: be.last_capacity_provided,
        }),
        flow_score: be.kind.fluid_wheel().then_some(be.generated),
        in_use: be.kind.is_crank().then_some(be.generated.abs()),
        backwards: be.kind.is_crank().then(|| {
            be.valve_handle
                .map_or(be.generated < 0, |turn| turn.backwards)
        }),
        scroll_value: match be.kind {
            Kind::Motor(_) | Kind::SpeedController(_) => Some(be.generated),
            Kind::ValveHandle(_) => be.valve_handle.map(|turn| turn.angle),
            Kind::Windmill(_) => be
                .bearing
                .as_ref()
                .map(|bearing| i32::from(bearing.counter_clockwise)),
            _ => None,
        },
        total_use_ticks: be.valve_handle.map(|turn| turn.total_use_ticks),
        start_angle: be.valve_handle.map(|_| 0),
        target_angle: be.valve_handle.map(|turn| turn.target_angle),
        signal: chain_drive::from_kind(Some(be.kind))
            .and_then(|drive| drive.powered)
            .map(|_| i32::from(be.chain_signal)),
        controller: is_belt
            .then(|| {
                be.controller
                    .map(|pos| fastnbt::IntArray::new(vec![pos.x, pos.y, pos.z]))
            })
            .flatten(),
        is_controller: is_belt.then_some(be.controller == Some(pos)),
        length: is_belt.then_some(be.belt_length),
        index: is_belt.then_some(be.belt_index),
        casing: is_belt.then(|| be.belt_casing.saved()),
        covered: if is_belt {
            Some(covered.unwrap_or(false))
        } else {
            None
        },
        inventory: (is_belt && be.controller == Some(pos)).then(|| {
            be.inventory
                .as_ref()
                .map_or_else(Default::default, belt_inventory::BeltInventory::captured)
        }),
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NetworkData {
    id: i64,
    #[serde(default)]
    stress: f32,
    #[serde(default)]
    capacity: f32,
    #[serde(default)]
    size: i32,
    #[serde(default, skip_serializing_if = "is_zero")]
    added_stress: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    added_capacity: f32,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

fn load(world: World<'_>, pos: Pos, kind: Kind) -> Be {
    let mut be = Be::new(kind);
    let Some(data) = world.entity(pos).and_then(|bytes| {
        if matches!(kind, Kind::DisplayBoard(_)) {
            display_board::load_kinetics(&bytes)
        } else {
            fastnbt::from_bytes::<KineticData>(&bytes).ok()
        }
    }) else {
        return be;
    };
    if advancements::uses_machine_owner(kind) {
        be.advancement_owner = data
            .owner
            .as_deref()
            .and_then(advancements::decode_owner)
            .map(advancements::MachineOwner::new)
            .map(Box::new);
    }
    if kind.fluid_wheel() {
        be.generated = data.flow_score.unwrap_or(0);
    }
    if matches!(kind, Kind::HandCrank(_)) {
        let in_use = data.in_use.unwrap_or(0).clamp(0, hand_crank::USE_TICKS);
        be.generated = if data.backwards == Some(true) {
            -in_use
        } else {
            in_use
        };
    }
    if matches!(kind, Kind::ValveHandle(_)) {
        let mut turn = valve_handle::Turn {
            total_use_ticks: data.total_use_ticks.unwrap_or_default(),
            target_angle: data.target_angle.unwrap_or_default(),
            backwards: data.backwards.unwrap_or_default(),
            ..Default::default()
        };
        if let Some(angle) = data.scroll_value {
            turn.angle = angle;
        }
        turn.validate();
        let in_use = data.in_use.unwrap_or(0).clamp(0, turn.total_use_ticks);
        be.generated = if turn.backwards ^ (turn.angle < 0) {
            -in_use
        } else {
            in_use
        };
        be.valve_handle = Some(turn);
    }
    if matches!(kind, Kind::PoweredShaft(_)) {
        be.powered_shaft = Some(Box::new(data.powered_shaft.unwrap_or_default()));
    }
    be.speed = data.speed;
    be.sequence = data.sequence;
    if matches!(kind, Kind::SequencedGearshift(_)) {
        let mut program = data.sequence_program.unwrap_or_default();
        program.validate();
        be.gearshift = Some(Box::new(program));
    }
    if kind == Kind::ChainConveyor {
        be.conveyor = Some(Box::new(logistics_chain::Conveyor::load(
            data.conveyor.unwrap_or_default(),
            data.speed,
        )));
    }
    if chain_drive::from_kind(Some(kind)).is_some_and(|drive| drive.powered.is_some()) {
        be.chain_signal = data.signal.unwrap_or(0).clamp(0, 15) as u8;
    }
    be.valve = data.pointer;
    if let Some(press) = &mut be.press {
        press.data = data.press.unwrap_or_default();
        press.basin_recipe = data.basin_recipe;
    }
    if matches!(kind, Kind::Deployer { .. }) {
        be.deployer = Some(Box::new(data.deployer.unwrap_or_default()));
    }
    be.block_breaking = match kind {
        Kind::Drill(_) => data.drill,
        Kind::Saw(_) => data.saw_breaking,
        _ => None,
    };
    if matches!(kind, Kind::Saw(_)) {
        be.saw_processing = data
            .saw_processing
            .map(saw_processing::Processing::load)
            .map(Box::new);
    }
    if matches!(kind, Kind::Arm(_)) {
        be.arm = Some(Box::new(data.arm.unwrap_or_default()));
    }
    if let Some(crafter) = &mut be.crafter {
        crafter.data = data.crafter.unwrap_or_default();
    }
    if kind == Kind::Mixer {
        be.mixer = data.mixer.map(mixer::Mixer::load).map(Box::new);
    }
    if kind == Kind::Millstone {
        be.millstone = data.millstone.map(millstone::Millstone::load).map(Box::new);
    }
    if kind.is_bearing()
        && let Some(saved) = data.bearing
    {
        let mut bearing = bearing::MechanicalBearing::default();
        bearing.data = saved;
        if matches!(kind, Kind::Windmill(_)) {
            bearing.counter_clockwise = data.scroll_value == Some(1);
            be.generated = bearing.get_generated_speed();
        }
        be.bearing = Some(Box::new(bearing));
    }
    if matches!(kind, Kind::Piston(_))
        && let Some(data) = data.piston
    {
        let mut piston = piston::MechanicalPiston::default();
        piston.data = data;
        be.piston = Some(Box::new(piston));
    }
    if matches!(kind, Kind::GantryShaft(_)) {
        be.gantries = data.gantries;
    }
    if matches!(kind, Kind::Pulley(_) | Kind::Elevator(_))
        && let Some(data) = data.pulley
    {
        let mut pulley = pulley::RopePulley::default();
        pulley.data = data;
        be.pulley = Some(Box::new(pulley));
    }
    be.source = data.source.and_then(|pos| match *pos {
        [x, y, z] => Some(Pos { x, y, z }),
        _ => None,
    });
    if let Some(network) = data.network {
        be.network = Some(network.id);
        be.stress = network.stress;
        be.capacity = network.capacity;
        be.network_size = network.size;
        be.last_stress_applied = network.added_stress;
        be.last_capacity_provided = network.added_capacity;
        be.overstressed = crate::server_settings::overstressed(be.capacity, be.stress);
    }
    if let Some(value) = data.scroll_value
        && !matches!(kind, Kind::Windmill(_) | Kind::ValveHandle(_))
    {
        be.generated = value.clamp(-MAX_SPEED, MAX_SPEED);
    }
    if matches!(kind, Kind::Belt(_)) {
        be.belt_casing = belt_casing::Casing::load(data.casing.as_deref());
        be.controller = if data.is_controller == Some(true) {
            Some(pos)
        } else {
            data.controller.and_then(|pos| match *pos {
                [x, y, z] => Some(Pos { x, y, z }),
                _ => None,
            })
        };
        be.belt_length = data.length.unwrap_or(0);
        be.belt_index = data.index.unwrap_or(0);
        if be.controller == Some(pos) {
            be.inventory = data.inventory;
        }
    }
    be
}

fn save(pos: Pos, be: &Be) -> KineticData {
    KineticData {
        owner: be
            .advancement_owner
            .as_ref()
            .map(|owner| advancements::encode_owner(owner.uuid)),
        speed: be.speed,
        sequence: be.sequence,
        sequence_program: be.gearshift.as_deref().cloned(),
        conveyor: be.conveyor.as_ref().map(|c| c.data.clone()),
        pointer: be.valve,
        powered_shaft: be.powered_shaft.as_deref().cloned(),
        press: be.press.as_ref().map(|press| press.data),
        deployer: be.deployer.as_deref().cloned(),
        drill: be
            .block_breaking
            .filter(|_| matches!(be.kind, Kind::Drill(_))),
        saw_breaking: be
            .block_breaking
            .filter(|_| matches!(be.kind, Kind::Saw(_))),
        saw_processing: be.saw_processing.as_ref().map(|saw| saw.data.clone()),
        arm: be.arm.as_deref().cloned(),
        crafter: be.crafter.as_ref().map(|crafter| crafter.data.clone()),
        basin_recipe: be
            .press
            .as_ref()
            .and_then(|press| press.basin_recipe.clone()),
        mixer: be.mixer.as_ref().map(|mixer| mixer.data.clone()),
        millstone: be.millstone.as_ref().map(|millstone| millstone.save()),
        bearing: be.bearing.as_ref().map(|bearing| bearing.data.clone()),
        piston: be.piston.as_ref().map(|piston| piston.data.clone()),
        gantries: be.gantries.clone(),
        pulley: be.pulley.as_ref().map(|pulley| pulley.data.clone()),
        source: be
            .source
            .map(|pos| fastnbt::IntArray::new(vec![pos.x, pos.y, pos.z])),
        network: be.network.map(|id| NetworkData {
            id,
            stress: be.stress,
            capacity: be.capacity,
            size: be.network_size,
            added_stress: be.last_stress_applied,
            added_capacity: be.last_capacity_provided,
        }),
        signal: chain_drive::from_kind(Some(be.kind))
            .and_then(|drive| drive.powered)
            .map(|_| i32::from(be.chain_signal)),
        scroll_value: match be.kind {
            Kind::Motor(_) | Kind::SpeedController(_) => Some(be.generated),
            Kind::ValveHandle(_) => be.valve_handle.map(|turn| turn.angle),
            Kind::Windmill(_) => be
                .bearing
                .as_ref()
                .map(|bearing| i32::from(bearing.counter_clockwise)),
            _ => None,
        },
        flow_score: be.kind.fluid_wheel().then_some(be.generated),
        in_use: be.kind.is_crank().then_some(be.generated.abs()),
        backwards: be.kind.is_crank().then(|| {
            be.valve_handle
                .map_or(be.generated < 0, |turn| turn.backwards)
        }),
        total_use_ticks: be.valve_handle.map(|turn| turn.total_use_ticks),
        start_angle: be.valve_handle.map(|_| 0),
        target_angle: be.valve_handle.map(|turn| turn.target_angle),
        ..belt_data(pos, be)
    }
}

fn belt_data(pos: Pos, be: &Be) -> KineticData {
    if !matches!(be.kind, Kind::Belt(_)) {
        return KineticData::default();
    }
    KineticData {
        controller: be
            .controller
            .map(|pos| fastnbt::IntArray::new(vec![pos.x, pos.y, pos.z])),
        is_controller: Some(be.controller == Some(pos)),
        length: Some(be.belt_length),
        index: Some(be.belt_index),
        casing: Some(be.belt_casing.saved().to_owned()),
        covered: Some(false),
        inventory: (be.controller == Some(pos)).then(|| {
            be.inventory
                .as_ref()
                .map_or_else(Default::default, belt_inventory::BeltInventory::captured)
        }),
        ..KineticData::default()
    }
}

fn restore_moved_belt(world: World<'_>, pos: Pos, saved: &[u8]) -> bool {
    let Ok(saved) = fastnbt::from_bytes::<KineticData>(saved) else {
        return false;
    };
    let data = KineticData {
        is_controller: saved.is_controller,
        casing: saved.casing,
        inventory: saved.inventory,
        ..KineticData::default()
    };
    fastnbt::to_bytes(&data).is_ok_and(|bytes| world.set_entity(pos, &bytes))
}

struct WorldLevel<'a> {
    world: World<'a>,
    states: &'static StateIds,
}

impl Level for WorldLevel<'_> {
    fn destroy(&mut self, pos: Pos) {
        self.world.destroy(pos, true);
    }

    fn has_neighbor_signal(&self, pos: Pos) -> bool {
        self.world.has_neighbor_signal(pos)
    }

    fn best_neighbor_signal(&self, pos: Pos) -> u8 {
        self.world.best_neighbor_signal(pos)
    }

    fn is_loaded(&self, pos: Pos) -> bool {
        let mut state = [content::UNLOADED_STATE];
        self.world.read(&[pos], &mut state) && state[0] != content::UNLOADED_STATE
    }

    fn replace(&mut self, pos: Pos, kind: Option<Kind>) {
        let mut current = [content::UNLOADED_STATE];
        if !self.world.read(&[pos], &mut current) {
            return;
        }
        if let Some(state) = belt::leftover(self.states, kind, self.states.wet(current[0])) {
            self.world.write(&[BlockUpdate {
                position: pos,
                state,
                flags: content::UPDATE_ALL,
            }]);
        }
    }

    fn set_kind(&mut self, pos: Pos, kind: Kind) {
        if let Some(state) = self.states.state_of(kind) {
            self.world.write(&[BlockUpdate {
                position: pos,
                state,
                flags: if matches!(kind, Kind::SequencedGearshift(_)) {
                    content::UPDATE_ALL
                } else {
                    content::UPDATE_CLIENTS
                },
            }]);
        }
    }
}

fn tick(world: World<'_>, time: u64, events: &[ContentEvent]) {
    let Some(states) = states() else { return };
    cart_couplings::tick(world);
    extendo_grip::tick(world);
    linked_controller::editor::tick(world);
    toolbox::tick(world);
    logistics_stock::tick(world, time, events);
    logistics_factory::tick(world, events);
    logistics_packager::tick(world, time, events);
    logistics_port::tick(world, time, events);
    logistics_table::tick(world, time, events);
    potato_cannon::tick(world);
    schematic::cannon::tick(world, time, events);
    mounted_contacts::release_expired(world);
    if events.is_empty()
        && !logistics_port::mail_needs_sync(world, time, events)
        && !cart_assembler_mounted::pending(world)
    {
        let id = world.id();
        if is_empty_world(id) {
            if CONTENT.get().is_some() {
                trains::track_service::fixture_events(world, time, events);
            }
            goggles::tick(world, time);
            return;
        }
        let has_world = {
            let worlds = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
            worlds.as_ref().is_some_and(|map| map.contains_key(&id))
        };
        if !has_world
            && !trains::station::has_saved_data(world)
            && !cart_assembler_mounted::has_saved_data(world)
        {
            mark_empty_world(id);
            if CONTENT.get().is_some() {
                trains::track_service::fixture_events(world, time, events);
            }
            goggles::tick(world, time);
            return;
        }
    }
    let (surprises, coupler_changes, deployer_actions) = with_world(world, |kinetics| {
        let mut level = WorldLevel { world, states };
        let mut gantry_changed = false;
        for event in events {
            cart_assembler_rail::event(world, event);
            if states.observers.contains_key(&event.state)
                || states.observers.contains_key(&event.previous)
            {
                content_observer::event(world, states, &mut kinetics.content_observers, event);
            }
            if states.links.contains_key(&event.state) || states.links.contains_key(&event.previous)
            {
                redstone_link::event(world, states, &mut kinetics.redstone_links, event);
            }
            if states.analog_levers.contains_key(&event.state)
                || states.analog_levers.contains_key(&event.previous)
            {
                analog_lever::event(world, states, &mut kinetics.analog_lever_visuals, event);
            }
            if states.redstone_memory.contains_key(&event.state)
                || states.redstone_memory.contains_key(&event.previous)
            {
                redstone_memory::event(world, states, &mut kinetics.redstone_memory, event, time);
            }
            if states.brass_diodes.contains_key(&event.state)
                || states.brass_diodes.contains_key(&event.previous)
            {
                brass_diodes::event(world, states, &mut kinetics.brass_diodes, event);
            }
            if states.desk_bells.contains_key(&event.state)
                || states.desk_bells.contains_key(&event.previous)
            {
                desk_bell::event(world, states, &mut kinetics.desk_bells, event);
            }
            if states.large_bells.contains_key(&event.state)
                || states.large_bells.contains_key(&event.previous)
            {
                large_bells::event(world, states, &mut kinetics.large_bells, event);
            }
            if states.placards.contains_key(&event.state)
                || states.placards.contains_key(&event.previous)
            {
                placard::event(world, states, &mut kinetics.placards, event);
            }
            if states.hatches.contains_key(&event.state)
                || states.hatches.contains_key(&event.previous)
            {
                item_hatch::event(world, states, &mut kinetics.hatches, event);
            }
            kinetics.creative_crates.event(world, states, event);
            kinetics.nixies.event(world, states, event);
            kinetics.display_links.event(states, event);
            kinetics.display_boards.event(states, event);
            kinetics.clipboards.event(states, event);
            kinetics.sliding_doors.event(world, states, event, false);
            if states.switches.contains_key(&event.state)
                || states.switches.contains_key(&event.previous)
            {
                threshold_switch::event(world, states, &mut kinetics.threshold_switches, event);
            }
            large_water_wheel::event(world, states, &mut kinetics.pending_wheel_parts, event);
            if [event.state, event.previous].into_iter().any(|state| {
                states.steam_whistles.contains_key(&state)
                    || states.whistle_extensions.contains_key(&state)
            }) {
                steam_whistle::event(world, states, &mut kinetics.steam_whistles, event);
            }

            // WS-2: recalculate fluid pipe faces when adjacent blocks change.
            if states.backtanks.contains_key(&event.state)
                || states.backtanks.contains_key(&event.previous)
            {
                kinetics.backtanks.event(world, states, event);
            }
            if matches!(states.kind(event.state), Some(Kind::Gauge(_)))
                || matches!(states.kind(event.previous), Some(Kind::Gauge(_)))
            {
                kinetics.kinetic_gauges.event(world, states, event);
            }
            if matches!(states.kind(event.state), Some(Kind::CuckooClock(..)))
                || matches!(states.kind(event.previous), Some(Kind::CuckooClock(..)))
            {
                kinetics.cuckoo_clocks.event(world, states, event);
            }
            kinetics.brackets.event(world, states, event);
            fluids::runtime::event(world, kinetics, event);
            kinetics.portable_interfaces.event(world, event);
            fluids::item_drain::event(world, &mut kinetics.item_drains, event);
            fluids::hose_pulley::event(world, &mut kinetics.hose_pulleys, event);
            blaze_burner::event(world, &mut kinetics.blaze_burners, event);
            fluids::spout::event(world, &mut kinetics.spouts, event);
            depot::event(world, &mut kinetics.depots, states, event);
            weighted_ejector::event(world, states, kinetics, event);
            kinetics.basin_visuals.event(world, states, event);
            chute::event(world, &mut kinetics.chutes, states, event);
            funnel::event(world, &mut kinetics.funnels, states, event);
            crusher::event(world, states, kinetics, event);
            pulley::event(world, states, event);
            elevator::event(world, states, event);
            chassis::event(world, states, event);
            sticker::event(world, states, event);
            seat::event(world, states, event);
            if states
                .by_id
                .get(&event.state)
                .is_some_and(|entry| matches!(entry.block, harvester::ID | plough::ID))
            {
                harvester::event(world, event);
            }
            let pos = event.position;
            if let Some(&control) = states.contraption_controls.get(&event.state)
                && matches!(
                    event.reason,
                    content::LOADED
                        | content::NEIGHBOR_CHANGED
                        | content::STATE_CHANGED
                        | content::MOVED_STATE_CHANGED
                )
            {
                let data = contraption_controls::update_power(world, pos);
                kinetics
                    .contraption_control_views
                    .show_at(world, pos, control, data, false);
            } else if states.contraption_controls.contains_key(&event.previous)
                || (event.reason == content::UNLOADED
                    && states.contraption_controls.contains_key(&event.state))
            {
                kinetics.contraption_control_views.clear_at(world, pos);
            }
            let (before, after) = (states.kind(event.previous), states.kind(event.state));
            if (event.reason == content::UNLOADED
                || before.is_some_and(|kind| after.is_none_or(|next| !kind.equivalent(next))))
                && let Some(breaker) = kinetics
                    .get_mut(pos)
                    .and_then(|be| be.block_breaking.as_mut())
            {
                breaker.overlay.clear(world);
            }
            kinetics
                .encased_cogwheel_visuals
                .event(world, pos, before, after);
            if matches!(before, Some(Kind::SequencedGearshift(_)))
                || matches!(after, Some(Kind::SequencedGearshift(_)))
            {
                kinetics.gearshift_visuals.event(
                    world,
                    pos,
                    after,
                    event.reason == content::UNLOADED,
                );
            }
            speed_controller::bracket_event(
                world,
                states,
                &mut kinetics.speed_controller_brackets,
                event,
                before,
                after,
            );
            if (event.reason == content::UNLOADED || !matches!(after, Some(Kind::Saw(_))))
                && let Some(mut display) = kinetics.saw_blades.remove(&pos)
            {
                display.clear(world);
            }
            if (event.reason == content::UNLOADED || !matches!(after, Some(Kind::Saw(_))))
                && let Some(processing) = kinetics
                    .get_mut(pos)
                    .and_then(|be| be.saw_processing.as_mut())
            {
                processing.clear_displays(world);
                if event.reason == content::STATE_CHANGED {
                    processing.drop_contents(world, pos);
                }
            }
            if (after.is_none_or(|kind| !matches!(kind, Kind::Belt(_)))
                || event.reason == content::UNLOADED)
                && let Some(mut displays) = kinetics.belt_casing_displays.remove(&pos)
            {
                displays.clear(world);
            }
            if matches!(
                event.reason,
                content::STATE_CHANGED | content::MOVED_STATE_CHANGED | content::LOADED
            ) {
                let (previous, current) = (
                    chain_drive::from_kind(before),
                    chain_drive::from_kind(after),
                );
                if match (previous, current) {
                    (Some(previous), Some(current)) => !previous.same_topology(current),
                    (None, None) => false,
                    _ => true,
                } {
                    chain_drive::refresh(world, states, pos);
                }
            }
            if matches!(event.reason, content::STATE_CHANGED)
                && let Some(Kind::Crafter(block)) = before
                && !matches!(after, Some(Kind::Crafter(_)))
            {
                crafter::remove(world, kinetics, pos, block);
            }
            if matches!(event.reason, content::NEIGHBOR_CHANGED | content::LOADED)
                && let Some(Kind::HandCrank(facing) | Kind::ValveHandle(facing)) = after.or(before)
                && hand_crank::supported(world, pos, facing) == Some(false)
            {
                world.destroy(pos, true);
                continue;
            }
            if (event.reason == content::UNLOADED
                || (matches!(before, Some(Kind::Arm(_))) && !matches!(after, Some(Kind::Arm(_)))))
                && let Some(mut display) = kinetics.arm_displays.remove(&pos)
            {
                display.clear(world);
            }
            if (event.reason == content::UNLOADED
                || (matches!(before, Some(Kind::Deployer { .. }))
                    && !matches!(after, Some(Kind::Deployer { .. }))))
                && let Some(mut displays) = kinetics.deployer_displays.remove(&pos)
            {
                displays.clear(world);
            }
            if before == Some(Kind::Mixer)
                && after != before
                && let Some(mixer) = kinetics.get_mut(pos).and_then(|be| be.mixer.as_mut())
            {
                mixer.clear(world);
            }
            gantry_changed |= matches!(before, Some(Kind::GantryShaft(_)))
                || matches!(after, Some(Kind::GantryShaft(_)));
            match event.reason {
                content::LOADED => {
                    if let Some(kind) = after {
                        if kind == Kind::Backtank && backtank::remove_taken(world, pos) {
                            continue;
                        }
                        kinetics.insert(pos, load(world, pos, kind));
                    }
                }
                content::UNLOADED => {
                    if let Some(be) = kinetics.get_mut(pos) {
                        if let Some(crafter) = &mut be.crafter {
                            crafter.hide(world);
                        }
                        if let Some(bearing) = &mut be.bearing {
                            bearing.clear_displays(world);
                        }
                        if let Some(piston) = &mut be.piston {
                            piston.clear_displays(world, pos);
                        }
                        for gantry in &mut be.gantries {
                            gantry.clear_displays(world);
                        }
                        if let Some(pulley) = &mut be.pulley {
                            pulley.clear_displays(world, pos);
                        }
                    }
                    kinetics.unload(pos);
                }
                content::NEIGHBOR_CHANGED => {
                    if let Some(be) = kinetics.get_mut(pos) {
                        match be.kind {
                            Kind::Fan(_) => be.fan = None,
                            Kind::Drill(_) | Kind::Saw(_) => {
                                be.block_breaking
                                    .get_or_insert_with(Default::default)
                                    .wake();
                                be.dirty = true;
                            }
                            _ => {}
                        }
                        if be.belt_casing != belt_casing::Casing::None {
                            be.dirty = true;
                        }
                    }
                    kinetics.neighbor_changed(&mut level, pos);
                }
                _ => match (before, after) {
                    (Some(before), Some(Kind::ChainDrive(drive)))
                        if before.same_block(Kind::ChainDrive(drive)) =>
                    {
                        kinetics.reconfigure_chain(&mut level, pos, drive);
                    }
                    (Some(before), Some(after @ Kind::EncasedCogwheel(_)))
                        if before.same_block(after) && !before.equivalent(after) =>
                    {
                        kinetics.reconfigure(&mut level, pos, after);
                    }
                    (
                        Some(Kind::SequencedGearshift(before)),
                        Some(after @ Kind::SequencedGearshift(next)),
                    ) if before.axis() != next.axis() => {
                        kinetics.reconfigure(&mut level, pos, after);
                    }
                    (Some(before), Some(after)) if before.equivalent(after) => {
                        kinetics.set_kind(pos, after);
                    }
                    (Some(before), Some(after)) if before.same_block(after) => {
                        kinetics.reset(pos, after);
                    }
                    _ => {
                        if before.is_some() {
                            if event.reason == content::MOVED_STATE_CHANGED {
                                kinetics.remove_moved(&mut level, pos);
                            } else if before == Some(Kind::ChainConveyor) {
                                logistics_chain::remove(world, kinetics, &mut level, pos);
                            } else {
                                kinetics.remove(&mut level, pos);
                            }
                        }
                        if let Some(kind) = after {
                            let mut be = if matches!(
                                kind,
                                Kind::Arm(_)
                                    | Kind::Saw(_)
                                    | Kind::Valve(_)
                                    | Kind::ValveHandle(_)
                                    | Kind::SequencedGearshift(_)
                            ) && event.reason == content::MOVED_STATE_CHANGED
                            {
                                load(world, pos, kind)
                            } else {
                                Be::new(kind)
                            };
                            if let Kind::Belt(belt) = kind {
                                let cased = states
                                    .by_id
                                    .get(&event.state)
                                    .is_some_and(|state| state.selector.contains("casing=true"));
                                if cased || belt.part == kinetics::Part::Start {
                                    let saved = load(world, pos, kind);
                                    be.belt_casing = saved.belt_casing;
                                    be.inventory = saved.inventory;
                                }
                            }
                            kinetics.insert(pos, be);
                        }
                    }
                },
            }
            states.refresh_impact(kinetics, event);
        }
        for (pos, uuid) in std::mem::take(&mut kinetics.machine_placers) {
            if let Some(be) = kinetics.get_mut(pos) {
                be.advancement_owner = Some(Box::new(advancements::MachineOwner::new(uuid)));
                be.dirty = true;
            }
        }
        if gantry_changed {
            gantry::refresh_lines(world, &mut level, kinetics);
        }
        kinetics.tick(&mut level);
        speed_controller::award_running(world, kinetics);
        let mut encased_cogwheel_visuals = std::mem::take(&mut kinetics.encased_cogwheel_visuals);
        encased_cogwheel_visuals.tick(world, time, kinetics);
        kinetics.encased_cogwheel_visuals = encased_cogwheel_visuals;
        let mut gearshift_visuals = std::mem::take(&mut kinetics.gearshift_visuals);
        gearshift_visuals.tick(world, time, kinetics);
        kinetics.gearshift_visuals = gearshift_visuals;
        kinetics.contraption_control_views.tick(world);
        logistics_chain::tick(world, kinetics);
        water_wheel::tick(world, time, events, states, kinetics, &mut level);
        if let Some(&content) = CONTENT.get() {
            trains::track_service::fixture_events(world, time, events);
            let rails_changed = kinetics.rail_updates.tick(world, content, time, events);
            kinetics
                .signal_updates
                .tick(world, content, time, events, rails_changed);
            if trains::station::tick(world, content, events, time, &mut kinetics.train_runtime) {
                kinetics.signal_updates.trains_changed();
            }
        }
        kinetics.fluid_tanks.tick(world, time, events);
        steam_engine::tick(world, states, kinetics, &mut level, events, time);
        // WS-2: distribute pump RPM as directional pipe pressures.
        let valve_changed = fluids::runtime::tick_valves(world, kinetics);
        fluids::hose_pulley::tick(world, kinetics);
        fluids::runtime::pressure_tick(world, kinetics, events, valve_changed);
        portable_interface::tick_energy_visuals(world, kinetics);
        fluids::spout::tick(world, &mut kinetics.spouts, time);
        funnel::update_states(world, states, kinetics);
        belt_tunnel::update(world, states, kinetics, events);
        press::tick(world, states, kinetics);
        let deployer_actions = deployer::tick(world, time, kinetics);
        drill::tick(world, kinetics, time);
        crafter::tick(world, kinetics, time);
        blaze_burner::tick(world, &mut kinetics.blaze_burners);
        mixer::tick(world, time, states, kinetics);
        let mut mounted_carts = std::mem::take(&mut kinetics.mounted_carts);
        mounted_carts.tick(world, time, &states.contraption_blocks, kinetics);
        kinetics.mounted_carts = mounted_carts;
        bearing::tick(world, &states.contraption_blocks, kinetics, &mut level);
        piston::tick(world, &states.contraption_blocks, kinetics);
        gantry::tick(world, &states.contraption_blocks, kinetics);
        elevator::sync_floors(world, states, kinetics, events);
        pulley::tick(world, states, kinetics);
        for (pos, millstone) in kinetics.dropped_millstones.drain(..) {
            millstone.drop_contents(world, pos);
        }
        millstone::tick(world, kinetics);
        let mut backtanks = std::mem::take(&mut kinetics.backtanks);
        backtanks.tick(world, kinetics, time);
        kinetics.backtanks = backtanks;
        belt_movement::tick(world, kinetics, states);
        arm::tick(world, states, kinetics, time);
        threshold_switch::tick(world, states, kinetics, time);
        belt_inventory::tick(world, kinetics);
        brass_tunnel::tick(world, states, kinetics);
        fluids::item_drain::tick(world, kinetics);
        addon_item_output::tick(world, kinetics);
        addon_stationary_item_output::tick(world, kinetics);
        chute::tick(world, states, kinetics, time);
        funnel::tick(world, kinetics);
        content_observer::tick(world, states, kinetics);
        redstone_link::tick(world, states, &mut kinetics.redstone_links);
        analog_lever::tick(world, states, &mut kinetics.analog_lever_visuals, time);
        brass_diodes::tick(world, states, &mut kinetics.brass_diodes);
        redstone_memory::tick(world, states, &mut kinetics.redstone_memory, time);
        desk_bell::tick(world, states, &mut kinetics.desk_bells);
        large_bells::tick(world, states, &mut kinetics.large_bells, time);
        kinetics.vaults.tick(world, states, events, time);
        placard::tick(world, states, &mut kinetics.placards);
        item_hatch::tick(world, states, &mut kinetics.hatches);
        kinetics.creative_crates.tick(world, states, time);
        kinetics
            .nixies
            .tick(world, states, &kinetics.signal_updates, time);
        display_board::tick(world, states, kinetics, time);
        let mut display_links = std::mem::take(&mut kinetics.display_links);
        display_links.tick(world, states, kinetics, time);
        kinetics.display_links = display_links;
        kinetics.clipboards.tick(world, states);
        kinetics.sliding_doors.tick(world, time);
        funnel::pull_from_depots(world, kinetics);
        depot::tick(world, kinetics);
        weighted_ejector::tick(world, states, kinetics);
        fan::tick(world, kinetics);
        crusher::tick(world, states, kinetics, time);
        let mut basin_visuals = std::mem::take(&mut kinetics.basin_visuals);
        basin_visuals.tick(world, kinetics, time);
        kinetics.basin_visuals = basin_visuals;
        let mut kinetic_gauges = std::mem::take(&mut kinetics.kinetic_gauges);
        kinetic_gauges.tick(world, kinetics, time);
        kinetics.kinetic_gauges = kinetic_gauges;
        let mut clocks = std::mem::take(&mut kinetics.cuckoo_clocks);
        let surprises = clocks.tick(world, kinetics, time);
        kinetics.cuckoo_clocks = clocks;
        flush(world, kinetics);
        (
            surprises,
            kinetics.train_runtime.coupler_changes(world, time),
            deployer_actions,
        )
    });
    // Native player actions can synchronously call Create's block/item handlers.
    // Never execute them while the world-state mutex is held.
    deployer::run_actions(world, deployer_actions);
    for pos in surprises {
        cuckoo_clock::detonate(world, states, pos);
    }
    for pos in coupler_changes {
        world.update_comparator_output(pos);
    }
    goggles::tick(world, time);
}

fn redstone_signal(query: &interaction::RedstoneQuery<'_>) -> u8 {
    if let Some(states) = states()
        && let Some(&control) = states.redstone_memory.get(&query.state)
    {
        return redstone_memory::signal(control, query, states);
    }
    if let Some(powered) = CONTENT
        .get()
        .and_then(|&content| trains::observer::powered(content, query.state))
    {
        return if powered && !query.direct { 15 } else { 0 };
    }
    if let Some(state) = states().and_then(|states| states.observers.get(&query.state)) {
        content_observer::signal(*state, query)
    } else if let Some(state) = states().and_then(|states| states.links.get(&query.state)) {
        redstone_link::signal(*state, query)
    } else if let Some(mount) = states().and_then(|states| states.analog_levers.get(&query.state)) {
        analog_lever::signal(*mount, query)
    } else if let Some(diode) = states().and_then(|states| states.brass_diodes.get(&query.state)) {
        brass_diodes::signal(*diode, query)
    } else if let Some(bell) = states().and_then(|states| states.desk_bells.get(&query.state)) {
        desk_bell::signal(*bell, query)
    } else if let Some(placard) = states().and_then(|states| states.placards.get(&query.state)) {
        placard::signal(*placard, query)
    } else if states().is_some_and(|states| states.switches.contains_key(&query.state)) {
        threshold_switch::signal(query)
    } else {
        elevator::signal(query)
    }
}

fn redstone_connects(state: u32, direction: u8) -> bool {
    if let Some(&control) = states().and_then(|states| states.redstone_memory.get(&state)) {
        return redstone_memory::connects(control, direction);
    }
    if CONTENT
        .get()
        .and_then(|&content| trains::observer::powered(content, state))
        .is_some()
    {
        return direction < 6;
    }
    if let Some(observer) = states().and_then(|states| states.observers.get(&state)) {
        content_observer::connects(*observer, direction)
    } else if let Some(link) = states().and_then(|states| states.links.get(&state)) {
        redstone_link::connects(*link)
    } else if states().is_some_and(|states| states.analog_levers.contains_key(&state)) {
        direction < 6
    } else if let Some(diode) = states().and_then(|states| states.brass_diodes.get(&state)) {
        brass_diodes::connects(*diode, direction)
    } else if states().is_some_and(|states| {
        states.desk_bells.contains_key(&state)
            || states.placards.contains_key(&state)
            || states.nixies.contains_key(&state)
    }) {
        direction < 6
    } else {
        threshold_switch::connects(state, direction) || elevator::connects(state, direction)
    }
}

// BlockPhysics uses one landing trampoline per module. Seats and
// Weighted Ejectors keep their individual behaviour behind that callback.
fn on_content_landed(world: World<'_>, pos: Pos, state: u32, entity: Entity<'_>, distance: f64) {
    if matches!(
        states().and_then(|states| states.kind(state)),
        Some(Kind::WeightedEjector(_))
    ) {
        weighted_ejector::living::on_landed(world, pos, state, entity);
    } else {
        seat::on_landed(world, pos, state, entity, distance);
    }
}

fn player_placed(world: World<'_>, player: Entity<'_>, pos: Pos, state: u32) {
    schematic::cannon::player_placed(world, player, pos, state);
    if let Some(states) = states() {
        elevator::player_placed(world, pos, state, states);
        if states
            .kind(state)
            .is_some_and(advancements::uses_machine_owner)
            && let Some(uuid) = moddedmc_api::mobs::require()
                .ok()
                .and_then(|mobs| mobs.uuid(player))
        {
            with_world(world, |kinetics| kinetics.machine_placers.insert(pos, uuid));
        }
        if states.steam_engines.contains_key(&state)
            || states.steam_whistles.contains_key(&state)
            || fluids::runtime::is_tank(state)
        {
            advancements::record_placer(world, pos, player);
        }
        if matches!(states.kind(state), Some(Kind::HosePulley(_)))
            || fluids::runtime::is_item_drain(state)
            || fluids::runtime::is_spout(state)
            || fluids::runtime::uses_pipe_placer(state)
        {
            advancements::record_machine_placer(world, pos, player);
        }
    }
    if toolbox::is_toolbox(state) {
        toolbox::player_placed(world, player, pos);
        return;
    }
    display_link::player_placed(world, player, pos, state);
    logistics_chain::player_placed(world, player, pos, state);
    logistics_port::player_placed(world, player, pos, state);
    logistics_stock::player_placed(world, player, pos, state);
    logistics_factory::player_placed(world, player, pos);
    if states().is_some_and(|states| states.clipboards.contains_key(&state)) {
        clipboard::player_placed(world, player, pos);
        return;
    }
    logistics_table::player_placed(world, player, pos);
    if states().is_some_and(|states| matches!(states.kind(state), Some(Kind::Arm(_)))) {
        arm::player_placed(world, player, pos);
    } else {
        belt_tunnel::player_placed(world, player, pos, state);
    }
}

fn content_replaced(world: World<'_>, event: &ContentEvent) {
    if let Some(states) = states() {
        bracket::replaced(world, states, event);
    }
    lectern_controller::replaced(world, event);
    logistics_factory::replaced(world, event);
    logistics_packager::replaced(world, event);
    logistics_port::replaced(world, event);
    logistics_stock::replaced(world, event);
    logistics_table::replaced(world, event);
    fluids::tank_connectivity::replaced(world, event);
    basin::replaced(world, event);
    item_vault::replaced(world, event);
    placard::replaced(world, event);
    item_hatch::replaced(world, event);
    creative_crate::replaced(world, event);
}

fn player_will_destroy(context: &moddedmc_api::interaction::PlayerWillDestroy<'_>) {
    toolbox::player_will_destroy(context);
    logistics_factory::player_will_destroy(context);
    logistics_chain::player_will_destroy(context);
    if let Some(states) = states() {
        clipboard::player_will_destroy(context, states);
    }
    piston::player_will_destroy(context);
    large_water_wheel::player_will_destroy(context);
}

fn validate_kinetic_placement(context: &UseOnBlock<'_>) -> UseResult {
    let (Some(content), Some(states), Some(player), Some(step)) = (
        CONTENT.get(),
        states(),
        context.player.and_then(|player| player.view()),
        FACES.get(usize::from(context.face)),
    ) else {
        return UseResult::Fail;
    };
    let mut clicked = [content::UNLOADED_STATE];
    if !context.world.read(&[context.position], &mut clicked)
        || clicked[0] == content::UNLOADED_STATE
    {
        return UseResult::Fail;
    }
    let position = if states.replaceable.contains(&clicked[0]) {
        context.position
    } else {
        offset(context.position, *step)
    };
    let Some(state) = content.state(context.item) else {
        return UseResult::Fail;
    };
    if placed_state(Placement {
        world: context.world,
        state,
        position,
        // The placement callback sees the direction from the new block to its support.
        face: context.face ^ 1,
        sneak: context.sneaking,
        yaw: player.yaw,
        pitch: player.pitch,
    })
    .is_some()
    {
        UseResult::Pass
    } else {
        UseResult::Fail
    }
}

fn receive_item(offer: item_input::Offer<'_>) -> u32 {
    if basin::automation::matches(offer.state) {
        return basin::automation::offer(offer, None);
    }
    if millstone::is_millstone(offer.state) {
        return millstone::offer(offer, None);
    }
    if CONTENT
        .get()
        .is_some_and(|content| trains::station::is_station(*content, offer.state))
    {
        return trains::station::receive_template(offer);
    }
    if portable_interface::is_storage(offer.state) {
        return portable_storage::receive(offer);
    }
    if logistics_stock::is_ticker(offer.state) {
        return logistics_checkout::receive_item(&offer);
    }
    if toolbox::is_toolbox(offer.state) {
        return toolbox::receive(offer);
    }
    if let Some(accepted) = logistics_port::receive_item(&offer) {
        return accepted;
    }
    if let Some(accepted) = logistics_packager::receive_item(&offer) {
        return accepted;
    }
    if states().is_some_and(|states| states.vaults.contains_key(&offer.state)) {
        item_vault::receive(offer)
    } else if states().is_some_and(|states| creative_crate::is_crate(states, offer.state)) {
        creative_crate::receive(offer)
    } else if states().is_some_and(|states| states.tunnels.contains_key(&offer.state)) {
        belt_tunnel::receive_item(offer)
    } else {
        crafter::receive_item(offer)
    }
}

fn extract_item(take: item_input::Take<'_>) -> Option<Vec<u8>> {
    if basin::automation::matches(take.state) {
        return basin::automation::take(take, None);
    }
    if millstone::is_millstone(take.state) {
        return millstone::take(take, None);
    }
    if CONTENT
        .get()
        .is_some_and(|content| trains::station::is_station(*content, take.state))
    {
        return trains::station::extract_template(take);
    }
    if portable_interface::is_storage(take.state) {
        return portable_storage::extract_one(take);
    }
    if logistics_stock::is_ticker(take.state) {
        return logistics_checkout::extract_item(take);
    }
    if logistics_packager::is_package_machine(take.state) {
        return logistics_packager::extract_item(take);
    }
    if toolbox::is_toolbox(take.state) {
        return toolbox::extract(take);
    }
    if states().is_some_and(|states| states.vaults.contains_key(&take.state)) {
        item_vault::extract(take)
    } else if states().is_some_and(|states| creative_crate::is_crate(states, take.state)) {
        creative_crate::extract(take)
    } else {
        logistics_port::extract_item(take)
    }
}

fn item_use(context: &mut ItemUse<'_>) -> ItemUseResult {
    if let Some(result) = logistics_chain::use_item(context) {
        return result;
    }
    if let Some(&content) = CONTENT.get() {
        match context.item {
            trains::observer::ID => return trains::observer::use_item(context, content),
            trains::signal::ID => return trains::signal::use_item(context, content),
            trains::station::ID => return trains::station::use_item(context, content),
            _ => {}
        }
    }
    match context.item {
        potato_cannon::ID => potato_cannon::use_item(context),
        linked_controller::ID => linked_controller::use_item(context),
        clipboard::ID => clipboard::use_item(context),
        list_filter::ID => list_filter::use_item(context),
        attribute_filter::ID => attribute_filter::use_item(context),
        experience_materials::NUGGET => experience_materials::use_item(context),
        logistics_package::FILTER => logistics_config::filter_use(context),
        trains::schedule::ID => trains::schedule_mail::use_item(context),
        logistics_shop::LIST => logistics_shop::discard(context),
        logistics_stock::LINK
        | logistics_stock::TICKER
        | logistics_stock::REQUESTER
        | logistics_factory::ID => logistics_stock::item_use(context),
        id if logistics_package::is_package(id) => logistics_package::item_use(context),
        _ => sandpaper::item_use(context),
    }
}

fn pre_use_on_block(context: &mut UseOnBlock<'_>) -> UseResult {
    glue::pre_use(context)
        .or_else(|| display_link::pre_use(context))
        .or_else(|| clipboard::pre_use(context))
        .or_else(|| value_settings::pre_use(context))
        .or_else(|| arm::pre_use(context))
        .unwrap_or_else(|| lectern_controller::pre_use(context))
}

fn use_on_block(context: &mut UseOnBlock<'_>) -> UseResult {
    if cart_assembler_mounted::portable::is_portable(context.item) {
        return cart_assembler_mounted::portable::place(context);
    }
    if let Some(result) = states().and_then(|states| redstone_memory::wrench(context, states)) {
        return result;
    }
    if let Some(states) = states()
        && let Some(result) = toolbox::use_on_block(context, states)
    {
        return result;
    }
    if let Some(states) = states()
        && let Some(result) = bracket::use_on_block(context, states)
    {
        return result;
    }
    if let Some(result) = fluids::runtime::use_on_pipe(context) {
        return result;
    }
    if let Some(states) = states()
        && let Some(result) = encased_cogwheel::use_on_block(context, states)
    {
        return result;
    }
    if context.item == linked_controller::ID
        && let Some(result) = linked_controller::bind(context)
    {
        return result;
    }
    if let Some(result) = logistics_table::wrench_pickup(context) {
        return result;
    }
    if let Some(result) = logistics_chain::wrench_pickup(context) {
        return result;
    }
    if let Some(result) = logistics_shop::discard_on(context) {
        return result;
    }
    if let Some(result) = logistics_factory::use_item_on(context) {
        return result;
    }
    if logistics_package::is_package(context.item) {
        return logistics_package_entity::use_on_block(context);
    }
    if context.item == clipboard::ID {
        return states().map_or(UseResult::Fail, |states| {
            clipboard::use_on_block(context, states)
        });
    }
    if context.item == arm::ID {
        return states().map_or(UseResult::Fail, |states| arm::select(context, states));
    }
    if context.item == blaze_burner::EMPTY {
        return blaze_burner::capture(context);
    }
    if matches!(context.item, CASING | BRASS_CASING | WRENCH)
        && let Some(result) = shaft_casing::use_on_shaft(context)
    {
        return result;
    }
    if context.item == WRENCH
        && let Some(states) = states()
        && let Some(result) = chain_drive::wrench(context, states)
    {
        return result;
    }
    if context.item == WRENCH
        && let Some(result) =
            metal_ladder::rotate(context).or_else(|| decor::wrench_pickup(context))
    {
        return result;
    }
    if context.item == WRENCH
        && let Some(states) = states()
        && let Some(result) = wrench_rotate::use_on_block(context, states)
    {
        return result;
    }
    if context.item == glue::ID {
        return glue::use_on_block(context);
    }
    // TrackBlockItem's two-click rail placement.
    if context.item == "create:track" {
        return trains::use_on_block(context);
    }
    if matches!(
        context.item,
        water_wheel::ID
            | large_water_wheel::ID
            | hand_crank::ID
            | belt_tunnel::ID
            | belt_tunnel::BRASS
            | harvester::ID
            | plough::ID
            | steam_engine::ID
            | steam_whistle::ID
    ) || valve_handle::is_handle(context.item)
    {
        return validate_kinetic_placement(context);
    }
    if context.item == large_water_wheel::STRUCTURE {
        return UseResult::Fail;
    }
    if context.item == trains::schedule::ID
        && let Some(&content) = CONTENT.get()
    {
        return trains::station::use_schedule(context, content);
    }
    if context.item == trains::station::ID {
        let Some(&content) = CONTENT.get() else {
            return UseResult::Fail;
        };
        return trains::station::use_on_block(context, content);
    }
    if context.item == trains::observer::ID {
        let Some(&content) = CONTENT.get() else {
            return UseResult::Fail;
        };
        return trains::observer::use_on_block(context, content);
    }
    if context.item == trains::signal::ID {
        let Some(&content) = CONTENT.get() else {
            return UseResult::Fail;
        };
        return trains::signal::use_on_block(context, content);
    }
    if context.item == RAILWAY_CASING
        && let Some(&content) = CONTENT.get()
    {
        let result = trains::station::use_casing(context, content);
        if result != UseResult::Pass {
            return result;
        }
    }
    let application = manual_application::use_on_block(context);
    if application != UseResult::Pass {
        return application;
    }
    if context.item == chute::ID {
        chute::use_on_block(context)
    } else {
        belt::use_on_block(context)
    }
}

/// `useItemOn` for the mod's blocks.
fn use_block(context: &mut UseBlock<'_>) -> BlockUseResult {
    if let Some(result) = schematic::cannon::use_block(context) {
        return result;
    }
    if let Some(result) = schematic::table::use_block(context) {
        return result;
    }
    if let Some(result) = cart_assembler_rail::refuse_unmatched_exchange(context) {
        return result;
    }
    if let Some(result) = value_settings::use_block(context) {
        return result;
    }
    if let Some(result) = display_board::use_block(context) {
        return result;
    }
    if let Some(result) = logistics_factory::use_block(context) {
        return result;
    }
    if let Some(result) = display_link::use_block(context) {
        return result;
    }
    if let Some(result) = toolbox::use_block(context) {
        return result;
    }
    if let Some(result) = lectern_controller::use_block(context) {
        return result;
    }
    if let Some(result) = logistics_table::use_block(context) {
        return result;
    }
    if let Some(result) = logistics_stock::use_block(context) {
        return result;
    }
    if let Some(result) = logistics_port::select_station(context) {
        return result;
    }
    if let Some(states) = states()
        && states.kind(context.state) == Some(Kind::ChainConveyor)
    {
        return logistics_chain::use_block(context, states);
    }
    if let Some(result) = logistics_port::use_block(context) {
        return result;
    }
    if let Some(result) = logistics_packager::use_block(context) {
        return result;
    }
    if let Some(states) = states() {
        if let Some(&control) = states.contraption_controls.get(&context.state) {
            return contraption_controls::use_block(context, control);
        }
        if let Some(result) = clipboard::copy_from(context, states) {
            return result;
        }
        if let Some(&state) = states.clipboards.get(&context.state) {
            return clipboard::use_block(context, state);
        }
        if let Some(result) = metal_ladder::use_block(context, states) {
            return result;
        }
        if let Some(block) = states.by_id.get(&context.state)
            && block.kind == Some(Kind::Backtank)
        {
            return backtank::use_block(context, block.block);
        }
        if let Some(&block) = states.steam_engines.get(&context.state) {
            return steam_engine::use_block(context, states, block);
        }
        if let Some(result) = steam_whistle::use_block(context, states) {
            return result;
        }
        if let Some(result) = arm::select_custom(context, states) {
            return result;
        }
        if let Some(&state) = states.links.get(&context.state) {
            return with_world(context.world, |kinetics| {
                redstone_link::use_block(context, states, state, &mut kinetics.redstone_links)
            });
        }
        if states.analog_levers.contains_key(&context.state) {
            return analog_lever::use_block(context);
        }
        if let Some(&control) = states.redstone_memory.get(&context.state) {
            return redstone_memory::use_block(context, control);
        }
        if let Some(&diode) = states.brass_diodes.get(&context.state)
            && let Some(result) = brass_diodes::use_block(context, diode)
        {
            return result;
        }
        if let Some(Kind::SequencedGearshift(gear)) = states.kind(context.state) {
            return sequenced_gearshift::use_block(context, gear).unwrap_or(BlockUseResult::Pass);
        }
        if let Some(&bell) = states.desk_bells.get(&context.state) {
            return with_world(context.world, |kinetics| {
                desk_bell::use_block(context, bell, &mut kinetics.desk_bells)
            });
        }
        if let Some(&bell) = states.large_bells.get(&context.state) {
            return with_world(context.world, |kinetics| {
                large_bells::use_block(context, bell, &mut kinetics.large_bells)
            });
        }
        if let Some(&placard) = states.placards.get(&context.state) {
            return with_world(context.world, |kinetics| {
                placard::use_block(context, placard, &mut kinetics.placards)
            });
        }
        if let Some(&hatch) = states.hatches.get(&context.state) {
            return with_world(context.world, |kinetics| {
                item_hatch::use_block(context, hatch, &mut kinetics.hatches)
            });
        }
        if creative_crate::is_crate(states, context.state) {
            return creative_crate::use_block(context);
        }
        if let Some(&nixie) = states.nixies.get(&context.state) {
            return with_world(context.world, |kinetics| {
                nixie_tube::use_block(context, states, nixie, &mut kinetics.nixies)
            });
        }
        if let Some(&state) = states.observers.get(&context.state) {
            return with_world(context.world, |kinetics| {
                let observer = kinetics
                    .content_observers
                    .entry(context.position)
                    .or_insert_with(|| {
                        content_observer::Observer::load(context.world, context.position)
                    });
                content_observer::use_block(context, states, state, observer)
            });
        }
        if states.switches.contains_key(&context.state) {
            return with_world(context.world, |kinetics| {
                threshold_switch::use_block(context, states, kinetics)
            });
        }
        if matches!(states.kind(context.state), Some(Kind::Arm(_))) {
            return with_world(context.world, |kinetics| arm::use_block(context, kinetics));
        }
    }
    if let Some(result) = states().and_then(|states| elevator::use_contact(context, states)) {
        return result;
    }
    if let Some(result) = states().and_then(|states| belt_tunnel::use_block(context, states)) {
        return result;
    }
    if let Some(&content) = CONTENT.get() {
        if glue::targets_door(context, content) {
            return BlockUseResult::Pass;
        }
        if let Some(result) = trains::observer::use_block(context, content) {
            return result;
        }
        if let Some(result) = trains::station::use_station(context, content) {
            return result;
        }
        if let Some(result) = trains::track_service::use_fixture(context) {
            return result;
        }
        if let Some(result) = trains::station::use_assembly_track(context, content) {
            return result;
        }
    }
    if matches!(
        states().and_then(|states| states.kind(context.state)),
        Some(Kind::HandCrank(_))
    ) {
        return hand_crank::turn(context);
    }
    if let Some(states) = states()
        && matches!(states.kind(context.state), Some(Kind::ValveHandle(_)))
    {
        return valve_handle::use_block(context, states);
    }
    if let Some(Kind::Deployer { facing, .. }) =
        states().and_then(|states| states.kind(context.state))
    {
        return with_world(context.world, |kinetics| {
            deployer::use_block(kinetics, context, facing)
        });
    }
    if let Some(states) = states()
        && let Some(Kind::SpeedController(axis)) = states.kind(context.state)
    {
        return speed_controller::use_block(context, states, axis);
    }
    if states().is_some_and(|states| states.chutes.contains_key(&context.state)) {
        return with_world(context.world, |kinetics| {
            chute::use_item_on(context.world, &mut kinetics.chutes, context)
        });
    }
    if let Some(result) = fluids::runtime::use_smart_pipe(context) {
        return result;
    }
    // The vanilla interaction has a distinct empty-hand phase. The bearing
    // and rope controls use it to assemble/disassemble, not just the
    // item-use phase exercised by the protocol bot's explicit block use.
    if let Some(states) = states() {
        match states.kind(context.state) {
            Some(Kind::Bearing(_) | Kind::Windmill(_) | Kind::Clockwork(_)) => {
                return with_world(context.world, |kinetics| {
                    bearing::use_item_on(kinetics, &states.contraption_blocks, context)
                });
            }
            Some(Kind::Pulley(_) | Kind::Elevator(_)) => {
                return with_world(context.world, |kinetics| {
                    pulley::use_item_on(kinetics, context)
                });
            }
            _ => {}
        }
    }
    if !context.with_item {
        if let Some(Kind::Crafter(block)) = states().and_then(|states| states.kind(context.state)) {
            return with_world(context.world, |kinetics| {
                crafter::use_ordinary_empty(kinetics, block, context)
            });
        }
        if let Some(states) = states()
            && states
                .funnels
                .get(&context.state)
                .is_some_and(|state| state.brass)
        {
            return with_world(context.world, |kinetics| {
                funnel::use_item_on(context.world, states, kinetics, context)
            });
        }
        if fluids::runtime::is_item_drain(context.state) {
            return with_world(context.world, |kinetics| {
                fluids::item_drain::use_ordinary_empty(&mut kinetics.item_drains, context)
            });
        }
        if states().is_some_and(|states| depot::is_depot(states, context.state)) {
            return with_world(context.world, |kinetics| {
                depot::use_ordinary_empty(&mut kinetics.depots, context)
            });
        }
        return BlockUseResult::Pass;
    }
    if !context.sneaking
        && let Some(&content) = CONTENT.get()
        && trains::signal::has_state(content, context.state)
        && context
            .stack
            .read()
            .and_then(|bytes| fastnbt::from_bytes::<fastnbt::Value>(&bytes).ok())
            .as_ref()
            .and_then(processing_recipes::item_id)
            == Some(WRENCH)
        && trains::signal::wrench(context.world, content, context.position)
    {
        return BlockUseResult::Success;
    }
    if let Some(result) = fluids::runtime::use_item_on(context) {
        return result;
    }
    if let Some(result) = blaze_burner::use_lit(context) {
        return result;
    }
    if blaze_burner::is_burner(context.state) {
        if let Some(result) = logistics_stock::use_blaze_keeper(context) {
            return result;
        }
        return with_world(context.world, |kinetics| {
            blaze_burner::use_item(&mut kinetics.blaze_burners, context)
                .unwrap_or(BlockUseResult::TryEmptyHand)
        });
    }
    let Some(states) = states() else {
        return BlockUseResult::Pass;
    };
    if let Some(entry) = states.by_id.get(&context.state)
        && sail::is_sail(entry.block)
    {
        return sail::use_item_on(context, states, &entry.selector);
    }
    if let Some(entry) = states
        .by_id
        .get(&context.state)
        .filter(|entry| seat::is_seat(entry.block))
    {
        return seat::use_item_on(context, &entry.selector);
    }
    if states
        .by_id
        .get(&context.state)
        .is_some_and(|state| chassis::is_chassis(state.block))
    {
        return chassis::use_item_on(context);
    }
    if states.funnels.contains_key(&context.state) {
        return with_world(context.world, |kinetics| {
            funnel::use_item_on(context.world, states, kinetics, context)
        });
    }
    if depot::is_depot(states, context.state) {
        return with_world(context.world, |kinetics| {
            depot::use_item_on(&mut kinetics.depots, context)
        });
    }
    if let Some(Kind::WeightedEjector(facing)) = states.kind(context.state) {
        return weighted_ejector::use_item(context, facing);
    }
    if basin::is_basin(states, context.state) {
        return basin::use_item_on(context);
    }
    match states.kind(context.state) {
        Some(Kind::Belt(belt)) => with_world(context.world, |kinetics| {
            belt_casing::apply(context, kinetics, states, belt)
                .unwrap_or_else(|| belt_inventory::use_item_on(kinetics, context))
        }),
        Some(Kind::Millstone) => with_world(context.world, |kinetics| {
            millstone::use_item_on(kinetics, context)
        }),
        Some(Kind::Crafter(block)) => with_world(context.world, |kinetics| {
            crafter::use_item_on(kinetics, states, block, context)
        }),
        Some(Kind::Piston(block)) => with_world(context.world, |kinetics| {
            piston::use_item_on(kinetics, block, context)
        }),
        Some(Kind::Saw(block)) => with_world(context.world, |kinetics| {
            saw_processing::use_block(kinetics, context, block)
        }),
        Some(Kind::GantryCarriage(_)) => with_world(context.world, |kinetics| {
            gantry::use_item_on(kinetics, context)
        }),
        _ => BlockUseResult::TryEmptyHand,
    }
}

fn entity_inside(world: World<'_>, pos: Pos, state: u32, entity: Entity<'_>) {
    if fluids::runtime::is_item_drain(state) {
        with_world(world, |kinetics| {
            if let Some(drain) = kinetics.item_drains.get_mut(&pos) {
                fluids::item_drain::on_landed(pos, drain, entity);
            }
        });
        return;
    }
    let Some(states) = states() else { return };
    if basin::is_basin(states, state) {
        basin::on_landed(world, pos, entity);
        return;
    }
    if states
        .crusher_controllers
        .get(&state)
        .is_some_and(|(_, valid)| *valid)
    {
        with_world(world, |kinetics| {
            crusher::entity_inside(world, kinetics, pos, state, entity)
        });
        return;
    }
    if depot::is_depot(states, state) {
        with_world(world, |kinetics| {
            if let Some(depot) = kinetics.depots.get_mut(&pos) {
                depot::on_landed(world, pos, depot, entity);
            }
        });
        return;
    }
    if let Some(&state) = states.funnels.get(&state) {
        with_world(world, |kinetics| {
            funnel::entity_inside(world, kinetics, pos, state, entity)
        });
        return;
    }
    match states.kind(state) {
        Some(Kind::Turntable) => turntable_entity_inside(world, pos, entity),
        Some(Kind::Drill(_)) => {
            drill::entity_inside(world, pos, entity, release_damage_keys::DRILL)
        }
        Some(Kind::Saw(block)) => saw_processing::entity_inside(world, pos, block, entity),
        Some(Kind::Belt(belt)) => with_world(world, |kinetics| {
            belt_movement::entity_inside(world, kinetics, states, pos, state, belt, entity);
        }),
        _ => {}
    }
}

/// `TurntableBlock.entityInside`. Players turn on their own client, so the server leaves them alone.
fn turntable_entity_inside(world: World<'_>, pos: Pos, entity: Entity<'_>) {
    let Some(view) = entity.view() else { return };
    if !view.on_ground || view.motion[1] > 0.0 || view.position[1] < f64::from(pos.y as f32 + 0.5) {
        return;
    }
    let speed = with_world(world, |kinetics| kinetics.get(pos).map(Be::get_speed)).unwrap_or(0.0)
        * 3.0
        / 10.0;
    if speed == 0.0 || view.kind & ENTITY_PLAYER != 0 {
        return;
    }
    let mut change = EntityChange {
        mask: entities::SET_YAW,
        yaw: view.yaw - speed,
        ..EntityChange::default()
    };
    if view.kind & ENTITY_LIVING != 0 {
        // setNoActionTime(20) has no Pumpkin counterpart yet; hurtMarked resends the motion.
        let diff = view.head_yaw - speed;
        change.mask |= entities::SET_BODY_YAW
            | entities::SET_HEAD_YAW
            | entities::SET_ON_GROUND
            | entities::SET_MOTION;
        change.body_yaw = diff;
        change.head_yaw = diff;
        change.on_ground = false;
        change.motion = view.motion;
    }
    entity.change(&change);
}

/// Save changed block entities and show their speed (`getSpeed`, zero when overstressed).
fn flush(world: World<'_>, kinetics: &mut Kinetics) {
    let dirty = kinetics.take_dirty_positions();
    let mut nbt_buf = Vec::new();
    for &pos in &dirty {
        let (kind, belt_casing, axis, rpm, is_addon) = {
            let Some(be) = kinetics.get(pos) else {
                continue;
            };
            let axis = be.kind.axis();
            let rpm = if matches!(be.kind, Kind::Crafter(_)) {
                0.0
            } else if let Some(turn) = be.valve_handle {
                turn.rendered_rpm(be.generated, be.get_speed())
            } else {
                be.get_speed()
            };
            (be.kind, be.belt_casing, axis, rpm, be.addon.is_some())
        };
        if is_addon {
            let saved = kinetics
                .get(pos)
                .is_some_and(|be| addon_kinetics::flush(world, pos, be));
            kinetics.finish_save(pos, saved);
            continue;
        }
        let custom_save = matches!(
            kind,
            Kind::HosePulley(_)
                | Kind::Pump(_)
                | Kind::DisplayBoard(_)
                | Kind::Backtank
                | Kind::WeightedEjector(_)
                | Kind::Gauge(_)
        );
        let saved = if custom_save {
            let mut data = {
                let Some(be) = kinetics.get(pos) else {
                    continue;
                };
                let mut data = save(pos, be);
                data.bracket = kinetics.brackets.saved(pos);
                data
            };
            if matches!(kind, Kind::HosePulley(_)) {
                fluids::hose_pulley::save_kinetics(world, pos, &data)
            } else if matches!(kind, Kind::Pump(_)) {
                fluids::runtime::save_pump_kinetics(world, pos, &mut data)
            } else if matches!(kind, Kind::DisplayBoard(_)) {
                display_board::save_kinetics(world, pos, &data)
            } else if kind == Kind::Backtank {
                backtank::save_kinetics(world, pos, &data)
            } else if matches!(kind, Kind::WeightedEjector(_)) {
                weighted_ejector::save_kinetics(world, pos, &data)
            } else if let Kind::Gauge(gauge) = kind {
                kinetics
                    .get(pos)
                    .is_some_and(|be| kinetic_gauge::save_kinetics(world, pos, gauge, be, &data))
            } else {
                false
            }
        } else {
            let covered = if matches!(kind, Kind::Belt(_))
                && let Some(states) = states()
            {
                Some(belt_casing::display(
                    world,
                    pos,
                    kind,
                    belt_casing,
                    kinetics,
                    states,
                ))
            } else {
                None
            };
            let bracket = kinetics.brackets.saved(pos);
            let Some(be) = kinetics.get(pos) else {
                continue;
            };
            nbt_buf.clear();
            let view = save_borrowed(pos, be, bracket, covered);
            fastnbt::to_writer(&mut nbt_buf, &view).is_ok() && world.set_entity(pos, &nbt_buf)
        };
        kinetics.finish_save(pos, saved);
        // Rotation is best-effort: the host returns false for blocks without a rotating
        // model (e.g. middle belt segments). It must not keep a successful save dirty.
        let _ = world.rotate(pos, axis, rpm);
    }
    kinetics.recycle_positions(dirty);
}

#[cfg(test)]
#[test]
fn borrowed_kinetic_save_matches_owned_nbt() -> Result<(), fastnbt::error::Error> {
    let pos = Pos { x: 4, y: 64, z: -2 };
    let mut be = Be::new(Kind::Shaft(0));
    be.speed = 16.0;
    be.source = Some(Pos { x: 3, y: 64, z: -2 });
    be.network = Some(42);
    be.capacity = 256.0;
    be.stress = 32.0;
    be.network_size = 5;
    let owned = fastnbt::to_bytes(&save(pos, &be))?;
    let borrowed = fastnbt::to_bytes(&save_borrowed(pos, &be, None, None))?;
    assert_eq!(owned, borrowed);
    Ok(())
}

moddedmc_api::export_mod!(Create);
