mod abyssal_altar;
mod abyssal_spawns;
mod abyssal_water_bolt;
mod abyssal_waves;
mod abyssmarine;
mod actor_catalog;
mod amber_monolith;
mod ambersol;
mod aquatic_goals;
mod aquatic_life;
mod atlatitan;
mod attached_plants;
mod barrels;
mod bone;
mod brainiac;
mod bubbled;
mod burrow_terrain;
mod candicorn;
mod candy_cane_hook;
mod candy_decor;
mod candy_shapes;
mod candy_spawns;
mod caniac;
mod canopy_foragers;
mod caramel_cube;
mod catalog;
mod cave_armor;
mod cave_artifacts;
mod cave_clusters;
mod cave_connections;
mod cave_deposits;
mod cave_devices;
mod cave_eggs;
mod cave_fluids;
mod cave_foods;
mod cave_gear;
mod cave_hardware;
mod cave_scaffolding;
mod cave_signs;
mod cave_supplies;
mod cave_tubes;
mod cave_vines;
mod cave_wood_controls;
mod cave_wood_doors;
mod confection_oven;
mod corrodent;
mod deep_one_barter;
mod deep_one_combat;
mod deep_one_knight;
mod deep_one_mage;
mod deep_one_reputation;
mod deep_one_social;
mod desolate_dagger;
mod dinosaur_breeding;
mod dinosaur_chops;
mod discovery;
mod discs;
mod diving_helmet;
mod drain;
mod dreadbow;
mod drowned_diving_gear;
mod extinction_spear;
mod face_decor;
mod ferrouslime;
mod flight_terrain;
mod forlorn_light;
mod forlorn_spawns;
mod formations;
mod forsaken;
mod frostmint;
mod frostmint_spear;
mod galena;
mod galena_gauntlet;
mod gammaroach;
mod gloomoth_light;
mod gobthumper;
mod gossamer_worm;
mod grottoceratops;
mod gum_worm;
mod gumbeeper;
mod gummy_bear;
mod heart;
mod hologram_projector;
mod hullbreaker;
mod ink_bombs;
mod lanternfish_school;
mod licoroot_growth;
mod licowitch;
mod luxtructosaurus;
mod magic_conch;
mod magnet;
mod magnetic_light;
mod magnetic_nodes;
mod magnetron;
mod marine_snow;
mod melted_caramel;
mod mine_guardian;
mod mob_catalog;
mod muck;
mod multipart_motion;
mod neodymium;
mod notor;
mod nuclear_bomb;
mod nuclear_furnace;
mod nuclear_siren;
mod nucleeper;
mod ores;
mod paintings;
mod pet_commands;
mod pewen_branch;
mod pewen_tree;
mod plants;
mod primitive_club;
mod primordial_flora;
mod primordial_materials;
mod primordial_plants;
mod quarry;
mod radiation;
mod raycat;
mod raygun;
mod release_block_defaults;
mod release_block_landings;
mod release_block_shapes;
mod release_block_strengths;
mod release_book;
mod release_damage_keys;
mod release_diets;
mod release_drink_timing;
mod release_entities;
mod release_entity_traits;
mod release_fluids;
mod release_goals;
mod release_ground_routes;
mod release_item_catalog;
mod release_item_maps;
mod release_item_stack_limits;
mod release_layouts;
mod release_machine_owners;
mod release_machine_recipes;
mod release_repair;
mod release_saved_fields;
mod release_settings;
mod release_sounds;
mod release_spawns;
mod release_support;
mod release_tool_properties;
mod release_triggers;
mod relicheirus;
mod remote_detonator;
mod retained_terrain;
mod sea_pig;
mod sea_staff;
mod spears;
mod spire;
mod static_materials;
mod submarine;
mod submarine_assembly;
mod submarine_visual;
mod sugar_staff;
mod sweets;
mod terrain_actor;
mod tesla_bulb;
mod totem_of_possession;
mod toxic_materials;
mod tremorsaurus_hunt;
mod tremorsaurus_taming;
mod tremorzilla;
mod tripodfish_perch;
mod underzealot;
mod vesper;
mod vessels;
mod volcanic_core;
mod watcher;
mod weapon_enchantments;
mod wood_fixtures;
mod workstations;
mod worldgen;

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    block_light::{self, BlockLight},
    block_physics::{self, BlockPhysics},
    content::{self, Content, ContentEvent, NeighborShape, Placement, World, WorldExtension},
    fluid_world::{self, FluidWorld},
    interaction::{self, InteractionExtension},
    items::{self, Items},
    worldgen_biomes::{self, Biomes},
    worldgen_configured_features::{self, ConfiguredFeatures},
    worldgen_procedural_structures::{self, Structures},
};

