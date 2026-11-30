//! Vanilla-derived families from MoreStoneVariantsModule (Quark 4.1-489).
//! Zeta's variants copy the brick's properties and inherit vanilla shape behavior.

use moddedmc_api::{
    RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{Block, Content, State},
};

use crate::{BlockSpec, IDENTITY, configure_block, register_pillar, register_solid};

pub(crate) const PILLAR_IDS: [&str; 3] = [
    "quark:granite_pillar",
    "quark:diorite_pillar",
    "quark:andesite_pillar",
];

struct Family {
    name: &'static str,
    bricks: BlockSpec,
    chiseled: BlockSpec,
    pillar: BlockSpec,
}

const fn stone(
    path: &'static str,
    display_name: &'static str,
    map_color: &'static str,
    pillar: bool,
) -> BlockSpec {
    BlockSpec {
        path,
        display_name,
        physical: if pillar {
            "minecraft:quartz_pillar"
        } else {
            "minecraft:stone"
        },
        material_template: "minecraft:stone",
        sound_from: "minecraft:stone",
        map_color,
        hardness: 1.5,
        blast_resistance: 6.0,
        tool_required: true,
        pillar,
    }
}

const FAMILIES: [Family; 3] = [
    Family {
        name: "Granite",
        bricks: stone("granite_bricks", "Granite Bricks", "dirt", false),
        chiseled: stone(
            "chiseled_granite_bricks",
            "Chiseled Granite Bricks",
            "dirt",
            false,
        ),
        pillar: stone("granite_pillar", "Granite Pillar", "dirt", true),
    },
    Family {
        name: "Diorite",
        bricks: stone("diorite_bricks", "Diorite Bricks", "quartz", false),
        chiseled: stone(
            "chiseled_diorite_bricks",
            "Chiseled Diorite Bricks",
            "quartz",
            false,
        ),
        pillar: stone("diorite_pillar", "Diorite Pillar", "quartz", true),
    },
    Family {
        name: "Andesite",
        bricks: stone("andesite_bricks", "Andesite Bricks", "stone", false),
        chiseled: stone(
            "chiseled_andesite_bricks",
            "Chiseled Andesite Bricks",
            "stone",
            false,
        ),
        pillar: stone("andesite_pillar", "Andesite Pillar", "stone", true),
    },
];

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for family in &FAMILIES {
        register_solid(content, physics, registry, &family.bricks)?;
        register_wall(content, physics, registry, family)?;
        register_slab(content, physics, registry, family)?;
        register_stairs(content, physics, registry, family)?;
        register_solid(content, physics, registry, &family.chiseled)?;
        register_pillar(content, physics, registry, &family.pillar)?;
    }
    Ok(())
}

fn state<'a>(properties: &'a str, physical: &'a str, model: &'a str, x: i16, y: i16) -> State<'a> {
    State {
        properties,
        physical,
        model,
        rotating_model: "",
        x,
        y,
        orientation: IDENTITY,
        shape: &[],
    }
}

fn register_shape(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
    family: &Family,
    kind: &str,
    display_kind: &str,
    states: &[State<'_>],
) -> Result<(), RegistrationError> {
    let path = format!("{}_{kind}", family.bricks.path);
    let id = format!("quark:{path}");
    content.add_block(
        registry,
        &Block {
            id: &id,
            display_name: &format!("{} Brick {display_kind}", family.name),
            entity: "",
            item_model: &format!("quark:item/{path}"),
            states,
        },
        None,
    )?;
    configure_block(content, physics, registry, &id, &family.bricks)
}

fn register_slab(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
    family: &Family,
) -> Result<(), RegistrationError> {
    let base = family.bricks.path;
    let bottom = format!("quark:block/{base}_slab");
    let top = format!("quark:block/{base}_slab_top");
    let double = format!("quark:block/{base}");
    let variants = [
        ("type=bottom,waterlogged=false", bottom.as_str()),
        ("type=bottom,waterlogged=true", bottom.as_str()),
        ("type=top,waterlogged=false", top.as_str()),
        ("type=top,waterlogged=true", top.as_str()),
        ("type=double,waterlogged=false", double.as_str()),
        ("type=double,waterlogged=true", double.as_str()),
    ];
    let physical = variants.map(|(props, _)| format!("minecraft:stone_slab[{props}]"));
    let states = std::array::from_fn::<_, 6, _>(|i| {
        let (props, model) = variants[i];
        state(props, &physical[i], model, 0, 0)
    });
    register_shape(content, physics, registry, family, "slab", "Slab", &states)
}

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
                    let model = format!("quark:block/{base}_stairs{suffix}");
                    variants.push((props, physical, model, x, y));
                }
            }
        }
    }
    variants
}

fn register_stairs(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
    family: &Family,
) -> Result<(), RegistrationError> {
    let variants = stair_variants(family.bricks.path);
    let states: Vec<_> = variants
        .iter()
        .map(|(props, physical, model, x, y)| state(props, physical, model, *x, *y))
        .collect();
    register_shape(
        content, physics, registry, family, "stairs", "Stairs", &states,
    )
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

fn register_wall(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
    family: &Family,
) -> Result<(), RegistrationError> {
    let post = format!("quark:block/{}_wall_post", family.bricks.path);
    let variants = wall_variants();
    let states: Vec<_> = variants
        .iter()
        .map(|(props, physical)| state(props, physical, &post, 0, 0))
        .collect();
    register_shape(content, physics, registry, family, "wall", "Wall", &states)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn full_vanilla_shape_state_spaces() {
        let stairs = stair_variants("granite_bricks");
        assert_eq!(stairs.len(), 80);
        assert_eq!(
            stairs.iter().map(|s| &s.0).collect::<HashSet<_>>().len(),
            80
        );
        assert_eq!(
            stairs[0].0,
            "facing=north,half=bottom,shape=straight,waterlogged=false"
        );
        let top_outer_right = stairs
            .iter()
            .find(|s| s.0 == "facing=north,half=top,shape=outer_right,waterlogged=true")
            .unwrap();
        assert_eq!(top_outer_right.2, "quark:block/granite_bricks_stairs_outer");
        assert_eq!((top_outer_right.3, top_outer_right.4), (180, 0));

        let walls = wall_variants();
        assert_eq!(walls.len(), 324);
        assert_eq!(
            walls.iter().map(|s| &s.0).collect::<HashSet<_>>().len(),
            324
        );
        assert_eq!(
            walls[0].0,
            "east=none,north=none,south=none,up=true,waterlogged=false,west=none"
        );
    }

    #[test]
    fn pillar_dispatch_ids_match_families() {
        for (family, id) in FAMILIES.iter().zip(PILLAR_IDS) {
            assert_eq!(format!("quark:{}", family.pillar.path), id);
        }
    }
}
