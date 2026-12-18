use std::sync::OnceLock;

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{CollisionBox, UNLOADED_STATE},
    block_physics::{BlockPhysics, PistonReaction, StatePredicates},
    content::{Content, NeighborShape, World},
    items, tags,
};

use crate::{
    CONTENT,
    galena::{Material, register_passive_block, whole_block},
};

enum Ground {
    Sturdy,
    GrassOrMoss,
    Sapling,
    CaveSapling,
}

impl Ground {
    fn has_stage(&self) -> bool {
        matches!(self, Self::Sapling | Self::CaveSapling)
    }
}

struct Plant {
    path: &'static str,
    label: &'static str,
    physical: &'static str,
    map_color: &'static str,
    sound: &'static str,
    shape: [u8; 3],
    ground: Ground,
}

const PLANTS: [Plant; 6] = [
    Plant {
        path: "licoroot_sprout",
        label: "Licoroot Sprout",
        physical: "minecraft:oak_sapling",
        map_color: "color_black",
        sound: "minecraft:grass_block",
        shape: [2, 12, 14],
        ground: Ground::CaveSapling,
    },
    Plant {
        path: "pewen_pines",
        label: "Pewen Pines",
        physical: "minecraft:short_grass",
        map_color: "color_green",
        sound: "minecraft:hanging_roots",
        shape: [2, 13, 14],
        ground: Ground::Sturdy,
    },
    Plant {
        path: "fiddlehead",
        label: "Fiddlehead",
        physical: "minecraft:dandelion",
        map_color: "grass",
        sound: "minecraft:grass_block",
        shape: [6, 8, 10],
        ground: Ground::GrassOrMoss,
    },
    Plant {
        path: "pewen_sapling",
        label: "Pewen Sapling",
        physical: "minecraft:oak_sapling",
        map_color: "grass",
        sound: "minecraft:grass_block",
        shape: [2, 12, 14],
        ground: Ground::Sapling,
    },
    Plant {
        path: "ancient_sapling",
        label: "Ancient Sapling",
        physical: "minecraft:oak_sapling",
        map_color: "grass",
        sound: "minecraft:grass_block",
        shape: [2, 12, 14],
        ground: Ground::Sapling,
    },
    Plant {
        path: "thornwood_sapling",
        label: "Thornwood Sapling",
        physical: "minecraft:oak_sapling",
        map_color: "grass",
        sound: "minecraft:grass_block",
        shape: [2, 12, 14],
        ground: Ground::CaveSapling,
    },
];

static STATES: OnceLock<[[Option<u32>; 2]; PLANTS.len()]> = OnceLock::new();

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for plant in &PLANTS {
        let id = format!("alexscaves:{}", plant.path);
        let variants = if plant.ground.has_stage() {
            Vec::from([0, 1].map(|stage| {
                let properties = format!("stage={stage}");
                // CaveSaplingBlock uses a full upper face. An oak carrier would also
                // run vanilla sapling soil checks during placement and neighbor updates.
                let carrier = if matches!(plant.ground, Ground::CaveSapling) {
                    "minecraft:dead_bush".to_owned()
                } else {
                    format!("{}[{properties}]", plant.physical)
                };
                whole_block(plant.path, &carrier).with_properties(properties)
            }))
        } else {
            vec![whole_block(plant.path, plant.physical)]
        };
        register_passive_block(
            content,
            physics,
            registry,
            (plant.path, plant.label),
            &variants,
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
        let [low, height, high] = plant.shape.map(|pixel| f64::from(pixel) / 16.0);
        let shape = CollisionBox {
            min: [low, 0.0, low],
            max: [high, height, high],
        };
        for variant in &variants {
            let selector = if variant.properties.is_empty() {
                id.clone()
            } else {
                format!("{id}[{}]", variant.properties)
            };
            content.set_state_shapes(registry, &selector, &[], &[shape], None)?;
            physics.set_state_predicates(
                registry,
                &selector,
                StatePredicates {
                    piston: Some(PistonReaction::Normal),
                    ..StatePredicates::default()
                },
            )?;
        }

        if plant.path == "licoroot_sprout" {
            let defaults = items::require_block_defaults()
                .map_err(|_| RegistrationError::InvalidDefinition)?;
            let effect = crate::static_materials::consume_effect("minecraft:nausea", 200, 0.1);
            defaults.set(
                registry,
                &id,
                &crate::catalog::Food(1, 0.1).defaults_with_effects(vec![effect])?,
            )?;
        } else {
            register_pot(content, physics, registry, plant.path, plant.label)?;
        }
    }
    Ok(())
}

pub(crate) fn register_pot(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
    path: &str,
    label: &str,
) -> Result<(), RegistrationError> {
    const TEMPLATE: &str = "minecraft:potted_poppy";
    let potted = format!("potted_{path}");
    let pot = format!("alexscaves:{potted}");
    register_passive_block(
        content,
        physics,
        registry,
        (&potted, &format!("Potted {label}")),
        &[whole_block(&potted, TEMPLATE)],
        None,
        Material {
            template: TEMPLATE,
            hardness: 0.0,
            blast_resistance: 0.0,
            map_color: None,
            sound_from: TEMPLATE,
            tool_required: false,
        },
    )?;
    content.set_potted_plant(registry, &pot, &format!("alexscaves:{path}"))?;
    physics.set_state_predicates(
        registry,
        &pot,
        StatePredicates {
            piston: Some(PistonReaction::Destroy),
            ..StatePredicates::default()
        },
    )
}

pub(crate) fn bush_soil(id: &str) -> bool {
    id == "minecraft:farmland"
        || tags::require().is_ok_and(|tags| tags.contains("block", "minecraft:dirt", id))
}

pub(crate) fn survives(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    let content = *CONTENT.get()?;
    let states = STATES.get_or_init(|| {
        PLANTS.each_ref().map(|plant| {
            let id = format!("alexscaves:{}", plant.path);
            if plant.ground.has_stage() {
                [0, 1].map(|stage| content.state(&format!("{id}[stage={stage}]")))
            } else {
                [content.state(&id), None]
            }
        })
    });
    let ground = &PLANTS[states.iter().position(|pair| pair.contains(&Some(state)))?].ground;
    let below = Pos {
        y: pos.y - 1,
        ..pos
    };
    if matches!(ground, Ground::Sturdy | Ground::CaveSapling) {
        return Some(world.face_sturdy(below, 1));
    }
    let mut backing = [UNLOADED_STATE];
    world.read(&[below], &mut backing);
    Some(content.describe_state(backing[0]).is_some_and(|state| {
        let id = state.split('[').next().unwrap_or(&state);
        match ground {
            Ground::GrassOrMoss => matches!(id, "minecraft:grass_block" | "minecraft:moss_block"),
            Ground::Sapling => bush_soil(id),
            Ground::Sturdy | Ground::CaveSapling => false,
        }
    }))
}

pub(crate) fn update_shape(update: &NeighborShape<'_>) -> Option<u32> {
    if update.direction == 0 && survives(update.world, update.position, update.state) == Some(false)
    {
        CONTENT.get()?.state("minecraft:air")
    } else {
        None
    }
}
