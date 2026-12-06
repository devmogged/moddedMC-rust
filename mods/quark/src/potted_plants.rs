//! MorePottedPlantsModule's vanilla plant variants.

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::CollisionBox,
    block_light,
    content::{Block, Content, State},
};

use crate::{IDENTITY, module_enabled};

struct Plant {
    path: &'static str,
    label: &'static str,
    item: &'static str,
    light: u8,
    tint: Option<u8>,
}

impl Plant {
    const fn new(path: &'static str, label: &'static str, item: &'static str) -> Self {
        Self {
            path,
            label,
            item,
            light: 0,
            tint: None,
        }
    }
}

const PLANTS: [Plant; 25] = [
    Plant::new("beetroot", "Potted Beetroots", "beetroot_seeds"),
    Plant::new("berries", "Potted Sweet Berry Bush", "sweet_berries"),
    Plant::new("carrot", "Potted Carrots", "carrot"),
    Plant::new("chorus", "Potted Chorus Tree", "chorus_flower"),
    Plant::new("cocoa_bean", "Potted Cocoa", "cocoa_beans"),
    Plant {
        tint: Some(1),
        ..Plant::new("short_grass", "Potted Grass", "short_grass")
    },
    Plant::new("peony", "Potted Peony", "peony"),
    Plant {
        tint: Some(1),
        ..Plant::new("large_fern", "Potted Large Fern", "large_fern")
    },
    Plant::new("lilac", "Potted Lilac", "lilac"),
    Plant::new("melon", "Potted Melon", "melon_seeds"),
    Plant::new("nether_sprouts", "Potted Nether Sprouts", "nether_sprouts"),
    Plant::new("nether_wart", "Potted Nether Wart", "nether_wart"),
    Plant::new("potato", "Potted Potatoes", "potato"),
    Plant::new("pumpkin", "Potted Pumpkin", "pumpkin_seeds"),
    Plant::new("rose", "Potted Rose", "rose_bush"),
    Plant {
        light: 3,
        ..Plant::new("sea_pickle", "Potted Sea Pickle", "sea_pickle")
    },
    Plant {
        tint: Some(1),
        ..Plant::new("sugar_cane", "Potted Sugar Cane", "sugar_cane")
    },
    Plant::new("sunflower", "Potted Sunflower", "sunflower"),
    Plant {
        tint: Some(1),
        ..Plant::new("tall_grass", "Potted Tall Grass", "tall_grass")
    },
    Plant::new("twisting_vines", "Potted Twisting Vines", "twisting_vines"),
    Plant {
        tint: Some(2),
        ..Plant::new("vine", "Potted Vines", "vine")
    },
    Plant::new("weeping_vines", "Potted Weeping Vines", "weeping_vines"),
    Plant::new("wheat", "Potted Wheat", "wheat_seeds"),
    Plant {
        light: 14,
        ..Plant::new("cave_vines", "Potted Cave Vines", "glow_berries")
    },
    Plant::new("pitcher_plant", "Potted Pitcher Plant", "pitcher_plant"),
];

// The 6 x 6 flower pot has the same collision and outline.
const SHAPE: [CollisionBox; 1] = [CollisionBox {
    min: [5.0 / 16.0, 0.0, 5.0 / 16.0],
    max: [11.0 / 16.0, 6.0 / 16.0, 11.0 / 16.0],
}];

static ENABLED: OnceLock<bool> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    if *ENABLED.get_or_init(|| module_enabled("more-potted-plants.json")) {
        content.require_potted_plant()?;
        content.require_state_shapes()?;
        content.require_model_tint()?;
        block_light::require()?;
    }
    Ok(())
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    if ENABLED.get() != Some(&true) {
        return Ok(());
    }
    let light = block_light::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for plant in &PLANTS {
        let id = format!("quark:potted_{}", plant.path);
        register_pot(
            content,
            registry,
            plant.path,
            plant.label,
            &format!("minecraft:{}", plant.item),
        )?;
        if plant.light != 0 {
            light.set_emission(registry, &id, plant.light)?;
        }
        if let Some(tint) = plant.tint {
            content.set_model_tint(registry, &id, 0, tint, 0, 0)?;
        }
    }
    Ok(())
}

pub(crate) fn register_pot(
    content: Content,
    registry: &mut Registry<'_>,
    path: &str,
    display_name: &str,
    plant: &str,
) -> Result<(), RegistrationError> {
    let id = format!("quark:potted_{path}");
    content.add_block(
        registry,
        &Block {
            id: &id,
            display_name,
            entity: "",
            item_model: "",
            states: &[State {
                properties: "",
                physical: "minecraft:potted_poppy",
                model: &format!("quark:block/potted_{path}"),
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: IDENTITY,
                shape: &[],
            }],
        },
        None,
    )?;
    content.set_potted_plant(registry, &id, plant)?;
    content.set_state_shapes(registry, &id, &SHAPE, &SHAPE, None)
}
