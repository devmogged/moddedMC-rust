mod discovery;
mod galena;
mod heart;
mod magnet;
mod spire;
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
};

const WATER: &str = "minecraft:water";

static CONTENT: OnceLock<Content> = OnceLock::new();
static PHYSICS: OnceLock<BlockPhysics> = OnceLock::new();
static LIGHT: OnceLock<BlockLight> = OnceLock::new();
static FLUIDS: OnceLock<FluidWorld> = OnceLock::new();
static ITEMS: OnceLock<Items> = OnceLock::new();
static BIOMES: OnceLock<Biomes> = OnceLock::new();

struct AlexsCaves;

impl Mod for AlexsCaves {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let content = content::require()?;
        content.require_block_entityless()?;
        content.require_block_material()?;
        content.require_neighbor_shape()?;
        content.require_can_survive()?;
        interaction::require()?.require_extension(InteractionExtension::Redstone)?;
        magnet::require(content)?;
        discovery::require(content)?;
        content.require_extension(WorldExtension::FaceSturdy)?;
        content.require_extension(WorldExtension::FluidId)?;
        let _ = FLUIDS.set(fluid_world::require()?);

        let _ = CONTENT.set(content);
        let _ = PHYSICS.set(block_physics::require()?);
        let _ = LIGHT.set(block_light::require()?);
        let _ = ITEMS.set(items::require()?);
        let _ = BIOMES.set(worldgen_biomes::require()?);
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let content = *CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?;
        let physics = *PHYSICS.get().ok_or(RegistrationError::InvalidDefinition)?;
        let light = *LIGHT.get().ok_or(RegistrationError::InvalidDefinition)?;
        let items = *ITEMS.get().ok_or(RegistrationError::InvalidDefinition)?;
        galena::register(content, physics, registry)?;
        galena::register_strata(content, physics, light, items, registry)?;
        galena::register_activator(content, physics, registry)?;
        magnet::register(content, physics, light, registry)?;
        heart::register(content, physics, registry)?;
        spire::register(content, physics, registry)?;
        discovery::register(items, registry)?;
        content.on_tick(registry, tick)?;
        interaction::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_redstone(
                registry,
                galena::activator_signal,
                galena::activator_connects,
            )?;
        content.on_neighbor_shape(registry, update_shape)?;
        let biomes = *BIOMES.get().ok_or(RegistrationError::InvalidDefinition)?;
        worldgen::register(content, biomes, registry)
    }
}

fn tick(world: World<'_>, tick: u64, events: &[ContentEvent]) {
    magnet::tick(world, tick, events);
    discovery::tick(world);
}

fn place(placement: Placement<'_>) -> Option<u32> {
    if heart::handles_state(placement.state) {
        heart::place(placement)
    } else if magnet::handles_state(placement.state) {
        magnet::place(placement)
    } else if spire::handles_state(placement.state) {
        spire::place(placement)
    } else {
        galena::place(placement)
    }
}

fn update_shape(update: NeighborShape<'_>) -> Option<u32> {
    heart::update_shape(&update);
    spire::update_shape(&update).or_else(|| galena::update_pillar(update))
}

moddedmc_api::export_mod!(AlexsCaves, id = "alexscaves");
