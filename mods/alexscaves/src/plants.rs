use std::sync::OnceLock;

use moddedmc_api::{
    RegistrationError, Registry,
    abi::{CollisionBox, Pos},
    block_physics::{BlockPhysics, PistonReaction, StatePredicates},
    content::{Content, NeighborShape, World, placement},
    items,
};

use crate::galena::{Material, register_block, whole_block};

struct Plant {
    path: &'static str,
    name: &'static str,
    physical: &'static str,
    map_color: &'static str,
    sound: &'static str,
    outline: CollisionBox,
    edible: bool,
}

const LOW: CollisionBox = CollisionBox {
    min: [2.0 / 16.0, 0.0, 2.0 / 16.0],
    max: [14.0 / 16.0, 3.0 / 16.0, 14.0 / 16.0],
};
const TALL: CollisionBox = CollisionBox {
    min: [3.0 / 16.0, 0.0, 3.0 / 16.0],
    max: [13.0 / 16.0, 7.0 / 16.0, 13.0 / 16.0],
};
const ANEMONE_SHAPE: CollisionBox = CollisionBox {
    min: [1.0 / 16.0, 0.0, 1.0 / 16.0],
    max: [15.0 / 16.0, 0.75, 15.0 / 16.0],
};
const ANEMONES: [(&str, &str); 3] = [
    ("dusk_anemone", "Dusk Anemone"),
    ("twilight_anemone", "Twilight Anemone"),
    ("midnight_anemone", "Midnight Anemone"),
];

const PLANTS: [Plant; 3] = [
    Plant {
        path: "underweed",
        name: "Underweed",
        physical: "minecraft:short_grass",
        map_color: "color_brown",
        sound: "minecraft:grass_block",
        outline: LOW,
        edible: false,
    },
    Plant {
        path: "sweet_puff",
        name: "Sweet Puff",
        physical: "minecraft:short_grass",
        map_color: "color_pink",
        sound: "minecraft:grass_block",
        outline: TALL,
        edible: true,
    },
    Plant {
        path: "lollipop_bunch",
        name: "Lollipop Bunch",
        physical: "minecraft:dandelion",
        map_color: "color_orange",
        sound: "minecraft:stone",
        outline: TALL,
        edible: true,
    },
];

static PLANT_STATES: OnceLock<[Option<u32>; PLANTS.len()]> = OnceLock::new();
static ANEMONE_STATES: OnceLock<[Option<u32>; ANEMONES.len()]> = OnceLock::new();

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let defaults =
        items::require_block_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    let snack = crate::catalog::Food(1, 0.1).defaults()?;
    for plant in PLANTS {
        let id = format!("alexscaves:{}", plant.path);
        register_block(
            content,
            physics,
            registry,
            (plant.path, plant.name),
            &[whole_block(plant.path, plant.physical)],
            None,
            Material {
                template: plant.physical,
                hardness: 0.0,
                blast_resistance: 0.0,
                map_color: Some(plant.map_color),
                sound_from: plant.sound,
                tool_required: false,
            },
        )?;
        content.set_block_entityless(registry, &id)?;
        content.set_state_shapes(registry, &id, &[], &[plant.outline], None)?;
        physics.set_state_predicates(
            registry,
            &id,
            StatePredicates {
                piston: Some(PistonReaction::Normal),
                ..StatePredicates::default()
            },
        )?;
        if plant.edible {
            defaults.set(registry, &id, &snack)?;
        }
    }
    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (path, name) in ANEMONES {
        let id = format!("alexscaves:{path}");
        register_block(
            content,
            physics,
            registry,
            (path, name),
            &[whole_block(path, "minecraft:tube_coral[waterlogged=true]")],
            None,
            Material {
                template: "minecraft:tube_coral",
                hardness: 0.0,
                blast_resistance: 0.0,
                map_color: Some("snow"),
                sound_from: "minecraft:seagrass",
                tool_required: false,
            },
        )?;
        content.set_block_entityless(registry, &id)?;
        content.set_state_shapes(registry, &id, &[ANEMONE_SHAPE], &[ANEMONE_SHAPE], None)?;
        placement.set(registry, &id, crate::native_place, crate::can_replace, true)?;
    }
    Ok(())
}

fn anemone_supported(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    let content = *crate::CONTENT.get()?;
    let ids = ANEMONE_STATES
        .get_or_init(|| ANEMONES.map(|(path, _)| content.state(&format!("alexscaves:{path}"))));
    if !ids.contains(&Some(state)) {
        return None;
    }
    let below = Pos {
        y: pos.y - 1,
        ..pos
    };
    let mut support = [moddedmc_api::abi::UNLOADED_STATE];
    world.read(&[below], &mut support);
    Some(
        support[0] == state
            || (world.face_sturdy(below, 1)
                && content.state("minecraft:magma_block") != Some(support[0])),
    )
}

pub(crate) fn select(context: &placement::Context<'_>) -> Option<u32> {
    let supported = anemone_supported(
        context.world,
        context.hit.position,
        context.hit.default_state,
    )?;
    (supported && context.hit.water_source).then_some(context.hit.default_state)
}

pub(crate) fn survives(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    let content = *crate::CONTENT.get()?;
    let ids = PLANT_STATES
        .get_or_init(|| PLANTS.map(|plant| content.state(&format!("alexscaves:{}", plant.path))));
    if !ids.contains(&Some(state)) {
        return None;
    }
    let below = Pos {
        y: pos.y - 1,
        ..pos
    };
    Some(world.face_sturdy(below, 1))
}

pub(crate) fn update_shape(query: &NeighborShape<'_>) -> Option<u32> {
    if query.direction != 0 {
        return None;
    }
    let content = *crate::CONTENT.get()?;
    if anemone_supported(query.world, query.position, query.state) == Some(false) {
        return content.state("minecraft:water[level=0]");
    }
    if survives(query.world, query.position, query.state) == Some(false) {
        return content.state("minecraft:air");
    }
    None
}
