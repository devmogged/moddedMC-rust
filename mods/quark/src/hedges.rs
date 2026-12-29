//! HedgesModule: foliage variants with fence collision and stacked outlines.
use std::sync::OnceLock;

use moddedmc_api::{
    RegistrationError, Registry,
    abi::CollisionBox,
    block_fire,
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, Content, NeighborShape, State, placement},
    resources, tags,
};

use crate::{CONTENT, IDENTITY, module_enabled, wooden_posts};

const BLOSSOMS: [(&str, &str); 5] = [
    ("blue_blossom", "Frosty Trumpet"),
    ("lavender_blossom", "Serene Trumpet"),
    ("orange_blossom", "Warm Trumpet"),
    ("yellow_blossom", "Sunny Trumpet"),
    ("red_blossom", "Fiery Trumpet"),
];
const SIDE_KEYS: [&str; 4] = ["north", "south", "west", "east"];
static HEDGE_TAGS: OnceLock<tags::Tags> = OnceLock::new();

fn bounds(min: [i16; 3], max: [i16; 3]) -> CollisionBox {
    CollisionBox {
        min: min.map(|v| f64::from(v) / 16.0),
        max: max.map(|v| f64::from(v) / 16.0),
    }
}

fn collision(mask: u8) -> Vec<CollisionBox> {
    let mut boxes = vec![bounds([6, 0, 6], [10, 24, 10])];
    for (i, (min, max)) in [
        ([6, 0, 0], [10, 24, 6]),
        ([6, 0, 10], [10, 24, 16]),
        ([0, 0, 6], [6, 24, 10]),
        ([10, 0, 6], [16, 24, 10]),
    ]
    .into_iter()
    .enumerate()
    {
        if mask & (1 << i) != 0 {
            boxes.push(bounds(min, max));
        }
    }
    boxes
}

fn outline(mask: u8, extend: bool) -> Vec<CollisionBox> {
    let mut boxes = vec![bounds([2, 1, 2], [14, 16, 14])];
    boxes.push(if extend {
        bounds([2, 0, 2], [14, 1, 14])
    } else {
        bounds([6, 0, 6], [10, 15, 10])
    });
    for (i, (min, max)) in [
        ([2, 1, 0], [14, 16, 2]),
        ([2, 1, 14], [14, 16, 15]),
        ([0, 1, 2], [2, 16, 14]),
        ([14, 1, 2], [16, 16, 14]),
    ]
    .into_iter()
    .enumerate()
    {
        if mask & (1 << i) != 0 {
            boxes.push(bounds(min, max));
        }
    }
    boxes
}

fn sides(mask: u8, wet: bool) -> String {
    let [north, south, west, east] = std::array::from_fn(|index| mask & (1 << index) != 0);
    format!("north={north},south={south},west={west},east={east},waterlogged={wet}")
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let enabled = module_enabled("hedges.json");
    // These are mutually exclusive release recipes: azalea logs while their
    // woodset is enabled, oak logs otherwise. Preserve their individual IDs.
    let azalea_wood = module_enabled("azalea-wood.json");
    for variant in ["azalea", "flowering_azalea"] {
        for (active, path) in [
            (
                azalea_wood,
                format!("world/crafting/woodsets/azalea/{variant}_hedge.json"),
            ),
            (
                !azalea_wood,
                format!("building/crafting/hedges/{variant}_hedge_oak.json"),
            ),
        ] {
            if !enabled || !active {
                resources.disable_pack_resource(reg, &format!("quark:recipe/{path}"))?;
                resources.disable_pack_resource(
                    reg,
                    &format!("quark:advancement/recipes/building_blocks/{path}"),
                )?;
            }
        }
    }
    for (wood, _, _) in crate::leaf_carpets::VANILLA_CARPETS {
        if !enabled {
            resources.disable_pack_item(reg, &format!("quark:{wood}_hedge"))?;
        }
    }
    for tree in &crate::foliage::TREES {
        if !enabled || !module_enabled(tree.module) {
            resources.disable_pack_item(reg, &format!("quark:{}_hedge", tree.path))?;
        }
    }
    if !enabled {
        return Ok(());
    }
    let _ = HEDGE_TAGS.set(tags::require().map_err(|_| RegistrationError::InvalidDefinition)?);
    let fire = block_fire::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (wood, name, tint, parent, color) in crate::leaf_carpets::VANILLA_CARPETS
        .iter()
        .copied()
        .map(|(wood, name, tint)| {
            let parent = if matches!(wood, "azalea" | "flowering_azalea") {
                "oak"
            } else {
                wood
            };
            (wood, name, tint, parent, None)
        })
        .chain(
            BLOSSOMS
                .into_iter()
                .filter(|_| module_enabled("blossom-trees.json"))
                .map(|(wood, name)| (wood, name, None, "oak", Some("color_red"))),
        )
        .chain(module_enabled("ancient-wood.json").then_some((
            "ancient",
            "Ashen",
            None,
            "oak",
            Some("terracotta_white"),
        )))
    {
        let id = format!("quark:{wood}_hedge");
        let model = format!("quark:block/{wood}_hedge_post");
        let item = format!("quark:item/{wood}_hedge");
        let material = format!("minecraft:{parent}_fence");
        let mut variants = Vec::with_capacity(64);
        for mask in 0..16 {
            for extend in [false, true] {
                for wet in [false, true] {
                    let sides = sides(mask, wet);
                    variants.push((
                        format!("extend={extend},{sides}"),
                        format!("{material}[{sides}]"),
                        mask,
                        extend,
                    ));
                }
            }
        }
        let states = variants
            .iter()
            .map(|(properties, physical, ..)| State {
                properties,
                physical,
                model: &model,
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: IDENTITY,
                shape: &[],
            })
            .collect::<Vec<_>>();
        content.add_block(
            reg,
            &Block {
                id: &id,
                display_name: &format!("{name} Leaf Hedge"),
                entity: "",
                item_model: &item,
                states: &states,
            },
            None,
        )?;
        content.set_block_entityless(reg, &id)?;
        content.set_multipart_model(reg, &id)?;
        content.set_block_material(
            reg,
            &id,
            &BlockMaterial {
                template: &material,
                hardness: None,
                map_color: color,
            },
        )?;
        physics.set(reg, &id, 2.0, 3.0, false, &material)?;
        fire.set(reg, &id, 0, 0, true, false)?;
        placement.set(
            reg,
            &id,
            crate::vertical_slabs::select,
            crate::vertical_slabs::replace,
            true,
        )?;
        for (properties, _, mask, extend) in variants {
            content.set_state_shapes(
                reg,
                &format!("{id}[{properties}]"),
                &collision(mask),
                &outline(mask, extend),
                None,
            )?;
        }
        if let Some((kind, rgb)) = tint {
            content.set_model_tint(reg, &id, 0, kind, rgb, rgb)?;
        }
    }
    Ok(())
}

