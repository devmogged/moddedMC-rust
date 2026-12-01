//! Decorative materials with source-derived physical properties and loot.
use moddedmc_api::{
    RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{Block, Content, Placement, State},
};

// These are RotatedPillarBlock constructors in the released ModBlocks bytecode,
// even when the original blockstate model is axis-independent.
const PILLARS: &[(&str, &str, &str, f32, bool)] = &[
    (
        "polished_diorite_pillar",
        "Polished Diorite Pillar",
        "minecraft:polished_diorite",
        1.0,
        true,
    ),
    (
        "chiseled_diorite",
        "Chiseled Diorite",
        "minecraft:polished_diorite",
        1.0,
        false,
    ),
    (
        "chiseled_enderstone_pillar",
        "Chiseled Enderstone Pillar",
        "minecraft:end_stone",
        2.5,
        true,
    ),
    (
        "enderstone_pillar",
        "Enderstone Pillar",
        "minecraft:end_stone",
        2.5,
        true,
    ),
    (
        "enderstone",
        "Enderstone",
        "minecraft:end_stone",
        2.5,
        false,
    ),
];

fn place_pillar(placement: Placement<'_>) -> Option<u32> {
    let content = *crate::CONTENT.get()?;
    let axis = match placement.face {
        0 | 1 => 'y',
        2 | 3 => 'z',
        4 | 5 => 'x',
        _ => return None,
    };
    for (id, ..) in PILLARS {
        if content.state(&format!("legendary_monsters:{id}[axis=y]")) == Some(placement.state) {
            return content.state(&format!("legendary_monsters:{id}[axis={axis}]"));
        }
    }
    None
}

// The release uses ordinary SlabBlock constructors. Its model paths use
// singular brick/tile names for slabs and plural names for their double models.
const SLABS: &[(&str, &str, &str, f32, &str)] = &[
    (
        "ancient_dripstone_brick",
        "Ancient Dripstone Brick",
        "ancient_dripstone_bricks",
        2.0,
        "minecraft:dripstone_block",
    ),
    (
        "ancient_dripstone_tile",
        "Ancient Dripstone Tile",
        "ancient_dripstone_tiles",
        2.0,
        "minecraft:dripstone_block",
    ),
    (
        "enderstone_brick",
        "Enderstone Brick",
        "enderstone_bricks",
        2.5,
        "minecraft:stone",
    ),
    (
        "enderstone",
        "Enderstone",
        "enderstone",
        2.5,
        "minecraft:stone",
    ),
    (
        "cobbled_enderstone",
        "Cobbled Enderstone",
        "cobbled_enderstone",
        2.5,
        "minecraft:stone",
    ),
    (
        "smooth_enderstone",
        "Smooth Enderstone",
        "smooth_enderstone",
        2.5,
        "minecraft:stone",
    ),
];

fn register_slabs(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for &(base, name, double, strength, sound) in SLABS {
        let id = format!("legendary_monsters:{base}_slab");
        let bottom = format!("legendary_monsters:block/{base}_slab");
        let top = format!("{bottom}_top");
        let double = format!("legendary_monsters:block/{double}");
        let variants = [
            ("type=bottom,waterlogged=false", bottom.as_str()),
            ("type=bottom,waterlogged=true", bottom.as_str()),
            ("type=top,waterlogged=false", top.as_str()),
            ("type=top,waterlogged=true", top.as_str()),
            ("type=double,waterlogged=false", double.as_str()),
            ("type=double,waterlogged=true", double.as_str()),
        ];
        let physical = variants.map(|(props, _)| format!("minecraft:stone_slab[{props}]"));
        let states = std::array::from_fn::<_, 6, _>(|i| State {
            properties: variants[i].0,
            physical: &physical[i],
            model: variants[i].1,
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape: &[],
        });
        content.add_block(
            registry,
            &Block {
                id: &id,
                display_name: &format!("{name} Slab"),
                entity: "",
                item_model: &format!("legendary_monsters:item/{base}_slab"),
                states: &states,
            },
            None,
        )?;
        physics.set(registry, &id, strength, strength, true, sound)?;
    }
    Ok(())
}

