//! ChuteBlock's redstone gate and ChuteBlockEntity's sided, insert-only intake.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{CollisionBox, UNLOADED_STATE},
    block_fire,
    block_physics::BlockPhysics,
    block_ticks::{self, ScheduledBlock},
    content::{Block, BlockMaterial, Content, State, World, WorldExtension},
    item_input::{self, Offer},
    resources,
    stacks::{self, ItemStacks},
};

use crate::{CONTENT, IDENTITY, module_enabled};

const ID: &str = "quark:chute";
const ENABLED: &str = "quark:chute[enabled=true]";
const DISABLED: &str = "quark:chute[enabled=false]";
const SHAPE: [CollisionBox; 3] = [
    CollisionBox {
        min: [0.0, 10.0 / 16.0, 0.0],
        max: [1.0, 1.0, 1.0],
    },
    CollisionBox {
        min: [4.0 / 16.0, 4.0 / 16.0, 4.0 / 16.0],
        max: [12.0 / 16.0, 10.0 / 16.0, 12.0 / 16.0],
    },
    CollisionBox {
        min: [6.0 / 16.0, 0.0, 6.0 / 16.0],
        max: [10.0 / 16.0, 4.0 / 16.0, 10.0 / 16.0],
    },
];
const CLEARANCE: CollisionBox = CollisionBox {
    min: [0.25, 0.5, 0.25],
    max: [0.75, 1.0, 0.75],
};

static STACKS: OnceLock<ItemStacks> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    if module_enabled("chute.json") {
        content.require_extension(WorldExtension::NeighborSignal)?;
        content.require_extension(WorldExtension::CollisionShape)?;
        content.require_extension(WorldExtension::CompareState)?;
        block_ticks::require()?.require_neighbor()?;
        item_input::require()?;
        block_fire::require()?;
        let _ = STACKS.set(stacks::require()?);
    }
    Ok(())
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    if STACKS.get().is_none() {
        return resources::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .disable_pack_item(reg, ID);
    }
    let states = ["enabled=true", "enabled=false"].map(|properties| State {
        properties,
        physical: "minecraft:hopper",
        model: "quark:block/chute",
        rotating_model: "",
        x: 0,
        y: 0,
        orientation: IDENTITY,
        shape: &[],
    });
    content.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Chute",
            entity: "",
            item_model: "quark:item/chute",
            states: &states,
        },
        None,
    )?;
    content.set_block_entityless(reg, ID)?;
    content.set_block_material(
        reg,
        ID,
        &BlockMaterial {
            template: "minecraft:oak_planks",
            hardness: None,
            map_color: Some("wood"),
        },
    )?;
    physics.set(reg, ID, 2.5, 2.5, false, "minecraft:oak_planks")?;
    block_fire::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set(reg, ID, 5, 20, true, false)?;
    for selector in [ENABLED, DISABLED] {
        content.set_state_shapes(reg, selector, &SHAPE, &SHAPE, None)?;
    }
    block_ticks::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register::<Chute>(reg, ID)?;
    item_input::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register(reg, &[ID], receive)
}

struct Chute;

impl ScheduledBlock for Chute {
    const PLACED: Option<fn(World<'_>, Pos, u32)> = Some(Self::tick);
    const NEIGHBOR_CHANGED: Option<fn(World<'_>, Pos, u32)> = Some(Self::tick);

    fn tick(world: World<'_>, pos: Pos, state: u32) {
        let selector = if world.has_neighbor_signal(pos) {
            DISABLED
        } else {
            ENABLED
        };
        if let Some(next) = CONTENT.get().and_then(|content| content.state(selector))
            && state != next
        {
            world.compare_state(pos, state, next);
        }
    }
}

fn receive(offer: Offer<'_>) -> u32 {
    let (Some(content), Some(stacks)) = (CONTENT.get(), STACKS.get()) else {
        return 0;
    };
    if offer.face == 0
        || content.state(ENABLED) != Some(offer.state)
        || offer.world.has_neighbor_signal(offer.position)
        || !can_drop(offer.world, offer.position, *content)
    {
        return 0;
    }
    if offer.simulate {
        return 1;
    }
    let Pos { x, y, z } = offer.position;
    u32::from(
        stacks
            .spawn(
                offer.world,
                [f64::from(x) + 0.5, f64::from(y) - 0.5, f64::from(z) + 0.5],
                [0.0; 3],
                offer.stack,
            )
            .is_some(),
    )
}

fn can_drop(world: World<'_>, pos: Pos, content: Content) -> bool {
    let below = Pos {
        y: pos.y - 1,
        ..pos
    };
    let mut state = [UNLOADED_STATE];
    if !world.read(&[below], &mut state) {
        return false;
    }
    if content
        .describe_state(state[0])
        .is_some_and(|desc| desc.split('[').next() == Some("quark:grate"))
    {
        return true;
    }
    world.collision_shape(below).is_some_and(|shape| {
        shape.iter().all(|part| {
            part.max[1] <= 1.0
                && (0..3).any(|axis| {
                    part.max[axis] <= CLEARANCE.min[axis] || part.min[axis] >= CLEARANCE.max[axis]
                })
        })
    })
}
