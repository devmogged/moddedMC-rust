use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{CollisionBox, UNLOADED_STATE},
    block_physics::BlockPhysics,
    content::{Content, NeighborShape, World, placement},
};

use crate::{
    CONTENT,
    galena::{Material, register_passive_block, whole_block},
    neodymium::{FACES, relative},
};

const ID: &str = "alexscaves:tube_worm";
const TUBE: &str = "tube_worm";
const STRAIGHT: CollisionBox = crate::release_block_shapes::TUBE_STRAIGHT;

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Straight,
    Turn,
    Elbow,
}

const SHAPES: [(Shape, &str, &str); 3] = [
    (Shape::Straight, "straight", TUBE),
    (Shape::Turn, "turn", "tube_worm_turn"),
    (Shape::Elbow, "elbow", "tube_worm_elbow"),
];

#[derive(Clone, Copy)]
struct Tube {
    face: usize,
    shape: Shape,
    wet: bool,
}

impl Tube {
    fn properties(self) -> String {
        let shape = SHAPES
            .iter()
            .find(|entry| entry.0 == self.shape)
            .map_or("straight", |entry| entry.1);
        format!(
            "facing={},type={shape},waterlogged={}",
            FACES[self.face].0, self.wet
        )
    }

    fn state(self) -> Option<u32> {
        CONTENT
            .get()?
            .state(&format!("{ID}[{}]", self.properties()))
    }

    fn from_state(state: u32) -> Option<Self> {
        let description = CONTENT.get()?.describe_state(state)?;
        let mut parts = description
            .strip_prefix("alexscaves:tube_worm[")?
            .strip_suffix(']')?
            .split(',');
        let face = parts.next()?.strip_prefix("facing=")?;
        let domain = parts.next()?.strip_prefix("type=")?;
        let wet = parts.next()?.strip_prefix("waterlogged=")?.parse().ok()?;
        Some(Self {
            face: FACES.iter().position(|&(name, ..)| name == face)?,
            shape: SHAPES.iter().find(|entry| entry.1 == domain)?.0,
            wet,
        })
    }

    fn read(world: World<'_>, pos: Pos) -> Option<Self> {
        let mut state = [UNLOADED_STATE];
        world.read(&[pos], &mut state);
        Self::from_state(state[0])
    }

    fn supported(self, world: World<'_>, pos: Pos) -> bool {
        let below = relative(pos, 0);
        if world.center_support(below, 1) == Some(true) {
            return true;
        }
        if self.shape != Shape::Elbow {
            return false;
        }
        let backing = relative(pos, self.face);
        world.center_support(backing, (self.face ^ 1) as u8) == Some(true)
            || Self::read(world, backing).is_some()
    }

    fn shape_boxes(self) -> Vec<CollisionBox> {
        if self.shape == Shape::Straight {
            return vec![STRAIGHT];
        }
        let (_, direction, _, _) = FACES[self.face];
        let turn = match (direction[0], direction[2]) {
            (0, -1) => crate::release_block_shapes::TUBE_TURN_NORTH,
            (1, 0) => crate::release_block_shapes::TUBE_TURN_EAST,
            (0, 1) => crate::release_block_shapes::TUBE_TURN_SOUTH,
            (-1, 0) => crate::release_block_shapes::TUBE_TURN_WEST,
            _ => CollisionBox {
                min: [
                    if direction[0] < 0 { 0.0 } else { 0.25 },
                    0.0,
                    if direction[2] < 0 { 0.0 } else { 0.25 },
                ],
                max: [
                    if direction[0] > 0 { 1.0 } else { 0.75 },
                    0.5,
                    if direction[2] > 0 { 1.0 } else { 0.75 },
                ],
            },
        };
        if self.shape == Shape::Turn {
            vec![turn]
        } else {
            vec![turn, STRAIGHT]
        }
    }
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    const TEMPLATE: &str = "minecraft:amethyst_cluster";
    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let mut variants = Vec::with_capacity(24);
    let mut shapes = Vec::with_capacity(24);
    for (shape, _, model) in SHAPES {
        for (face, y) in [(2, 0), (5, 90), (3, 180), (4, 270)] {
            for wet in [false, true] {
                let tube = Tube { face, shape, wet };
                let physical = format!("{TEMPLATE}[facing=up,waterlogged={wet}]");
                let mut variant = whole_block(model, &physical).with_properties(tube.properties());
                variant.y = if shape == Shape::Straight { 0 } else { y };
                variants.push(variant);
                shapes.push(tube.shape_boxes());
            }
        }
    }
    register_passive_block(
        content,
        physics,
        registry,
        (TUBE, "Tube Worm"),
        &variants,
        None,
        Material {
            template: TEMPLATE,
            hardness: 2.0,
            blast_resistance: 2.0,
            map_color: Some("snow"),
            sound_from: "minecraft:bone_block",
            tool_required: true,
        },
    )?;
    content.set_block_entityless(registry, ID)?;
    placement.set(registry, ID, crate::native_place, crate::can_replace, true)?;
    for (variant, shape) in variants.iter().zip(shapes) {
        let key = format!("{ID}[{}]", variant.properties);
        content.set_state_shapes(registry, &key, &shape, &shape, None)?;
        placement.set_water_fill(registry, &key, true)?;
    }
    Ok(())
}

