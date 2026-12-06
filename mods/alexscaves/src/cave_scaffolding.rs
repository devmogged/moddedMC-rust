use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{CollisionBox, CollisionContext, UNLOADED_STATE},
    block_physics::BlockPhysics,
    content::{Content, World, placement},
    tags,
};

use crate::{
    CONTENT,
    galena::{Material, register_block, whole_block},
    neodymium::relative,
};

const MAX_DISTANCE: u8 = 12;
const SCAFFOLDS: [(&str, &str); 2] = [
    ("metal_scaffolding", "Metal Scaffolding"),
    ("rusty_scaffolding", "Rusty Scaffolding"),
];

const FULL: CollisionBox = CollisionBox {
    min: [0.0; 3],
    max: [1.0; 3],
};
const BASE: CollisionBox = CollisionBox {
    max: [1.0, 0.125, 1.0],
    ..FULL
};
const PLATFORM: [CollisionBox; 5] = [
    CollisionBox {
        min: [0.0, 0.875, 0.0],
        max: [1.0, 1.0, 1.0],
    },
    CollisionBox {
        min: [0.0, 0.0, 0.0],
        max: [0.125, 1.0, 0.125],
    },
    CollisionBox {
        min: [0.875, 0.0, 0.0],
        max: [1.0, 1.0, 0.125],
    },
    CollisionBox {
        min: [0.0, 0.0, 0.875],
        max: [0.125, 1.0, 1.0],
    },
    CollisionBox {
        min: [0.875, 0.0, 0.875],
        max: [1.0, 1.0, 1.0],
    },
];

fn properties(distance: u8, bottom: bool, liquid: u8) -> String {
    format!("bottom={bottom},distance={distance},liquid_logged={liquid}")
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let place = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (path, label) in SCAFFOLDS {
        let id = format!("alexscaves:{path}");
        let mut variants = Vec::with_capacity(78);
        for distance in (0..=MAX_DISTANCE).rev() {
            for bottom in [false, true] {
                let model = if bottom {
                    format!("{path}_bottom")
                } else {
                    path.to_owned()
                };
                for liquid in 0..=2 {
                    let physical = format!(
                        "minecraft:scaffolding[bottom={bottom},distance={},waterlogged={}]",
                        distance.min(7),
                        liquid == 1
                    );
                    variants.push(
                        whole_block(&model, &physical)
                            .with_properties(properties(distance, bottom, liquid)),
                    );
                }
            }
        }
        register_block(
            content,
            physics,
            registry,
            (path, label),
            &variants,
            None,
            Material {
                template: "minecraft:scaffolding",
                hardness: 5.0,
                blast_resistance: 15.0,
                map_color: Some("metal"),
                sound_from: "minecraft:iron_block",
                tool_required: true,
            },
        )?;
        content.set_block_entityless(registry, &id)?;
        place.set(registry, &id, crate::native_place, crate::can_replace, true)?;
        for variant in variants {
            let selector = format!("{id}[{}]", variant.properties);
            content.set_state_shapes(registry, &selector, &PLATFORM, &[FULL], Some(collision))?;
            place.set_water_fill(registry, &selector, true)?;
        }
    }
    Ok(())
}

fn describe(state: u32) -> Option<(String, String)> {
    let value = CONTENT.get()?.describe_state(state)?;
    let (id, props) = value.strip_suffix(']')?.split_once('[')?;
    Some((id.to_owned(), props.to_owned()))
}

fn matches_scaffold(id: &str) -> bool {
    matches!(
        id,
        "alexscaves:metal_scaffolding" | "alexscaves:rusty_scaffolding"
    )
}

fn read(world: World<'_>, pos: Pos) -> Option<(String, String)> {
    let mut state = [UNLOADED_STATE];
    world.read(&[pos], &mut state);
    describe(state[0])
}

fn is_scaffold(props: &(String, String)) -> bool {
    matches_scaffold(&props.0) || props.0 == "minecraft:scaffolding"
}

fn distance(props: &str) -> Option<u8> {
    props
        .split(',')
        .find_map(|prop| prop.strip_prefix("distance=")?.parse().ok())
}

fn distance_at(world: World<'_>, pos: Pos) -> u8 {
    let below = relative(pos, 0);
    let below_state = read(world, below);
    let below_scaffold = below_state.as_ref().filter(|state| is_scaffold(state));
    if below_scaffold.is_none() {
        let tagged = below_state.as_ref().is_some_and(|(id, _)| {
            tags::require().is_ok_and(|tags| tags.contains("block", "alexscaves:scaffolding", id))
        });
        if tagged || world.face_sturdy(below, 1) {
            return 0;
        }
    }
    [2, 3, 4, 5]
        .into_iter()
        .filter_map(|face| {
            let (_, props) = read(world, relative(pos, face)).filter(is_scaffold)?;
            distance(&props)?.checked_add(1)
        })
        .chain(below_scaffold.and_then(|(_, props)| distance(props)))
        .min()
        .unwrap_or(MAX_DISTANCE)
        .min(MAX_DISTANCE)
}

pub(crate) fn select(context: &placement::Context<'_>) -> Option<u32> {
    let (id, _) = describe(context.hit.default_state)?;
    if !matches_scaffold(&id) {
        return None;
    }
    let world = context.world;
    let pos = context.hit.position;
    let dist = distance_at(world, pos);
    if dist >= MAX_DISTANCE {
        return Some(UNLOADED_STATE);
    }
    let bottom = dist > 0 && !read(world, relative(pos, 0)).is_some_and(|(below, _)| below == id);
    let liquid = u8::from(context.hit.water_source);
    CONTENT
        .get()?
        .state(&format!("{id}[{}]", properties(dist, bottom, liquid)))
}

unsafe extern "C" fn collision(
    context: *const CollisionContext,
    out: *mut CollisionBox,
    capacity: usize,
) -> usize {
    // SAFETY: the host supplies a callback-scoped context and box buffer.
    let Some(context) = (unsafe { context.as_ref() }) else {
        return usize::MAX;
    };
    if context.entity.is_null() {
        return usize::MAX;
    }
    let y = f64::from(context.position.y);
    if context.feet_y > y + 1.0 - 1.0e-5 && !context.sneaking {
        return usize::MAX;
    }
    let has_base = describe(context.state).is_some_and(|(_, props)| {
        props.contains("bottom=true") && distance(&props).is_some_and(|distance| distance != 0)
    });
    if has_base && context.feet_y > y - 1.0e-5 {
        if capacity == 0 || out.is_null() {
            return usize::MAX;
        }
        // SAFETY: at least one output slot was supplied by the host.
        unsafe { out.write(BASE) };
        return 1;
    }
    0
}