pub fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for (id, name, template, strength, tool, sound) in [
        (
            "enderitium_block",
            "Enderitium Block",
            "minecraft:netherite_block",
            50.0,
            true,
            "minecraft:netherite_block",
        ),
        (
            "enderitium_ore",
            "Enderitium Ore",
            "minecraft:end_stone",
            2.5,
            true,
            "minecraft:end_stone",
        ),
        (
            "ancient_dripstone_block",
            "Ancient Dripstone Block",
            "minecraft:dripstone_block",
            2.0,
            true,
            "minecraft:dripstone_block",
        ),
        (
            "ancient_dripstone_bricks",
            "Ancient Dripstone Bricks",
            "minecraft:dripstone_block",
            2.0,
            true,
            "minecraft:dripstone_block",
        ),
        (
            "ancient_dripstone_tiles",
            "Ancient Dripstone Tiles",
            "minecraft:dripstone_block",
            2.0,
            true,
            "minecraft:dripstone_block",
        ),
        (
            "chiseled_ancient_dripstone_bricks",
            "Chiseled Ancient Dripstone Bricks",
            "minecraft:dripstone_block",
            2.0,
            true,
            "minecraft:dripstone_block",
        ),
        (
            "ancient_dripstone_brick_pillar",
            "Ancient Dripstone Brick Pillar",
            "minecraft:dripstone_block",
            2.0,
            true,
            "minecraft:dripstone_block",
        ),
        (
            "cloud_block",
            "Cloud Block",
            "minecraft:glass",
            1.0,
            false,
            "minecraft:white_wool",
        ),
        (
            "cloud_bricks",
            "Cloud Bricks",
            "minecraft:glass",
            1.0,
            false,
            "minecraft:white_wool",
        ),
        (
            "enderstone_bricks",
            "Enderstone Bricks",
            "minecraft:end_stone",
            2.5,
            true,
            "minecraft:end_stone",
        ),
        (
            "chiseled_enderstone_bricks",
            "Chiseled Enderstone Bricks",
            "minecraft:end_stone",
            2.5,
            true,
            "minecraft:end_stone",
        ),
        (
            "cobbled_enderstone",
            "Cobbled Enderstone",
            "minecraft:end_stone",
            2.5,
            true,
            "minecraft:end_stone",
        ),
        (
            "smooth_enderstone",
            "Smooth Enderstone",
            "minecraft:end_stone",
            2.5,
            true,
            "minecraft:end_stone",
        ),
        (
            "annihilation_lantern",
            "Annihilation Lantern",
            "minecraft:sea_lantern",
            2.5,
            false,
            "minecraft:stone",
        ),
    ] {
        let full_id = format!("legendary_monsters:{id}");
        let model = format!("legendary_monsters:block/{id}");
        let item_model = format!("legendary_monsters:item/{id}");
        content.add_block(
            registry,
            &Block {
                id: &full_id,
                display_name: name,
                entity: "",
                item_model: &item_model,
                states: &[State {
                    properties: "",
                    physical: template,
                    model: &model,
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0., 0., 0., 1.],
                    shape: &[],
                }],
            },
            None,
        )?;
        physics.set(registry, &full_id, strength, strength, tool, sound)?;
    }
    for &(id, name, template, strength, directional_model) in PILLARS {
        let full_id = format!("legendary_monsters:{id}");
        let model = format!("legendary_monsters:block/{id}");
        let horizontal = format!("{model}_horizontal");
        let item_model = format!("legendary_monsters:item/{id}");
        let states = [
            ("axis=y", &model, 0, 0),
            (
                "axis=x",
                &model,
                if directional_model { 90 } else { 0 },
                if directional_model { 90 } else { 0 },
            ),
            (
                "axis=z",
                if directional_model {
                    &horizontal
                } else {
                    &model
                },
                if directional_model { 90 } else { 0 },
                0,
            ),
        ]
        .map(|(properties, model, x, y)| State {
            properties,
            physical: template,
            model,
            rotating_model: "",
            x,
            y,
            orientation: [0., 0., 0., 1.],
            shape: &[],
        });
        content.add_block(
            registry,
            &Block {
                id: &full_id,
                display_name: name,
                entity: "",
                item_model: &item_model,
                states: &states,
            },
            Some(place_pillar),
        )?;
        physics.set(
            registry,
            &full_id,
            strength,
            strength,
            true,
            "minecraft:stone",
        )?;
    }
    register_slabs(content, physics, registry)
}
