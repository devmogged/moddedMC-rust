//! WoodenPostsModule: connected, waterloggable posts and their stripped forms.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, block_fire,
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, Content, NeighborShape, ShapeBox, State, World, placement},
    resources,
};

use crate::{CONTENT, IDENTITY, module_enabled};

struct Wood {
    id: &'static str,
    name: &'static str,
    module: Option<(&'static str, &'static str)>,
}

const fn vanilla(id: &'static str, name: &'static str) -> Wood {
    Wood {
        id,
        name,
        module: None,
    }
}

const WOODS: [Wood; 14] = [
    vanilla("oak", "Oak"),
    vanilla("spruce", "Spruce"),
    vanilla("birch", "Birch"),
    vanilla("jungle", "Jungle"),
    vanilla("acacia", "Acacia"),
    vanilla("dark_oak", "Dark Oak"),
    vanilla("mangrove", "Mangrove"),
    vanilla("cherry", "Cherry"),
    vanilla("bamboo", "Bamboo"),
    vanilla("crimson", "Crimson"),
    vanilla("warped", "Warped"),
    Wood {
        id: "ancient",
        name: "Ashen",
        module: Some(("ancient-wood.json", "terracotta_white")),
    },
    Wood {
        id: "azalea",
        name: "Azalea",
        module: Some(("azalea-wood.json", "color_light_green")),
    },
    Wood {
        id: "blossom",
        name: "Trumpet",
        module: Some(("blossom-trees.json", "color_red")),
    },
];

const AXES: [&str; 3] = ["y", "z", "x"];
const SIDES: [&str; 6] = [
    "connect_down",
    "connect_up",
    "connect_north",
    "connect_south",
    "connect_west",
    "connect_east",
];
const CONNECTIONS: [&str; 3] = ["none", "chain", "other_post"];
const OFFSET: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];
const COMPONENT: [usize; 3] = [1, 2, 0];
const WET_TEMPLATES: [&str; 2] = [
    "minecraft:copper_grate[waterlogged=false]",
    "minecraft:copper_grate[waterlogged=true]",
];

fn shape(axis: usize, mask: u8) -> Vec<ShapeBox> {
    let mut shape = Vec::with_capacity(5);
    let mut center = ShapeBox {
        min: [6; 3],
        max: [10; 3],
    };
    center.min[COMPONENT[axis]] = 0;
    center.max[COMPONENT[axis]] = 16;
    shape.push(center);
    for direction in 0..6 {
        if direction / 2 == axis || mask & (1 << direction) == 0 {
            continue;
        }
        let mut arm = ShapeBox {
            min: [6; 3],
            max: [10; 3],
        };
        let component = COMPONENT[direction / 2];
        if direction % 2 == 0 {
            arm.min[component] = 0;
        } else {
            arm.max[component] = 16;
        }
        shape.push(arm);
    }
    shape
}

fn properties(axis: &str, wet: bool, sides: [&str; 6]) -> String {
    let [down, up, north, south, west, east] = sides;
    format!(
        "axis={axis},connect_down={down},connect_up={up},connect_north={north},connect_south={south},connect_west={west},connect_east={east},waterlogged={wet}"
    )
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    placement::require()?;
    content.require_neighbor_shape()?;
    content.require_axe_stripping()?;
    content.require_multipart_model()
}