const WATER: &str = "minecraft:water";

fn projectile_impact(event: moddedmc_api::mobs::ProjectileImpact<'_>) -> bool {
    if deep_one_social::corner::ink_impact(&event) {
        return true;
    }
    tesla_bulb::projectile_hit(&event);
    frostmint::projectile_hit(&event);
    nuclear_bomb::projectile_hit(&event);
    false
}

static CONTENT: OnceLock<Content> = OnceLock::new();
static PHYSICS: OnceLock<BlockPhysics> = OnceLock::new();
static LIGHT: OnceLock<BlockLight> = OnceLock::new();
static FLUIDS: OnceLock<FluidWorld> = OnceLock::new();
static ITEMS: OnceLock<Items> = OnceLock::new();
static BIOMES: OnceLock<Biomes> = OnceLock::new();
static CONFIGURED_FEATURES: OnceLock<ConfiguredFeatures> = OnceLock::new();
static STRUCTURES: OnceLock<Structures> = OnceLock::new();

struct AlexsCaves;

impl Mod for AlexsCaves {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        release_item_maps::start()?;
        let content = content::require()?;
        content.require_block_entityless()?;
        content.require_axe_stripping()?;
        cave_signs::require(content)?;
        cave_devices::require(content)?;
        hologram_projector::require(content)?;
        confection_oven::require(content)?;
        gobthumper::require(content)?;
        candy_cane_hook::require(content)?;
        gum_worm::require(content)?;
        barrels::require(content)?;
        cave_fluids::require()?;
        marine_snow::require(content)?;
        content.require_extension(WorldExtension::CollisionShape)?;
        content.require_potted_plant()?;
        content.require_block_material()?;
        content.require_neighbor_shape()?;
        content.require_can_survive()?;
        content.require_state_shapes()?;
        content.require_glass_render()?;
        content.require_multipart_model()?;
        content::placement::require()?;
        primordial_flora::require(content)?;
        cave_vines::require(content)?;
        pewen_tree::require(content)?;
        content.require_extension(WorldExtension::CompareState)?;
        content.require_extension(WorldExtension::CompareTransition)?;
        moddedmc_api::loaded_volume::require_cell_replace()?;
        content.require_extension(WorldExtension::MobWorldQueries)?;
        tesla_bulb::require(content)?;
        frostmint::require()?;
        ambersol::require(content)?;
        nuclear_furnace::require(content)?;
        nuclear_siren::require(content)?;
        nuclear_bomb::require(content)?;
        remote_detonator::require(content)?;
        mob_catalog::require(content)?;
        abyssal_spawns::require(content)?;
        magnetron::require(content)?;
        canopy_foragers::require(content)?;
        volcanic_core::require(content)?;
        drain::require(content)?;
        bubbled::require()?;
        sea_staff::require(content)?;
        raygun::require(content)?;
        dreadbow::require(content)?;
        galena_gauntlet::require(content)?;
        quarry::require(content)?;
        sugar_staff::require(content)?;
        magic_conch::require(content)?;
        moddedmc_api::effects::require()?.require_mob_sound_profile()?;
        ferrouslime::require(content)?;
        sea_pig::require(content)?;
        relicheirus::require()?;
        caramel_cube::require(content)?;
        caniac::require(content)?;
        candicorn::require()?;
        gummy_bear::require(content)?;
        aquatic_life::require(content)?;
        actor_catalog::require()?;
        abyssal_waves::require_ortholance()?;
        mine_guardian::require(content)?;
        vessels::require()?;
        submarine::require()?;
        submarine_assembly::require(content)?;
        drowned_diving_gear::require(content)?;
        diving_helmet::require(content)?;
        muck::require(content)?;
        dinosaur_chops::require(content)?;
        abyssmarine::require()?;
        abyssal_altar::require(content)?;
        interaction::require()?.require_extension(InteractionExtension::Redstone)?;
        magnet::require(content)?;
        discovery::require(content)?;
        sweets::require()?;
        totem_of_possession::require(content)?;
        radiation::require()?;
        raycat::require(content)?;
        items::require_defaults()?;
        moddedmc_api::tags::require()?;
        items::require()?.require_crafting_remainder()?;
        items::require_block_defaults()?;
        content.require_extension(WorldExtension::FaceSturdy)?;
        content.require_extension(WorldExtension::DescribeState)?;
        content.require_extension(WorldExtension::FluidId)?;
        content.require_extension(WorldExtension::SupportFaces)?;
        content.require_extension(WorldExtension::CollisionShape)?;
        moddedmc_api::tags::require()?;
        let _ = FLUIDS.set(fluid_world::require()?);

