use moddedmc_api::{
    RegistrationError, Registry, block_physics,
    content::{Block, BlockMaterial, Content, ShapeBox, State},
};

// ModBlocks registration path, display name, shape carrier and release map color.
const BLOCKS: &[(&str, &str, &str, &str)] = &[
    (
        "raevyx_scale_block",
        "Raevyx Scale Block",
        "iron_block",
        "metal",
    ),
    (
        "cindervane_scale_block",
        "Cindervane Scale Block",
        "iron_block",
        "metal",
    ),
    (
        "stegonaut_scale_block",
        "Stegonaut Scale Block",
        "iron_block",
        "metal",
    ),
    (
        "varasuchus_scale_block",
        "Varasuchus Scale Block",
        "iron_block",
        "metal",
    ),
    (
        "ignivorus_scale_block",
        "Ignivorus Scale Block",
        "iron_block",
        "metal",
    ),
    (
        "volitans_scale_block",
        "Volitans Scale Block",
        "iron_block",
        "metal",
    ),
    (
        "hakuguma_scale_block",
        "Hakuguma Scale Block",
        "iron_block",
        "metal",
    ),
    (
        "atroxiia_scale_block",
        "Atroxiia Scale Block",
        "iron_block",
        "metal",
    ),
    (
        "dragonheart_alloy_block",
        "Dragonheart Alloy Block",
        "netherite_block",
        "color_red",
    ),
    (
        "dragonheart_block",
        "Dragonheart Block",
        "netherite_block",
        "color_red",
    ),
    (
        "deepslate_worldroot_ore",
        "Deepslate Worldroot Ore",
        "deepslate_diamond_ore",
        "color_light_blue",
    ),
    (
        "dragonheart_ore",
        "Dragonheart Ore",
        "end_stone",
        "color_yellow",
    ),
    (
        "worldroot_block",
        "Worldroot Block",
        "iron_block",
        "color_brown",
    ),
    (
        "raw_worldroot_block",
        "Raw Worldroot Block",
        "raw_iron_block",
        "color_brown",
    ),
    (
        "draconian_pellucida",
        "Draconian Pellucida",
        "purple_stained_glass",
        "color_purple",
    ),
    (
        "ignivorus_incubator_block",
        "Ignivorus Incubator",
        "raw_iron_block",
        "color_red",
    ),
];

pub fn names() -> impl Iterator<Item = (&'static str, &'static str)> {
    BLOCKS
        .iter()
        .map(|&(name, display, _, _)| (name, display))
        .chain([("dragon_feeding_bowl", "Dragon Feeding Bowl")])
}

/// Set only the map colors of the exact staged, property-bearing states.
pub(crate) fn register_state_map_colors(
    id: &str,
    states: &[State<'_>],
    color: &str,
    mut set: impl FnMut(&str, &str) -> Result<(), RegistrationError>,
) -> Result<(), RegistrationError> {
    for state in states {
        set(&format!("{id}[{}]", state.properties), color)?;
    }
    Ok(())
}

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for &(name, display_name, carrier, color) in BLOCKS {
        let id = format!("saintsdragons:{name}");
        let physical = format!("minecraft:{carrier}");
        let model = if cfg!(feature = "original-assets") {
            if let Some(species) = name.strip_suffix("_scale_block") {
                format!("saintsdragons:block/{species}/{name}")
            } else {
                format!("saintsdragons:block/{name}")
            }
        } else {
            format!("minecraft:block/{carrier}")
        };
        content.add_block(
            registry,
            &Block {
                id: &id,
                display_name,
                entity: "",
                item_model: &model,
                states: &[State {
                    properties: "",
                    physical: &physical,
                    model: &model,
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    shape: &[],
                }],
            },
            None,
        )?;
        content.skip_tick_events(registry, &id)?;
        let (template, hardness) = match name {
            // Both retain netherite's 1200 blast resistance, not its 50 hardness.
            "dragonheart_alloy_block" | "dragonheart_block" => (physical.as_str(), Some(12.0)),
            // Slime mining and sound settings on a glass carrier.
            "draconian_pellucida" => ("minecraft:slime_block", Some(0.0)),
            _ => (physical.as_str(), None),
        };
        content.set_block_material(
            registry,
            &id,
            &BlockMaterial {
                template,
                hardness,
                map_color: (!name.ends_with("_scale_block")).then_some(color),
            },
        )?;
    }
    register_feeding_bowl(content, registry)
}

fn register_feeding_bowl(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    use crate::feeding_bowl::{CAPACITY, ID};
    const TRAY: &[ShapeBox] = &[ShapeBox {
        min: [-8, 0, -8],
        max: [24, 10, 24],
    }];
    let original = cfg!(feature = "original-assets");
    // DragonFeedingBowlBlock has one model and stores 0..=24 meals in the state.
    let properties: [String; CAPACITY + 1] = std::array::from_fn(|meals| format!("meals={meals}"));
    let states = properties.each_ref().map(|properties| State {
        properties,
        physical: "minecraft:oak_slab",
        model: if original {
            "saintsdragons:block/dragon_feeding_bowl"
        } else {
            "minecraft:block/oak_slab"
        },
        rotating_model: "",
        x: 0,
        y: 0,
        orientation: [0.0, 0.0, 0.0, 1.0],
        shape: TRAY,
    });
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Dragon Feeding Bowl",
            entity: "",
            item_model: if original {
                "saintsdragons:item/dragon_feeding_bowl"
            } else {
                "minecraft:item/bowl"
            },
            states: &states,
        },
        None,
    )?;
    content.on_replaced(registry, crate::feeding_bowl::replaced)?;
    block_physics::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set(registry, ID, 1.0, 1.0, false, "minecraft:oak_planks")?;
    register_state_map_colors(ID, &states, "color_brown", |selector, color| {
        content.set_state_map_color(registry, selector, color)
    })
}
