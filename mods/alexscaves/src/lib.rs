mod galena;
mod magnet;

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    block_light::{self, BlockLight},
    block_physics::{self, BlockPhysics},
    content::{self, Content, Placement},
    interaction::{self, InteractionExtension},
    items::{self, Items},
};

static CONTENT: OnceLock<Content> = OnceLock::new();
static PHYSICS: OnceLock<BlockPhysics> = OnceLock::new();
static LIGHT: OnceLock<BlockLight> = OnceLock::new();
static ITEMS: OnceLock<Items> = OnceLock::new();

struct AlexsCaves;

impl Mod for AlexsCaves {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let content = content::require()?;
        content.require_block_material()?;
        content.require_neighbor_shape()?;
        interaction::require()?.require_extension(InteractionExtension::Redstone)?;
        magnet::require(content)?;
        let _ = CONTENT.set(content);
        let _ = PHYSICS.set(block_physics::require()?);
        let _ = LIGHT.set(block_light::require()?);
        let _ = ITEMS.set(items::require()?);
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
        interaction::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_redstone(
                registry,
                galena::activator_signal,
                galena::activator_connects,
            )
    }
}

fn place(placement: Placement<'_>) -> Option<u32> {
    if magnet::handles_state(placement.state) {
        magnet::place(placement)
    } else {
        galena::place(placement)
    }
}

moddedmc_api::export_mod!(AlexsCaves, id = "alexscaves");