fn post_advancement_resource(wood: &Wood, stripped: bool) -> String {
    let prefix = if stripped { "stripped_" } else { "" };
    let id = wood.id;
    if wood.module.is_some() {
        format!(
            "quark:advancement/recipes/building_blocks/world/crafting/woodsets/{id}/{prefix}{id}_post.json"
        )
    } else {
        format!(
            "quark:advancement/recipes/building_blocks/building/crafting/posts/{prefix}{id}_post.json"
        )
    }
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let enabled = module_enabled("wooden-posts.json");
    for wood in WOODS
        .iter()
        .filter(|wood| !enabled || !wood.module.is_none_or(|(module, _)| module_enabled(module)))
    {
        resources.disable_pack_item(reg, &format!("quark:{}_post", wood.id))?;
        resources.disable_pack_item(reg, &format!("quark:stripped_{}_post", wood.id))?;
        for stripped in [false, true] {
            resources.disable_pack_resource(reg, &post_advancement_resource(wood, stripped))?;
        }
    }
    if !enabled {
        return Ok(());
    }
    let invalid = |_| RegistrationError::InvalidDefinition;
    let placement = placement::require().map_err(invalid)?;
    let fire = block_fire::require().map_err(invalid)?;
    let mut states = Vec::with_capacity(3 * 3usize.pow(6) * 2);
    for (axis_index, axis) in AXES.iter().enumerate() {
        for mut code in 0..3usize.pow(6) {
            let connections: [usize; 6] = std::array::from_fn(|_| {
                let value = code % 3;
                code /= 3;
                value
            });
            let mask = connections
                .iter()
                .enumerate()
                .fold(0, |mask, (direction, value)| {
                    mask | (u8::from(*value != 0) << direction)
                });
            let boxes = shape(axis_index, mask);
            for wet in [false, true] {
                states.push((
                    properties(axis, wet, connections.map(|i| CONNECTIONS[i])),
                    wet,
                    boxes.clone(),
                ));
            }
        }
    }
    for wood in WOODS
        .iter()
        .filter(|wood| wood.module.is_none_or(|(module, _)| module_enabled(module)))
    {
        let parent = if wood.module.is_some() {
            "oak"
        } else {
            wood.id
        };
        let material = format!("minecraft:{parent}_fence");
        let source = format!("quark:{}_post", wood.id);
        let stripped = format!("quark:stripped_{}_post", wood.id);
        for (prefix, id) in [("", &source), ("Stripped ", &stripped)] {
            let path = id
                .strip_prefix("quark:")
                .ok_or(RegistrationError::InvalidDefinition)?;
            let item_model = format!("quark:item/{path}");
            let model = format!("quark:block/{path}");
            let variants = states
                .iter()
                .map(|(properties, wet, boxes)| State {
                    properties,
                    physical: WET_TEMPLATES[usize::from(*wet)],
                    model: &model,
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: IDENTITY,
                    shape: boxes,
                })
                .collect::<Vec<_>>();
            content.add_block(
                reg,
                &Block {
                    id,
                    display_name: &format!("{prefix}{} Post", wood.name),
                    entity: "",
                    states: &variants,
                    item_model: &item_model,
                },
                None,
            )?;
            content.set_multipart_model(reg, id)?;
            content.set_block_entityless(reg, id)?;
            content.set_block_material(
                reg,
                id,
                &BlockMaterial {
                    template: &material,
                    hardness: None,
                    map_color: wood.module.map(|(_, color)| color),
                },
            )?;
            physics.set(reg, id, 2.0, 3.0, false, &material)?;
            let burnable = !matches!(wood.id, "crimson" | "warped");
            fire.set(reg, id, 0, 0, burnable, false)?;
            placement.set(
                reg,
                id,
                crate::vertical_slabs::select,
                crate::vertical_slabs::replace,
                true,
            )?;
        }
        content.set_axe_stripped(reg, &source, &stripped)?;
    }
    Ok(())
}

pub(crate) fn property<'a>(selector: &'a str, key: &str) -> Option<&'a str> {
    let (_, properties) = selector.strip_suffix(']')?.split_once('[')?;
    properties
        .split(',')
        .filter_map(|term| term.split_once('='))
        .find_map(|(name, value)| (name == key).then_some(value))
}

fn post(block: &str) -> bool {
    block.starts_with("quark:") && block.ends_with("_post")
}

fn connection(state: Option<&str>, side: usize) -> &'static str {
    let Some(state) = state else { return "none" };
    let id = state.split('[').next().unwrap_or(state);
    let axial = property(state, "axis") == Some(AXES[side / 2]);
    let chain = axial
        && matches!(
            id,
            "minecraft:chain" | "minecraft:iron_chain" | "quark:iron_chain"
        );
    let hanging = side == 0
        && (id.ends_with("_hanging_sign") && !id.ends_with("_wall_hanging_sign")
            || matches!(id, "minecraft:lantern" | "minecraft:soul_lantern")
                && property(state, "hanging") == Some("true"));
    if chain || hanging {
        "chain"
    } else if (post(id) && axial)
        || (side == 1 && id.starts_with("quark:") && id.ends_with("_hedge"))
    {
        "other_post"
    } else {
        "none"
    }
}

pub(crate) fn neighbor(world: World<'_>, pos: Pos, side: usize) -> Option<String> {
    let [dx, dy, dz] = OFFSET[side];
    let mut state = [moddedmc_api::content::UNLOADED_STATE];
    let at = Pos {
        x: pos.x + dx,
        y: pos.y + dy,
        z: pos.z + dz,
    };
    if !world.read(&[at], &mut state) {
        return None;
    }
    CONTENT.get()?.describe_state(state[0])
}

