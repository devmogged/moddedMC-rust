//! LampPostBlock from New Age 1.2.0: caps and reciprocal horizontal arms.
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockMaterial, BlockUpdate, Content, ContentEvent, Place, Placement, ShapeBox,
        State, World,
    },
};

pub const ID: &str = "create_new_age:lamp_post";
const PROPS: [&str; 6] = ["bottom", "top", "north", "south", "west", "east"];
const OFFSETS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];

fn neighbor(pos: Pos, face: usize) -> Pos {
    let [x, y, z] = OFFSETS[face];
    Pos {
        x: pos.x + x,
        y: pos.y + y,
        z: pos.z + z,
    }
}

fn selector(mask: u8) -> String {
    PROPS
        .iter()
        .enumerate()
        .map(|(i, p)| format!("{p}={}", mask & (1 << i) != 0))
        .collect::<Vec<_>>()
        .join(",")
}

fn mask(content: Content, state: u32) -> Option<u8> {
    let s = content.describe_state(state)?;
    let p = s
        .strip_prefix("create_new_age:lamp_post[")?
        .strip_suffix(']')?;
    Some(PROPS.iter().enumerate().fold(0, |m, (i, key)| {
        if p.split(',').any(|v| v.strip_prefix(key) == Some("=true")) {
            m | 1 << i
        } else {
            m
        }
    }))
}

fn shape(mask: u8) -> Vec<ShapeBox> {
    let mut result = vec![ShapeBox {
        min: [6, 0, 6],
        max: [10, 16, 10],
    }];
    if mask & 2 != 0 {
        result.push(ShapeBox {
            min: [5, 14, 5],
            max: [11, 16, 11],
        });
    }
    if mask & 60 != 0 {
        result.push(ShapeBox {
            min: [5, 5, 5],
            max: [11, 11, 11],
        });
    } else if mask & 1 != 0 {
        result.push(ShapeBox {
            min: [5, 0, 5],
            max: [11, 11, 11],
        });
    }
    for (i, (min, max)) in [
        ([6, 6, 0], [10, 10, 6]),
        ([6, 6, 10], [10, 10, 16]),
        ([0, 6, 6], [6, 10, 10]),
        ([10, 6, 6], [16, 10, 10]),
    ]
    .into_iter()
    .enumerate()
    {
        if mask & (1 << (i + 2)) != 0 {
            result.push(ShapeBox { min, max });
        }
    }
    result
}

fn model_mask(mask: u8) -> u8 {
    if mask & 60 != 0 { mask & !1 } else { mask }
}

pub fn register(
    content: Content,
    registry: &mut Registry<'_>,
    placement: Place,
) -> Result<(), RegistrationError> {
    let masks: Vec<_> = std::iter::once(3)
        .chain((0..64).filter(|&m| m != 3))
        .collect();
    let properties: Vec<_> = masks.iter().map(|&m| selector(m)).collect();
    let models: Vec<_> = masks
        .iter()
        .map(|&m| format!("create_new_age:block/lamp_post/native_{}", model_mask(m)))
        .collect();
    let shapes: Vec<_> = masks.iter().map(|&m| shape(m)).collect();
    let states: Vec<_> = (0..64)
        .map(|i| State {
            properties: &properties[i],
            physical: "minecraft:iron_bars",
            model: &models[i],
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape: &shapes[i],
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Lamp Post",
            entity: "",
            item_model: "create_new_age:item/lamp_post",
            states: &states,
        },
        Some(placement),
    )?;
    // Create SharedProperties.softMetal is GOLD_BLOCK; New Age overrides sound to netherite.
    content.set_block_material(
        registry,
        ID,
        &BlockMaterial {
            template: "minecraft:gold_block",
            hardness: None,
            map_color: Some("color_gray"),
        },
    )
}

fn adjacent(content: Content, world: World<'_>, pos: Pos) -> [Option<u8>; 6] {
    adjacent_states(world, pos).map(|s| mask(content, s))
}

fn adjacent_states(world: World<'_>, pos: Pos) -> [u32; 6] {
    let positions = std::array::from_fn::<_, 6, _>(|i| neighbor(pos, i));
    let mut states = [content::UNLOADED_STATE; 6];
    world.read(&positions, &mut states);
    states
}

fn compute(neighbors: [Option<u8>; 6], placed_face: Option<u8>) -> u8 {
    let mut result = 0;
    for (i, n) in neighbors.into_iter().enumerate() {
        let enabled = if i < 2 {
            n.is_none()
        } else {
            n.is_some_and(|m| match placed_face {
                Some(f) => usize::from(f) == (i ^ 1),
                None => m & (1 << (i ^ 1)) != 0,
            })
        };
        if enabled {
            result |= 1 << i;
        }
    }
    result
}

