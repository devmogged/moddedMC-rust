//! Zinc ore and storage blocks from Create's AllBlocks and AllItems.

use moddedmc_api::{
    RegistrationError, Registry,
    content::{Block, Content, State},
    items::Item,
};

use crate::ITEMS;

// Released source AllBlocks selects these map colors separately from the physical donors.
const BLOCKS: [(&str, &str, &str, &str); 4] = [
    ("zinc_ore", "Zinc Ore", "minecraft:gold_ore", "metal"),
    (
        "deepslate_zinc_ore",
        "Deepslate Zinc Ore",
        "minecraft:deepslate_gold_ore",
        "stone",
    ),
    (
        "raw_zinc_block",
        "Block of Raw Zinc",
        "minecraft:raw_gold_block",
        "glow_lichen",
    ),
    (
        "zinc_block",
        "Block of Zinc",
        "minecraft:iron_block",
        "glow_lichen",
    ),
];

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for (path, name, physical, map_color) in BLOCKS {
        let id = format!("create:{path}");
        content.add_block(
            registry,
            &Block {
                id: &id,
                display_name: name,
                entity: "",
                item_model: "",
                states: &[State {
                    properties: "",
                    physical,
                    model: &format!("create:block/{path}"),
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    shape: &[],
                }],
            },
            None,
        )?;
        content.set_state_map_color(registry, &id, map_color)?;
        content.skip_tick_events(registry, &id)?;
    }
    ITEMS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .add_item(
            registry,
            &Item {
                id: "create:raw_zinc",
                display_name: "Raw Zinc",
                carrier: "minecraft:raw_gold",
                model: "create:item/raw_zinc",
            },
        )
}

#[cfg(test)]
mod tests {
    use super::BLOCKS;

    #[test]
    fn released_zinc_map_colors_preserve_the_exact_four_physical_donors() {
        assert_eq!(
            BLOCKS.map(|(path, _, physical, color)| (path, physical, color)),
            [
                ("zinc_ore", "minecraft:gold_ore", "metal"),
                (
                    "deepslate_zinc_ore",
                    "minecraft:deepslate_gold_ore",
                    "stone"
                ),
                ("raw_zinc_block", "minecraft:raw_gold_block", "glow_lichen"),
                ("zinc_block", "minecraft:iron_block", "glow_lichen"),
            ]
        );
    }
}