pub(crate) fn place(ctx: &placement::Context<'_>, id: &str) -> Option<u32> {
    if !post(id) {
        return None;
    }
    let axis = usize::from(ctx.hit.clicked_face) / 2;
    let name = AXES.get(axis)?;
    let sides = std::array::from_fn(|side| {
        if side / 2 == axis {
            "none"
        } else {
            connection(neighbor(ctx.world, ctx.hit.position, side).as_deref(), side)
        }
    });
    CONTENT.get()?.state(&format!(
        "{id}[{}]",
        properties(name, ctx.hit.water_source, sides)
    ))
}

pub(crate) fn neighbor_shape(args: &NeighborShape<'_>) -> Option<u32> {
    let content = CONTENT.get()?;
    let state = content.describe_state(args.state)?;
    let (id, _) = state.split_once('[')?;
    if !post(id) {
        return None;
    }
    let side = usize::from(args.direction);
    let key = SIDES.get(side)?;
    let previous = property(&state, key)?;
    let next = connection(content.describe_state(args.neighbor_state).as_deref(), side);
    if previous == next {
        return Some(args.state);
    }
    let next = state.replace(&format!("{key}={previous}"), &format!("{key}={next}"));
    content.state(&next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_post_advancements_match_all_released_woodset_recipe_flags() {
        use serde_json::{Value, json};
        use std::collections::BTreeSet;

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/data/quark");
        let mut actual = BTreeSet::new();
        for (folder, count) in [
            ("building/crafting/posts", 22),
            ("world/crafting/woodsets/ancient", 2),
            ("world/crafting/woodsets/azalea", 2),
            ("world/crafting/woodsets/blossom", 2),
        ] {
            let base = format!("advancement/recipes/building_blocks/{folder}");
            let mut found = 0;
            for entry in std::fs::read_dir(root.join(&base)).unwrap() {
                let filename = entry.unwrap().file_name().into_string().unwrap();
                if filename.ends_with("_post.json") {
                    assert!(actual.insert(format!("quark:{base}/{filename}")));
                    found += 1;
                }
            }
            assert_eq!(found, count);
        }

        let mut generated = BTreeSet::new();
        for wood in &WOODS {
            let custom = match wood.id {
                "ancient" => Some(("ancient-wood.json", "ancient_wood")),
                "azalea" => Some(("azalea-wood.json", "azalea_wood")),
                "blossom" => Some(("blossom-trees.json", "blossom_trees")),
                _ => None,
            };
            assert_eq!(
                wood.module.map(|(module, _)| module),
                custom.map(|(module, _)| module)
            );
            let conditions = if let Some((_, flag)) = custom {
                json!([{"type": "neoforge:and", "values": [
                    {"type": "zeta:flag", "flag": "wooden_posts"},
                    {"type": "zeta:flag", "flag": flag}
                ]}])
            } else {
                json!([{"type": "zeta:flag", "flag": "wooden_posts"}])
            };
            for stripped in [false, true] {
                let prefix = if stripped { "stripped_" } else { "" };
                let id = wood.id;
                let item = format!("quark:{prefix}{id}_post");
                let recipe_path = if custom.is_some() {
                    format!("world/crafting/woodsets/{id}/{prefix}{id}_post")
                } else {
                    format!("building/crafting/posts/{prefix}{id}_post")
                };
                let recipe = format!("quark:{recipe_path}");
                let resource = post_advancement_resource(wood, stripped);
                assert!(generated.insert(resource.clone()));
                let path = root.join(resource.strip_prefix("quark:").unwrap());
                let raw = std::fs::read_to_string(path).unwrap();
                let data: Value = serde_json::from_str(&raw).unwrap();
                assert_eq!(data["neoforge:conditions"], conditions);
                assert_eq!(data["parent"], json!("minecraft:recipes/root"));
                assert_eq!(
                    data["criteria"]["has_the_recipe"]["conditions"]["recipe"],
                    json!(recipe)
                );
                assert_eq!(
                    data["criteria"]["has_the_recipe"]["trigger"],
                    json!("minecraft:recipe_unlocked")
                );
                assert_eq!(data["criteria"]["test"]["trigger"], json!("minecraft:tick"));
                assert_eq!(data["requirements"], json!([["has_the_recipe", "test"]]));
                assert_eq!(data["rewards"]["recipes"], json!([recipe]));

                let path = root.join(format!("recipe/{recipe_path}.json"));
                let raw = std::fs::read_to_string(path).unwrap();
                let recipe_data: Value = serde_json::from_str(&raw).unwrap();
                assert_eq!(recipe_data["neoforge:conditions"], conditions);
                assert_eq!(recipe_data["result"]["id"], json!(item));
            }
        }
        assert_eq!(generated.len(), 28);
        assert_eq!(generated, actual);
    }

    #[test]
    fn wooden_post_collision_matches_release_union_for_every_axis_and_mask() {
        // WoodPostBlock 4.1-489: a four-pixel center plus the end boxes on
        // the post's own axis and the side boxes marked solid by its neighbors.
        const CENTRE: ([i16; 3], [i16; 3]) = ([6, 6, 6], [10, 10, 10]);
        const ENDS: [([i16; 3], [i16; 3]); 6] = [
            ([6, 0, 6], [10, 10, 10]),
            ([6, 6, 6], [10, 16, 10]),
            ([6, 6, 0], [10, 10, 10]),
            ([6, 6, 6], [10, 10, 16]),
            ([0, 6, 6], [10, 10, 10]),
            ([6, 6, 6], [16, 10, 10]),
        ];
        const AXIAL_MASKS: [u8; 3] = [0b00_00_11, 0b00_11_00, 0b11_00_00];
        let contains = |min: [i16; 3], max: [i16; 3], p: [i16; 3]| {
            (0..3).all(|i| min[i] <= p[i] && p[i] < max[i])
        };
        for (axis, axis_mask) in AXIAL_MASKS.into_iter().enumerate() {
            for mask in 0u8..64 {
                let actual = shape(axis, mask);
                let active = mask | axis_mask;
                for x in 0..16 {
                    for y in 0..16 {
                        for z in 0..16 {
                            let p = [x, y, z];
                            let expected = contains(CENTRE.0, CENTRE.1, p)
                                || ENDS.iter().enumerate().any(|(side, &(min, max))| {
                                    active & (1 << side) != 0 && contains(min, max, p)
                                });
                            assert_eq!(
                                actual.iter().any(|b| contains(b.min, b.max, p)),
                                expected,
                                "wooden post axis {axis}, neighbor mask {mask}, voxel {p:?}",
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn wooden_post_connection_requires_matching_axis_or_the_correct_vertical_attachment() {
        for (side, aligned) in ["y", "y", "z", "z", "x", "x"].into_iter().enumerate() {
            for axis in ["x", "y", "z"] {
                let chain = format!("minecraft:chain[axis={axis},waterlogged=false]");
                let post = format!("quark:stripped_oak_post[axis={axis},connect_down=none]");
                assert_eq!(
                    connection(Some(&chain), side),
                    if axis == aligned { "chain" } else { "none" }
                );
                assert_eq!(
                    connection(Some(&post), side),
                    if axis == aligned {
                        "other_post"
                    } else {
                        "none"
                    }
                );
            }
            assert_eq!(
                connection(Some("minecraft:soul_lantern[hanging=true]"), side),
                if side == 0 { "chain" } else { "none" }
            );
            assert_eq!(
                connection(Some("minecraft:lantern[hanging=false]"), side),
                "none"
            );
            assert_eq!(
                connection(Some("minecraft:oak_hanging_sign[attached=false]"), side),
                if side == 0 { "chain" } else { "none" }
            );
            assert_eq!(
                connection(Some("minecraft:oak_wall_hanging_sign[facing=north]"), side),
                "none"
            );
            assert_eq!(
                connection(Some("quark:oak_hedge[waterlogged=false]"), side),
                if side == 1 { "other_post" } else { "none" }
            );
            assert_eq!(connection(Some("minecraft:oak_log[axis=y]"), side), "none");
            assert_eq!(connection(None, side), "none");
        }
    }

    #[test]
    fn wooden_post_state_keeps_water_and_each_independent_connection() {
        let sides = ["none", "chain", "other_post", "chain", "other_post", "none"];
        let axes = ["y", "z", "x"];
        for axis in axes {
            for wet in [false, true] {
                let state = format!("quark:oak_post[{}]", properties(axis, wet, sides));
                assert_eq!(property(&state, "axis"), Some(axis));
                assert_eq!(
                    property(&state, "waterlogged"),
                    Some(if wet { "true" } else { "false" })
                );
                for (key, wanted) in SIDES.into_iter().zip(sides) {
                    assert_eq!(property(&state, key), Some(wanted), "wrong value for {key}");
                }
            }
        }
    }
}