        worldgen::abyssal_ruins::require_wreck(content)?;
        let _ = CONTENT.set(content);
        let physics = block_physics::require()?;
        physics.require_state_predicates()?;
        physics.require_falling()?;
        physics.require_mining_experience()?;
        physics.require_landing_bounce()?;
        physics.require_landing_damage_multiplier()?;
        cave_eggs::require_trampling(physics)?;
        let _ = PHYSICS.set(physics);
        let _ = LIGHT.set(block_light::require()?);
        let _ = ITEMS.set(items::require()?);
        let _ = BIOMES.set(worldgen_biomes::require()?);
        let configured = worldgen_configured_features::require()?;
        configured.require_region_queries()?;
        configured.require_region_collision()?;
        configured.require_region_block_entities()?;
        let _ = CONFIGURED_FEATURES.set(configured);
        let structures = worldgen_procedural_structures::require()?;
        structures.require_biome_sections()?;
        structures.require_block_entities()?;
        structures.require_terrain()?;
        moddedmc_api::structure_cells::require()?;
        moddedmc_api::resources::require()?;
        let _ = STRUCTURES.set(structures);
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let content = *CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?;
        let physics = *PHYSICS.get().ok_or(RegistrationError::InvalidDefinition)?;
        let light = *LIGHT.get().ok_or(RegistrationError::InvalidDefinition)?;
        let items = *ITEMS.get().ok_or(RegistrationError::InvalidDefinition)?;
        galena::register(content, physics, registry)?;
        ores::register(content, physics, light, registry)?;
        catalog::register(content, physics, light, items, registry)?;
        abyssmarine::register(content, physics, registry)?;
        ambersol::register(content, physics, light, registry)?;
        dinosaur_chops::register(content, physics, registry)?;
        candy_decor::register(content, physics, registry)?;
        candy_shapes::register(content, physics, light, registry)?;
        cave_clusters::register(content, physics, registry)?;
        cave_deposits::register(content, physics, registry)?;
        cave_eggs::register(content, physics, registry)?;
        face_decor::register(content, physics, registry)?;
        formations::register(content, physics, light, registry)?;
        toxic_materials::register(content, physics, light, registry)?;
        wood_fixtures::register(content, physics, registry)?;
        cave_wood_doors::register(content, physics, registry)?;
        paintings::register(content, physics, registry)?;
        attached_plants::register(content, physics, registry)?;
        bone::register(content, physics, registry)?;
        plants::register(content, physics, registry)?;
        cave_vines::register(content, physics, light, registry)?;
        cave_tubes::register(content, physics, registry)?;
        primordial_plants::register(content, physics, registry)?;
        pewen_branch::register(content, physics, registry)?;
        primordial_flora::register(content, physics, registry)?;
        discs::register(registry)?;
        static_materials::register(items, registry)?;
        cave_supplies::register(registry)?;
        cave_armor::register(registry)?;
        drowned_diving_gear::register(registry)?;
        cave_foods::register(registry)?;
        cave_gear::register(registry)?;
        remote_detonator::register(registry)?;
        bubbled::register(registry)?;
        sea_staff::register(registry)?;
        raygun::register(registry)?;
        dreadbow::register(registry)?;
        cave_fluids::register(registry)?;
        primordial_materials::register(registry)?;
        sweets::register(registry)?;
        frostmint::register(physics, registry)?;
        content.on_can_survive(registry, can_survive)?;
        galena::register_strata(content, physics, light, items, registry)?;
        galena::register_activator(content, physics, registry)?;
        magnet::register(content, physics, light, registry)?;
        heart::register(content, physics, registry)?;
        neodymium::register(content, physics, light, registry)?;
        magnetic_light::register(content, physics, light, registry)?;
        spire::register(content, physics, registry)?;
        tesla_bulb::register(content, physics, light, registry)?;
        moddedmc_api::mobs::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_projectile_impact(registry, projectile_impact)?;
        discovery::register(items, registry)?;
        cave_signs::register(content, physics, registry)?;
        cave_devices::register(content, physics, light, registry)?;
        hologram_projector::register(registry)?;
        drain::register(registry)?;
        abyssal_altar::register(registry)?;
        workstations::register(registry)?;
        nuclear_furnace::register(content, registry)?;
        nuclear_siren::register()?;
        content.on_comparator_output(
            registry,
            &[
                dinosaur_chops::RAW,
                dinosaur_chops::COOKED,
                nuclear_siren::ID,
            ],
            |world, pos, state| {
                nuclear_siren::comparator(world, pos, state)
                    .unwrap_or_else(|| dinosaur_chops::comparator(state))
            },
        )?;
        cave_connections::register(content, physics, registry)?;
        cave_hardware::register(content, physics, light, registry)?;
        cave_scaffolding::register(content, physics, registry)?;
        cave_wood_controls::register(content, physics, registry)?;
        release_item_maps::register(registry)?;
        cave_artifacts::register(registry)?;
        mob_catalog::register(registry)?;
        magnetron::register(registry)?;
        relicheirus::register(registry)?;
        canopy_foragers::register(registry)?;
        magic_conch::register(registry)?;
        caramel_cube::register(registry)?;
        caniac::register(registry)?;
        candicorn::register(registry)?;
        release_sounds::register(registry)?;
        ferrouslime::register(registry)?;
        sea_pig::register(registry)?;
        gummy_bear::register(registry)?;
        confection_oven::register(registry)?;
        aquatic_life::register(registry)?;
        actor_catalog::register(registry)?;
        abyssal_waves::register_ortholance(registry)?;
        mine_guardian::register(registry)?;
        vessels::register(registry)?;
        volcanic_core::register(registry)?;
        amber_monolith::register(registry)?;
        worldgen::abyssal_ruins::register_wreck(content, registry)?;
        content.on_active_entity_tick_end(
            registry,
            &[
                amber_monolith::ID,
                confection_oven::ID,
                gobthumper::ID,
                hologram_projector::ID,
                worldgen::abyssal_ruins::PENDING_WRECK,
            ],
            tick_active_block_entity,
        )?;
        submarine::register(registry)?;
        submarine_assembly::register(registry)?;
        radiation::register(registry)?;
        raycat::register(registry)?;
        content.on_tick(registry, tick)?;
        interaction::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_use_block(registry, use_block)?;
        interaction::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_use_item(registry, use_item)?;
        interaction::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_redstone(
                registry,
                galena::activator_signal,
                galena::activator_connects,
            )?;
        content.on_neighbor_shape(registry, update_shape)?;
        let features = *CONFIGURED_FEATURES
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?;
        worldgen::register_features(features, registry)?;
        let biomes = *BIOMES.get().ok_or(RegistrationError::InvalidDefinition)?;
        let structures = *STRUCTURES
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?;
        worldgen::caves::register(structures, registry)?;
        worldgen::register(content, biomes, registry)
    }

    fn menu_click(&self, player: moddedmc_api::Player<'_>, action: &str) {
        discovery::book_click(&player, action);
    }
}

