//! Decorative materials with source-derived physical properties and loot.
use moddedmc_api::{
    RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, Content, Placement, ShapeBox, State},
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

pub(crate) fn place_pillar(placement: Placement<'_>) -> Option<u32> {
    if let Some(state) = crate::somber_trapdoor::place(&placement) {
        return Some(state);
    }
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

// The pinned release uses ordinary StairBlock and WallBlock constructors.
// Ancient dripstone stairs copy the original dripstone material without a
// strength override; the other stair and wall strengths are explicit.
fn stair_variants(base: &str) -> Vec<(String, String, String, i16, i16)> {
    let mut variants = Vec::with_capacity(80);
    for (facing, y) in [("north", 270i16), ("east", 0), ("south", 90), ("west", 180)] {
        for (half, x) in [("bottom", 0), ("top", 180)] {
            for (shape, suffix, left) in [
                ("straight", "", false),
                ("inner_left", "_inner", true),
                ("inner_right", "_inner", false),
                ("outer_left", "_outer", true),
                ("outer_right", "_outer", false),
            ] {
                let y = (y - if left { 90 } else { 0 }
                    + if x == 180 && !suffix.is_empty() {
                        90
                    } else {
                        0
                    })
                .rem_euclid(360);
                for wet in [false, true] {
                    let props =
                        format!("facing={facing},half={half},shape={shape},waterlogged={wet}");
                    let physical = format!("minecraft:stone_stairs[{props}]");
                    let model = format!("legendary_monsters:block/{base}_stairs{suffix}");
                    variants.push((props, physical, model, x, y));
                }
            }
        }
    }
    variants
}

fn wall_variants() -> Vec<(String, String)> {
    const SIDES: [&str; 3] = ["none", "low", "tall"];
    let mut variants = Vec::with_capacity(324);
    for up in [true, false] {
        for wet in [false, true] {
            for north in SIDES {
                for east in SIDES {
                    for south in SIDES {
                        for west in SIDES {
                            let props = format!(
                                "east={east},north={north},south={south},up={up},waterlogged={wet},west={west}"
                            );
                            let physical = format!("minecraft:cobblestone_wall[{props}]");
                            variants.push((props, physical));
                        }
                    }
                }
            }
        }
    }
    variants
}

fn register_stairs_and_walls(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let walls = wall_variants();
    for &(base, name, _, strength, sound) in SLABS {
        let id = format!("legendary_monsters:{base}_stairs");
        let variants = stair_variants(base);
        let states: Vec<_> = variants
            .iter()
            .map(|(props, physical, model, x, y)| State {
                properties: props,
                physical,
                model,
                rotating_model: "",
                x: *x,
                y: *y,
                orientation: [0., 0., 0., 1.],
                shape: &[],
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id: &id,
                display_name: &format!("{name} Stairs"),
                entity: "",
                item_model: &format!("legendary_monsters:item/{base}_stairs"),
                states: &states,
            },
            None,
        )?;
        let (hardness, blast) = if base.starts_with("ancient_dripstone") {
            (1.5, 1.0)
        } else {
            (strength, strength)
        };
        physics.set(registry, &id, hardness, blast, true, sound)?;
        let id = format!("legendary_monsters:{base}_wall");
        let model = format!("legendary_monsters:block/{base}_wall_post");
        let states: Vec<_> = walls
            .iter()
            .map(|(props, physical)| State {
                properties: props,
                physical,
                model: &model,
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0., 0., 0., 1.],
                shape: &[],
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id: &id,
                display_name: &format!("{name} Wall"),
                entity: "",
                item_model: &format!("legendary_monsters:item/{base}_wall"),
                states: &states,
            },
            None,
        )?;
        physics.set(registry, &id, strength, strength, true, sound)?;
    }
    Ok(())
}

fn register_soul_candle(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    const ID: &str = "legendary_monsters:soul_candle";
    // Released SoulCandleBlock uses taller bounds than the vanilla candle.
    let layouts = [
        (
            "one_candle",
            ShapeBox {
                min: [6, 0, 6],
                max: [10, 10, 10],
            },
        ),
        (
            "two_candles",
            ShapeBox {
                min: [3, 0, 6],
                max: [13, 10, 10],
            },
        ),
        (
            "three_candles",
            ShapeBox {
                min: [3, 0, 3],
                max: [13, 10, 13],
            },
        ),
        (
            "four_candles",
            ShapeBox {
                min: [3, 0, 3],
                max: [13, 10, 13],
            },
        ),
    ];
    let mut variants = Vec::with_capacity(16);
    for (index, (model, shape)) in layouts.into_iter().enumerate() {
        let candles = index + 1;
        for (lit, suffix) in [(false, ""), (true, "_lit")] {
            for waterlogged in [false, true] {
                let properties = format!("candles={candles},lit={lit},waterlogged={waterlogged}");
                let physical = format!("minecraft:candle[{properties}]");
                let model = format!("minecraft:block/cyan_candle_{model}{suffix}");
                variants.push((properties, physical, model, shape));
            }
        }
    }
    let states: Vec<_> = variants
        .iter()
        .map(|(properties, physical, model, shape)| State {
            properties,
            physical,
            model,
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape: std::slice::from_ref(shape),
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Soul Candle",
            entity: "",
            item_model: "minecraft:item/cyan_candle",
            states: &states,
        },
        None,
    )?;
    content.set_block_entityless(registry, ID)
}

pub fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    // Released IndestructibleBlock copies Netherite's properties and changes
    // only the sound and piston reaction. It has neither a loot table nor
    // mining tags. Reinforced deepslate supplies an explicit BLOCK piston
    // reaction and opaque full-cube shape without pickaxe mining tags (#317).
    // Bedrock's reaction is Normal: it is immovable only through its hardness,
    // so it cannot supply this shape with the finite source hardness.
    let id = "legendary_monsters:indestructible_block";
    content.add_block(
        registry,
        &Block {
            id,
            display_name: "Indestructible Block",
            entity: "",
            item_model: "legendary_monsters:item/indestructible_block",
            states: &[State {
                properties: "",
                physical: "minecraft:reinforced_deepslate",
                model: "legendary_monsters:block/indestructible_block",
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0., 0., 0., 1.],
                shape: &[],
            }],
        },
        None,
    )?;
    content.set_block_material(
        registry,
        id,
        &BlockMaterial {
            template: "minecraft:bedrock",
            map_color: Some("color_black"),
            hardness: None,
        },
    )?;
    physics.set(registry, id, 50.0, 1200.0, true, "minecraft:stone")?;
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
    register_slabs(content, physics, registry)?;
    register_stairs_and_walls(content, physics, registry)?;
    register_soul_candle(content, registry)
}

#[cfg(test)]
mod shape_tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn released_shape_families_have_complete_unique_states() {
        let walls = wall_variants();
        assert_eq!(walls.len(), 324);
        assert_eq!(
            walls.iter().map(|s| &s.0).collect::<HashSet<_>>().len(),
            324
        );
        for &(base, ..) in SLABS {
            let stairs = stair_variants(base);
            assert_eq!(stairs.len(), 80);
            assert_eq!(
                stairs.iter().map(|s| &s.0).collect::<HashSet<_>>().len(),
                80
            );
            let outer = stairs
                .iter()
                .find(|s| s.0 == "facing=north,half=top,shape=outer_right,waterlogged=true")
                .unwrap();
            assert_eq!((outer.3, outer.4), (180, 0));
            assert_eq!(
                outer.2,
                format!("legendary_monsters:block/{base}_stairs_outer")
            );
        }
    }
}