pub(crate) fn select(context: &placement::Context<'_>) -> Option<u32> {
    let mut tube = Tube::from_state(context.hit.default_state)?;
    let face = usize::from(context.hit.clicked_face);
    let world = context.world;
    let pos = context.hit.position;
    let backing = relative(pos, face ^ 1);
    if let Some(neighbor) = Tube::read(world, backing) {
        let blocked = match neighbor.shape {
            Shape::Straight => Tube::read(world, relative(backing, 1)).is_some(),
            Shape::Elbow => face != 1,
            Shape::Turn => face != neighbor.face,
        };
        if blocked {
            return Some(UNLOADED_STATE);
        }
    }
    if face >= 2 {
        tube.shape = Shape::Elbow;
        tube.face = face ^ 1;
    }
    tube.wet = context.hit.water_source;
    if tube.supported(world, pos) {
        tube.state()
    } else {
        Some(UNLOADED_STATE)
    }
}

pub(crate) fn survives(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    Some(Tube::from_state(state)?.supported(world, pos))
}

pub(crate) fn update_shape(query: &NeighborShape<'_>) -> Option<u32> {
    let mut tube = Tube::from_state(query.state)?;
    let world = query.world;
    let pos = query.position;
    if !tube.supported(world, pos) {
        return CONTENT.get()?.state(if tube.wet {
            "minecraft:water[level=0]"
        } else {
            "minecraft:air"
        });
    }
    let direction = usize::from(query.direction);
    if direction < 2
        || tube.shape != Shape::Straight
        || Tube::read(world, relative(pos, 1)).is_some()
        || Tube::from_state(query.neighbor_state).is_none()
    {
        return None;
    }
    tube.face = direction;
    tube.shape = if world.center_support(relative(pos, 0), 1) == Some(true) {
        Shape::Turn
    } else {
        Shape::Elbow
    };
    tube.state()
}

#[cfg(test)]
mod released_geometry_tests {
    use super::*;

    #[test]
    fn released_tube_boxes_keep_every_existing_route_and_order() {
        let old_straight = CollisionBox {
            min: [0.25, 0.0, 0.25],
            max: [0.75, 1.0, 0.75],
        };
        for (face, &(_, direction, _, _)) in FACES.iter().enumerate() {
            let old_turn = CollisionBox {
                min: [
                    if direction[0] < 0 { 0.0 } else { 0.25 },
                    0.0,
                    if direction[2] < 0 { 0.0 } else { 0.25 },
                ],
                max: [
                    if direction[0] > 0 { 1.0 } else { 0.75 },
                    0.5,
                    if direction[2] > 0 { 1.0 } else { 0.75 },
                ],
            };
            for shape in [Shape::Straight, Shape::Turn, Shape::Elbow] {
                let old = match shape {
                    Shape::Straight => vec![old_straight],
                    Shape::Turn => vec![old_turn],
                    Shape::Elbow => vec![old_turn, old_straight],
                };
                let actual = Tube {
                    face,
                    shape,
                    wet: false,
                }
                .shape_boxes();
                assert_eq!(actual.len(), old.len());
                for (now, expected) in actual.iter().zip(old) {
                    assert_eq!(now.min.map(f64::to_bits), expected.min.map(f64::to_bits));
                    assert_eq!(now.max.map(f64::to_bits), expected.max.map(f64::to_bits));
                }
            }
        }
    }
}