fn tick_active_block_entity(
    world: World<'_>,
    now: i64,
    pos: moddedmc_api::Pos,
    state: u32,
    incarnation: u64,
) {
    if worldgen::abyssal_ruins::is_wreck(state) {
        worldgen::abyssal_ruins::tick_wreck(world, now, pos, state, incarnation);
    } else if confection_oven::is_oven(state) {
        confection_oven::tick(world, pos, state, incarnation);
    } else if gobthumper::is_thumper(state) {
        gobthumper::tick(world, now, pos, state, incarnation);
    } else if hologram_projector::is_projector(state) {
        hologram_projector::tick(world, pos, state, incarnation);
    } else {
        amber_monolith::tick(world, now, pos, state, incarnation);
    }
}

fn tick(world: World<'_>, tick: u64, events: &[ContentEvent]) {
    cave_signs::tick(world, events);
    primitive_club::tick(world);
    dreadbow::tick(world);
    galena_gauntlet::tick(world);
    gummy_bear::publish_ready(world);
    relicheirus::publish_ready(world);
    atlatitan::stomp::publish_ready(world);
    terrain_actor::settle_ready(world);
    confection_oven::expire_ready(world);
    barrels::ginger::publish_ready(world);
    magnet::tick(world, tick, events);
    tesla_bulb::on_changes(world, events);
    nuclear_furnace::on_changes(world, events);
    abyssal_altar::on_changes(world, events);
    nuclear_siren::tick(world, events);
    remote_detonator::tick(world);
    volcanic_core::tick(world, events);
    discovery::tick(world);
    diving_helmet::tick(world);
    submarine_assembly::on_changes(world, events);
    licowitch::crucible::tick(world, events);
    licowitch::prune_bodies(world);
    quarry::track_sites(world, events);
}

