use moddedmc_api::{
    RegistrationError, Registry,
    content::{Block, BlockMaterial, Content, State},
};

// ModBlocks registration path, display name, shape carrier and release map color.
const BLOCKS: &[(&str, &str, &str, &str)] = &[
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
    BLOCKS.iter().map(|&(name, display, _, _)| (name, display))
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
            format!("saintsdragons:block/{name}")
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
                map_color: Some(color),
            },
        )?;
    }
    Ok(())
}
