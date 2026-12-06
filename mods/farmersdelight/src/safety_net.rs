use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{NEIGHBOR_CHANGED, ShapeBox},
    block_physics,
    content::{Block, Content, ContentEvent, Placement, State, World},
    fluid_world::{self, FluidWorld},
};

pub(super) const ID: &str = "farmersdelight:safety_net";
const STATES: [&str; 2] = ["waterlogged=false", "waterlogged=true"];
const WATER: &str = "minecraft:water";
const SHAPE: [ShapeBox; 1] = [ShapeBox {
    min: [0, 7, 0],
    max: [16, 9, 16],
}];
static FLUIDS: OnceLock<FluidWorld> = OnceLock::new();

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    let physics = block_physics::require()?;
    physics.require_landing_damage_multiplier()?;
    physics.require_landing_bounce()?;
    let _ = FLUIDS.set(fluid_world::require()?);
    Ok(())
}

pub(super) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let states = std::array::from_fn::<_, 2, _>(|wet| State {
        properties: STATES[wet],
        physical: [
            "minecraft:brown_carpet",
            "minecraft:oak_slab[type=top,waterlogged=true]",
        ][wet],
        model: "farmersdelight:block/safety_net",
        rotating_model: "",
        x: 0,
        y: 0,
        orientation: [0.0, 0.0, 0.0, 1.0],
        shape: &SHAPE,
    });
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Safety Net",
            entity: "",
            item_model: "farmersdelight:item/safety_net",
            states: &states,
        },
        Some(crate::place_block),
    )?;
    let physics = block_physics::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    physics.set(registry, ID, 0.2, 0.2, false, "minecraft:brown_carpet")?;
    physics.set_landing_damage_multiplier(registry, ID, 0.0)?;
    physics.set_landing_bounce(registry, ID, 0.6, 0.8)
}

fn ids() -> &'static [Option<u32>; 2] {
    static IDS: OnceLock<[Option<u32>; 2]> = OnceLock::new();
    IDS.get_or_init(|| {
        STATES.map(|properties| crate::CONTENT.get()?.state(&format!("{ID}[{properties}]")))
    })
}

pub(super) fn place(context: Placement<'_>) -> Option<u32> {
    let wet = FLUIDS
        .get()?
        .inspect(context.world, context.position)
        .is_some_and(|fluid| fluid.source && fluid.fluid.as_deref() == Some(WATER));
    ids()[usize::from(wet)]
}

pub(super) fn tick(world: World<'_>, events: &[ContentEvent]) {
    let Some((fluids, wet)) = FLUIDS.get().zip(ids()[1]) else {
        return;
    };
    for event in events {
        if event.state == wet && event.reason == NEIGHBOR_CHANGED {
            fluids.schedule_default_tick(world, event.position, WATER);
        }
    }
}
