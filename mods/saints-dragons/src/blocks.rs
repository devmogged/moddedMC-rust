use moddedmc_api::{
    RegistrationError, Registry,
    content::{Block, BlockMaterial, Content, State},
};

const BLOCKS: &[(&str, &str, &str)] = &[
    (
        "dragonheart_alloy_block",
        "Dragonheart Alloy Block",
        "netherite_block",
    ),
    ("dragonheart_block", "Dragonheart Block", "netherite_block"),
    (
        "deepslate_worldroot_ore",
        "Deepslate Worldroot Ore",
        "deepslate_diamond_ore",
    ),
    ("dragonheart_ore", "Dragonheart Ore", "end_stone"),
    ("worldroot_block", "Worldroot Block", "iron_block"),
    (
        "raw_worldroot_block",
        "Raw Worldroot Block",
        "raw_iron_block",
    ),
    (
        "draconian_pellucida",
        "Draconian Pellucida",
        "purple_stained_glass",
    ),
    (
        "ignivorus_incubator_block",
        "Ignivorus Incubator",
        "raw_iron_block",
    ),
];

pub fn names() -> impl Iterator<Item = (&'static str, &'static str)> {
    BLOCKS.iter().map(|&(name, display, _)| (name, display))
}

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for &(name, display_name, carrier) in BLOCKS {
        let physical = format!("minecraft:{carrier}");
        let model = if cfg!(feature = "original-assets") {
            format!("saintsdragons:block/{name}")
        } else {
            format!("minecraft:block/{carrier}")
        };
        let id = format!("saintsdragons:{name}");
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
        if name == "draconian_pellucida" {
            // ModBlocks.DRACONIAN_PELLUCIDA: instant mining and slime sounds.
            // Keep the glass physical shape; the release exempts only swarm entities.
            content.set_block_material(
                registry,
                "saintsdragons:draconian_pellucida",
                &BlockMaterial {
                    template: "minecraft:slime_block",
                    hardness: Some(0.0),
                    map_color: Some("color_purple"),
                },
            )?;
        } else if name == "ignivorus_incubator_block" {
            content.set_block_material(
                registry,
                "saintsdragons:ignivorus_incubator_block",
                &BlockMaterial {
                    template: "minecraft:raw_iron_block",
                    hardness: None,
                    map_color: Some("color_red"),
                },
            )?;
        }
    }
    Ok(())
}
