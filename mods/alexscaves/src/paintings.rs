use moddedmc_api::{
    RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{Content, Placement},
    items,
};

use crate::galena::{Material, facing_away_from_view, register_block, whole_block};

const STONE: &str = "minecraft:stone";
const MATERIAL: Material = Material {
    template: "minecraft:cake",
    hardness: 1.2,
    blast_resistance: 4.5,
    map_color: Some("terracotta_yellow"),
    sound_from: "minecraft:dripstone_block",
    tool_required: true,
};

const PAINTINGS: &[(&str, &str)] = &[
    ("ambersol", "\"Ambersol\""),
    ("dark", "\"Darkness\""),
    ("footprint", "\"Footprint\""),
    ("footprints", "\"Footprints\""),
    ("tree_stars", "\"Tree Stars\""),
    ("pewen", "\"Pewen\""),
    ("trilocaris", "\"Trilocaris\""),
    ("grottoceratops", "\"Grottoceratops\""),
    ("grottoceratops_friend", "\"Befriended Grottoceratops\""),
    ("dino_nuggets", "\"Dino Nuggets\""),
    ("vallumraptor_chest", "\"Vallumraptor and Chest\""),
    ("vallumraptor_friend", "\"Befriended Vallumraptor\""),
    ("relicheirus", "\"Relicheirus\""),
    ("relicheirus_slash", "\"Relicheirus and Tree\""),
    ("enderman", "\"Enderman\""),
    ("portal", "\"Portal\""),
    ("subterranodon", "\"Subterranodon\""),
    ("subterranodon_ride", "\"Subterranodon Ride\""),
    ("tremorsaurus", "\"Tremorsaurus\""),
    ("tremorsaurus_friend", "\"Befriended Tremorsaurus\""),
    ("mystery_1", "\"Mystery I\""),
    ("mystery_2", "\"Mystery II\""),
    ("mystery_3", "\"Mystery III\""),
    ("mystery_4", "\"Mystery IV\""),
    ("mystery_5", "\"Mystery V\""),
    ("mystery_6", "\"Mystery VI\""),
    ("mystery_7", "\"Mystery VII\""),
    ("mystery_8", "\"Mystery VIII\""),
    ("mystery_9", "\"Mystery IX\""),
];

const FACES: [(&str, i16, i16); 6] = [
    ("south", 0, 180),
    ("down", 90, 0),
    ("up", 270, 0),
    ("north", 0, 0),
    ("west", 0, 270),
    ("east", 0, 90),
];

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let defaults =
        items::require_block_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for &(design, lore) in PAINTINGS {
        let path = format!("cave_painting_{design}");
        let id = format!("alexscaves:{path}");
        let variants = FACES.map(|(face, x, y)| {
            let mut variant = whole_block(&path, STONE).with_properties(format!("facing={face}"));
            variant.x = x;
            variant.y = y;
            variant
        });
        register_block(
            content,
            physics,
            registry,
            (&path, "Cave Painting"),
            &variants,
            Some(crate::place),
            MATERIAL,
        )?;
        content.set_block_entityless(registry, &id)?;
        let lore = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:paper",
            "count": 1i32,
            "components": {
                "minecraft:lore": [{
                    "translate": format!("block.alexscaves.{path}.desc"),
                    "fallback": lore,
                    "color": "gray",
                    "italic": 0i8,
                }],
            },
        }))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.set(registry, &id, &lore)?;
    }
    Ok(())
}

pub(crate) fn place(placement: &Placement<'_>) -> Option<u32> {
    let content = *crate::CONTENT.get()?;
    let state = content.describe_state(placement.state)?;
    let (id, _) = state.split_once('[')?;
    if !id.starts_with("alexscaves:cave_painting_") {
        return None;
    }
    let face = facing_away_from_view(placement.yaw, placement.pitch);
    content.state(&format!("{id}[facing={face}]"))
}