fn state(content: Content, mask: u8) -> Option<u32> {
    content.state(&format!("{ID}[{}]", selector(mask)))
}

pub fn is_post(content: Content, state: u32) -> bool {
    mask(content, state).is_some()
}

pub fn place(content: Content, context: Placement<'_>) -> Option<u32> {
    state(
        content,
        compute(
            adjacent(content, context.world, context.position),
            // Pumpkin's placement_target supplies the face toward the
            // clicked support, opposite to Java's clicked-face convention.
            Some(context.face ^ 1),
        ),
    )
}

// Vanilla notifies the old neighbor synchronously after placement. The host
// queues notifications instead; propagate the newly placed arm before running
// any reciprocal recomputation, which could otherwise erase the initial arm.
pub fn placed(content: Content, world: World<'_>, event: &ContentEvent) {
    if event.reason != content::STATE_CHANGED || is_post(content, event.previous) {
        return;
    }
    let Some(placed_mask) = mask(content, event.state) else {
        return;
    };
    let mut actual = [content::UNLOADED_STATE];
    if !world.read(&[event.position], &mut actual) || actual[0] != event.state {
        return;
    }
    for (i, s) in adjacent_states(world, event.position)
        .into_iter()
        .enumerate()
        .skip(2)
    {
        if placed_mask & (1 << i) == 0 {
            continue;
        }
        let Some(peer) = mask(content, s) else {
            continue;
        };
        let Some(next) = state(content, peer | (1 << (i ^ 1))) else {
            continue;
        };
        if next != s {
            world.write(&[BlockUpdate {
                position: neighbor(event.position, i),
                state: next,
                flags: content::UPDATE_ALL,
            }]);
        }
    }
}

pub fn update(content: Content, world: World<'_>, event: &ContentEvent) {
    if !matches!(event.reason, content::NEIGHBOR_CHANGED | content::LOADED) {
        return;
    }
    if !is_post(content, event.state) {
        return;
    }
    let mut current = [content::UNLOADED_STATE];
    if !world.read(&[event.position], &mut current) {
        return;
    }
    let Some(previous) = mask(content, current[0]) else {
        return;
    };
    let adjacent = adjacent_states(world, event.position);
    let mut next_mask = compute(adjacent.map(|s| mask(content, s)), None);
    // An unloaded neighbor is unknown, not air. Preserve that saved arm/cap.
    for (i, s) in adjacent.into_iter().enumerate() {
        if s == content::UNLOADED_STATE {
            next_mask = (next_mask & !(1 << i)) | (previous & (1 << i));
        }
    }
    let Some(next) = state(content, next_mask) else {
        return;
    };
    if next != current[0] {
        world.write(&[BlockUpdate {
            position: event.position,
            state: next,
            flags: content::UPDATE_ALL,
        }]);
    }
}

pub fn wrench(content: Content, world: World<'_>, pos: Pos, current: u32, face: u8) -> bool {
    if !(2..6).contains(&face) {
        return false;
    }
    let Some(m) = mask(content, current) else {
        return false;
    };
    let Some(peer) = adjacent(content, world, pos)[usize::from(face)] else {
        return false;
    };
    let Some(next) = state(content, m ^ (1 << face)) else {
        return false;
    };
    let reciprocal = 1 << (face ^ 1);
    let peer_mask = if m & (1 << face) == 0 {
        peer | reciprocal
    } else {
        peer & !reciprocal
    };
    let Some(peer_next) = state(content, peer_mask) else {
        return false;
    };
    world.write(&[
        BlockUpdate {
            position: pos,
            state: next,
            flags: content::UPDATE_ALL,
        },
        BlockUpdate {
            position: neighbor(pos, usize::from(face)),
            state: peer_next,
            flags: content::UPDATE_ALL,
        },
    ]) == 2
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn caps_and_reciprocal_arms() {
        assert_eq!(compute([None; 6], None), 3);
        let mut neighbors = [None; 6];
        neighbors[0] = Some(3);
        neighbors[2] = Some(3 | 8);
        neighbors[4] = Some(3);
        assert_eq!(compute(neighbors, None), 2 | 4);
        assert_eq!(compute(neighbors, Some(5)), 2 | 16);
        assert_eq!(shape(3).len(), 3);
        assert_eq!(shape(63).len(), 7);
        assert_eq!(model_mask(63), 62);
    }
}