fn hedge(block: &str) -> bool {
    block.starts_with("quark:")
        && block
            .split('[')
            .next()
            .is_some_and(|id| id.ends_with("_hedge"))
}

/// The release uses its live block tag for horizontal connections, but a
/// native hedge below for EXTEND. Datapack additions/removals affect only the
/// former. A state selector may include properties; the tag contains block IDs.
fn connects(side: usize, state: Option<&str>, tagged: impl FnOnce(&str) -> bool) -> bool {
    let Some(state) = state else {
        return false;
    };
    match side {
        0 => hedge(state),
        2..=5 => tagged(state.split_once('[').map_or(state, |(id, _)| id)),
        _ => false,
    }
}

fn connects_live(side: usize, state: Option<&str>) -> bool {
    connects(side, state, |id| {
        HEDGE_TAGS
            .get()
            .is_some_and(|tags| tags.contains("block", "quark:hedges", id))
    })
}

pub(crate) fn place(ctx: &placement::Context<'_>, id: &str) -> Option<u32> {
    if !hedge(id) {
        return None;
    }
    let connected = |side| {
        connects_live(
            side,
            wooden_posts::neighbor(ctx.world, ctx.hit.position, side).as_deref(),
        )
    };
    let extend = connected(0);
    let mask = (2..6).fold(0, |mask, side| {
        mask | (u8::from(connected(side)) << (side - 2))
    });
    let sides = sides(mask, ctx.hit.water_source);
    CONTENT
        .get()?
        .state(&format!("{id}[extend={extend},{sides}]"))
}

pub(crate) fn neighbor_shape(args: &NeighborShape<'_>) -> Option<u32> {
    let content = CONTENT.get()?;
    let state = content.describe_state(args.state)?;
    if !hedge(&state) {
        return None;
    }
    let key = match args.direction {
        0 => "extend",
        2..=5 => SIDE_KEYS[usize::from(args.direction - 2)],
        _ => return Some(args.state),
    };
    let next = connects_live(
        usize::from(args.direction),
        content.describe_state(args.neighbor_state).as_deref(),
    );
    let before = wooden_posts::property(&state, key)?;
    if (before == "true") == next {
        return Some(args.state);
    }
    content.state(&state.replace(&format!("{key}={before}"), &format!("{key}={next}")))
}

#[test]
fn hedge_connections_use_effective_horizontal_tag_without_changing_extend() {
    let ordinary = "quark:oak_hedge[extend=false,north=false]";
    let alternate = "minecraft:stone";
    let vanilla = |id: &str| id == "quark:oak_hedge";
    let added = |id: &str| matches!(id, "quark:oak_hedge" | "minecraft:stone");
    let replaced = |id: &str| id == "minecraft:stone";

    for side in 2..=5 {
        assert!(connects(side, Some(ordinary), vanilla));
        assert!(!connects(side, Some(alternate), vanilla));
        assert!(connects(side, Some(ordinary), added));
        assert!(connects(side, Some(alternate), added));
        assert!(connects(side, Some(alternate), replaced));
        assert!(!connects(side, Some(ordinary), replaced));
        assert!(!connects(side, Some(ordinary), |_| false));
        assert!(!connects(side, None, |_| panic!("missing state")));
    }

    // Vertical extension remains based on the hedge itself, regardless of
    // the horizontal tag or an arbitrary tagged block below it.
    assert!(connects(0, Some(ordinary), |_| panic!("vertical tag")));
    assert!(!connects(0, Some(alternate), |_| panic!("vertical tag")));
    assert!(!connects(1, Some(ordinary), |_| panic!("upward tag")));
}