fn use_block(args: &mut interaction::UseBlock<'_>) -> interaction::BlockUseResult {
    discovery::spelunkery::use_block(args)
        .or_else(|| paintings::carve(args))
        .or_else(|| hologram_projector::use_block(args))
        .or_else(|| abyssal_altar::use_block(args))
        .or_else(|| licowitch::crucible::use_block(args))
        .or_else(|| nuclear_furnace::use_block(args))
        .or_else(|| nuclear_bomb::use_block(args))
        .or_else(|| barrels::use_block(args))
        .unwrap_or_else(|| magnet::use_block(args))
}

fn use_item(args: &mut interaction::UseItem<'_>) -> interaction::UseResult {
    if matches!(args.item, ink_bombs::ID | ink_bombs::GLOW_ID) {
        return ink_bombs::use_item(args);
    }
    if args.item == remote_detonator::ID {
        return remote_detonator::request(args);
    }
    if args.item == quarry::SMASHER {
        return quarry::use_item(args);
    }
    match submarine::use_item(args) {
        interaction::UseResult::Pass => discovery::use_item(args),
        handled => handled,
    }
}

fn place(placement: Placement<'_>) -> Option<u32> {
    if heart::handles_state(placement.state) {
        heart::place(placement)
    } else if magnet::handles_state(placement.state) {
        magnet::place(placement)
    } else if spire::handles_state(placement.state) {
        spire::place(placement)
    } else if tesla_bulb::handles_state(placement.state) {
        tesla_bulb::place(placement)
    } else {
        catalog::place_axis(&placement)
            .or_else(|| toxic_materials::place(&placement))
            .or_else(|| paintings::place(&placement))
            .or_else(|| galena::place(placement))
    }
}

