//! Quark 4.1-490 GrateBlock. Only living animals approaching from off the
//! grate see a raised edge. Items and orbs fall through the top plate.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos,
    abi::{CollisionBox, CollisionContext},
    content::{Content, NeighborShape, Placement, WorldExtension, placement},
    entities::{self, EntitiesExtension},
    fluid_world,
    mobs::{self, MobsExtension},
};

use crate::CONTENT;

pub(crate) const ID: &str = "quark:grate";
static STATES: OnceLock<[u32; 4]> = OnceLock::new();
static ENABLED: OnceLock<()> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    if crate::module_enabled("grate.json") {
        content.require_collision_envelope()?;
        content.require_extension(WorldExtension::FluidId)?;
        for ext in [
            EntitiesExtension::AnimalClass,
            EntitiesExtension::Movement,
            EntitiesExtension::MobGeometry,
        ] {
            entities::require()?.require_extension(ext)?;
        }
        mobs::require()?.require_extension(MobsExtension::TravelRelationships)?;
        fluid_world::require_tick_control()?;
        placement::require()?;
        let _ = ENABLED.set(());
    }
    Ok(())
}

fn states() -> Option<&'static [u32; 4]> {
    ENABLED.get()?;
    if STATES.get().is_none() {
        let content = CONTENT.get()?;
        let _ = STATES.set([
            content.state("quark:grate[lavalogged=false,waterlogged=false]")?,
            content.state("quark:grate[lavalogged=false,waterlogged=true]")?,
            content.state("quark:grate[lavalogged=true,waterlogged=false]")?,
            content.state("quark:grate[lavalogged=true,waterlogged=true]")?,
        ]);
    }
    STATES.get()
}

pub(crate) fn is_grate(state: u32) -> bool {
    states().is_some_and(|ids| ids.contains(&state))
}

pub(crate) fn place(context: &Placement<'_>) -> Option<u32> {
    let states = states()?;
    if context.state != states[0] {
        return None;
    }
    let fluid = context.world.fluid_id(context.position)?;
    Some(states[usize::from(fluid == "minecraft:water")])
}

pub(crate) fn neighbor_shape(update: &NeighborShape<'_>) -> Option<u32> {
    let ids = states()?;
    if update.state == ids[1] || update.state == ids[3] {
        fluid_world::require_tick_control()
            .ok()?
            .schedule_default_tick(update.world, update.position, "minecraft:water");
        return Some(ids[1]);
    }
    None
}

pub(crate) unsafe extern "C" fn collision(
    context: *const CollisionContext,
    out: *mut CollisionBox,
    capacity: usize,
) -> usize {
    // SAFETY: the host lends the context, world and actor for this callback.
    let Some((world, actor)) = (unsafe { context.as_ref().and_then(|c| c.world_and_entity()) })
    else {
        return usize::MAX;
    };
    let id = actor.registry_id();
    if matches!(id, "minecraft:item" | "minecraft:experience_orb") {
        return 0;
    }
    // Animal and WaterAnimal are separate Java base classes. The aquatic tag
    // also includes guardians, which must still walk on the ordinary plate.
    let water_animal = matches!(
        id,
        "minecraft:cod"
            | "minecraft:pufferfish"
            | "minecraft:salmon"
            | "minecraft:tropical_fish"
            | "minecraft:dolphin"
            | "minecraft:squid"
            | "minecraft:glow_squid"
            | "minecraft:tadpole"
            | "minecraft:nautilus"
            | "minecraft:zombie_nautilus"
    );
    if (!water_animal && actor.is_animal() != Some(true))
        || mobs::require()
            .ok()
            .and_then(|api| api.leash_holder(actor))
            .is_some()
    {
        return usize::MAX;
    }
    let (Some(view), Some(step)) = (actor.view(), actor.step_height()) else {
        return usize::MAX;
    };
    let under = Pos::from_coords(view.position).offset(0, -1, 0);
    if world.block_state(under).is_some_and(is_grate) || capacity == 0 || out.is_null() {
        return usize::MAX;
    }
    // The host validates boxes within one block of the cell in every direction.
    let raised = CollisionBox {
        min: [0., 15. / 16., 0.],
        max: [1., (17. / 16. + step).min(2.), 1.],
    };
    // SAFETY: the host supplied at least one writable box.
    unsafe { out.write(raised) };
    1
}