fn native_place(placement: content::placement::Context<'_>) -> Option<u32> {
    magnetic_light::select(&placement)
        .or_else(|| candy_decor::select(&placement))
        .or_else(|| candy_shapes::select(&placement))
        .or_else(|| plants::select(&placement))
        .or_else(|| cave_clusters::select(&placement))
        .or_else(|| cave_eggs::select(&placement))
        .or_else(|| cave_vines::select(&placement))
        .or_else(|| cave_tubes::select(&placement))
        .or_else(|| cave_deposits::select(&placement))
        .or_else(|| face_decor::select(&placement))
        .or_else(|| formations::select(&placement))
        .or_else(|| attached_plants::select(&placement))
        .or_else(|| primordial_flora::select(&placement))
        .or_else(|| pewen_branch::select(&placement))
        .or_else(|| bone::select(&placement))
        .or_else(|| abyssmarine::select(&placement))
        .or_else(|| dinosaur_chops::select(&placement))
        .or_else(|| cave_devices::select(&placement))
        .or_else(|| cave_connections::select(&placement))
        .or_else(|| cave_hardware::select(&placement))
        .or_else(|| cave_scaffolding::select(&placement))
        .or_else(|| cave_wood_controls::select(&placement))
        .or_else(|| neodymium::place(placement))
}

fn can_replace(placement: content::placement::Context<'_>) -> bool {
    cave_deposits::can_replace(&placement)
        || cave_clusters::can_replace(&placement)
        || cave_connections::can_replace(&placement)
        || cave_eggs::can_replace(&placement)
}

fn can_survive(world: World<'_>, pos: moddedmc_api::Pos, state: u32) -> bool {
    nuclear_furnace::survives(world, pos, state)
        .or_else(|| magnetic_light::survive(world, pos, state))
        .or_else(|| tesla_bulb::survives(world, pos, state))
        .or_else(|| face_decor::survives(world, pos, state))
        .or_else(|| primordial_plants::survives(world, pos, state))
        .or_else(|| primordial_flora::survives(world, pos, state))
        .or_else(|| pewen_branch::survives(world, pos, state))
        .or_else(|| cave_clusters::survives(world, pos, state))
        .or_else(|| cave_vines::survives(world, pos, state))
        .or_else(|| cave_tubes::survives(world, pos, state))
        .or_else(|| candy_shapes::survives(world, pos, state))
        .or_else(|| plants::survives(world, pos, state))
        .or_else(|| attached_plants::survives(world, pos, state))
        .or_else(|| cave_hardware::survives(world, pos, state))
        .or_else(|| cave_wood_controls::survives(world, pos, state))
        .unwrap_or_else(|| spire::can_survive(world, pos, state))
}

fn update_shape(update: NeighborShape<'_>) -> Option<u32> {
    abyssmarine::update_shape(&update);
    heart::update_shape(&update);
    ambersol::update_shape(&update)
        .or_else(|| nuclear_furnace::update_shape(&update))
        .or_else(|| neodymium::update(&update))
        .or_else(|| candy_decor::update_shape(&update))
        .or_else(|| cave_clusters::update_shape(&update))
        .or_else(|| cave_vines::update_shape(&update))
        .or_else(|| cave_tubes::update_shape(&update))
        .or_else(|| candy_shapes::update_shape(&update))
        .or_else(|| face_decor::update_shape(&update))
        .or_else(|| magnetic_light::update(&update))
        .or_else(|| tesla_bulb::update_shape(&update))
        .or_else(|| spire::update_shape(&update))
        .or_else(|| plants::update_shape(&update))
        .or_else(|| primordial_plants::update_shape(&update))
        .or_else(|| primordial_flora::update_shape(&update))
        .or_else(|| pewen_branch::update_shape(&update))
        .or_else(|| attached_plants::update_shape(&update))
        .or_else(|| cave_devices::update_shape(&update))
        .or_else(|| cave_connections::update_shape(&update))
        .or_else(|| cave_hardware::update_shape(&update))
        .or_else(|| cave_wood_controls::update_shape(&update))
        .or_else(|| galena::update_pillar(update))
}

moddedmc_api::export_mod!(AlexsCaves, id = "alexscaves");
