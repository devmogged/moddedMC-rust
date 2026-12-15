//! Exercise the host contract with mod-defined directional and supported blocks.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry, block_physics,
    content::{
        self, Block, CollisionBox, NeighborShape, ShapeBox, State, World, WorldExtension, placement,
    },
    weathering_copper,
};

const IDS: [&str; 8] = [
    "abi_placement:half",
    "abi_placement:exposed",
    "abi_placement:weathered",
    "abi_placement:oxidized",
    "abi_placement:waxed",
    "abi_placement:waxed_exposed",
    "abi_placement:waxed_weathered",
    "abi_placement:waxed_oxidized",
];
const TYPES: [&str; 5] = ["north", "south", "west", "east", "double"];
const SHAPES: [ShapeBox; 5] = [
    ShapeBox {
        min: [0, 0, 8],
        max: [16, 16, 16],
    },
    ShapeBox {
        min: [0, 0, 0],
        max: [16, 16, 8],
    },
    ShapeBox {
        min: [8, 0, 0],
        max: [16, 16, 16],
    },
    ShapeBox {
        min: [0, 0, 0],
        max: [8, 16, 16],
    },
    ShapeBox {
        min: [0, 0, 0],
        max: [16, 16, 16],
    },
];
const SUPPORT: [u8; 5] = [1 << 3, 1 << 2, 1 << 5, 1 << 4, 255];
const FACES: [u8; 4] = [2, 3, 4, 5];
const SUPPORTED: &str = "abi_placement:supported";
const ATTACHED: &str = "abi_placement:supported[attached=true]";

fn survives(world: World<'_>, pos: Pos, state: u32) -> bool {
    let Ok(api) = content::require() else {
        return true;
    };
    if api.state(ATTACHED) != Some(state) {
        return true;
    }
    let mut below = [0];
    world.read(
        &[Pos {
            y: pos.y - 1,
            ..pos
        }],
        &mut below,
    ) && api.state("minecraft:stone") == Some(below[0])
}

fn neighbor_shape(query: NeighborShape<'_>) -> Option<u32> {
    let api = content::require().ok()?;
    let mut live_neighbor = [0];
    if api.state(ATTACHED) == Some(query.state)
        && query.direction == 5
        && query.neighbor_position
            == (Pos {
                x: query.position.x + 1,
                ..query.position
            })
        && api.state("minecraft:glass") == Some(query.neighbor_state)
        && query
            .world
            .read(&[query.neighbor_position], &mut live_neighbor)
        && live_neighbor[0] == query.neighbor_state
    {
        return api.state("minecraft:air");
    }
    None
}

fn selector(id: &str, ty: usize, wet: bool) -> String {
    format!("{id}[type={},waterlogged={wet}]", TYPES[ty])
}

fn family(ctx: &placement::Context<'_>) -> Option<&'static str> {
    let api = content::require().ok()?;
    IDS.into_iter()
        .find(|id| api.state(&selector(id, 0, false)) == Some(ctx.hit.default_state))
}

fn direction(hit: &moddedmc_api::abi::PlacementContext) -> usize {
    if let Some(index) = FACES.iter().position(|&face| face == hit.clicked_face) {
        return index;
    }
    // Nearest horizontal direction opposite the center-to-hit vector, with
    // Java's fromYRot tie handling. Both vertical faces use the same rule.
    let x = f64::from(hit.hit[0]) - 0.5;
    let z = f64::from(hit.hit[2]) - 0.5;
    let rotation = (-x.atan2(z).to_degrees() / 90.0 + 0.5).floor() as i32;
    [0, 3, 1, 2][rotation.rem_euclid(4) as usize]
}

fn replace(ctx: placement::Context<'_>) -> bool {
    let Some(id) = family(&ctx) else { return false };
    let Ok(api) = content::require() else {
        return false;
    };
    let Some(index) = (0..4).find(|&index| {
        [false, true]
            .into_iter()
            .any(|wet| api.state(&selector(id, index, wet)) == Some(ctx.hit.existing_state))
    }) else {
        return false;
    };
    if ctx.hit.position == ctx.hit.clicked_position {
        ctx.hit.clicked_face == FACES[index] && direction(&ctx.hit) == index
    } else {
        ctx.hit.clicked_face != FACES[index]
    }
}

fn select(ctx: placement::Context<'_>) -> Option<u32> {
    let api = content::require().ok()?;
    if api.state(SUPPORTED) == Some(ctx.hit.default_state) {
        return api.state(ATTACHED);
    }
    let id = family(&ctx)?;
    // Exercise explicit veto independently of the normal merge rules.
    if ctx.hit.sneak {
        return None;
    }
    if ctx.hit.replacing_same {
        api.state(&selector(id, 4, false))
    } else {
        api.state(&selector(id, direction(&ctx.hit), ctx.hit.water_source))
    }
}

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        placement::require()?;
        block_physics::require_state_landing()?;
        weathering_copper::require()?;
        let api = content::require()?;
        api.require_can_survive()?;
        api.require_neighbor_shape()?;
        for extension in [
            WorldExtension::CollisionShape,
            WorldExtension::FaceSturdy,
            WorldExtension::FluidId,
        ] {
            api.require_extension(extension)?;
        }
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let api = content::require().unwrap();
        let placement = placement::require().unwrap();
        for id in IDS {
            let props: Vec<_> = (0..5)
                .flat_map(|ty| {
                    [false, true].map(move |wet| format!("type={},waterlogged={wet}", TYPES[ty]))
                })
                .collect();
            let states: Vec<_> = props
                .iter()
                .enumerate()
                .map(|(i, properties)| {
                    let ty = i / 2;
                    let wet = i % 2 == 1;
                    let physical = match (ty == 4, wet) {
                        (false, false) => "minecraft:stone_slab[type=bottom,waterlogged=false]",
                        (false, true) => "minecraft:stone_slab[type=bottom,waterlogged=true]",
                        (true, false) => "minecraft:stone_slab[type=double,waterlogged=false]",
                        (true, true) => "minecraft:stone_slab[type=double,waterlogged=true]",
                    };
                    State {
                        properties,
                        physical,
                        model: "minecraft:block/stone",
                        rotating_model: "",
                        x: 0,
                        y: 0,
                        orientation: [0., 0., 0., 1.],
                        shape: std::slice::from_ref(&SHAPES[ty]),
                    }
                })
                .collect();
            api.add_block(
                reg,
                &Block {
                    id,
                    display_name: "Directional fixture",
                    entity: "",
                    item_model: "minecraft:item/stone",
                    states: &states,
                },
                None,
            )?;
            placement.set(reg, id, select, replace, true)?;
            for (ty, support) in SUPPORT.into_iter().enumerate() {
                for wet in [false, true] {
                    let state = selector(id, ty, wet);
                    placement.set_face_support(reg, &state, support)?;
                    placement.set_water_fill(reg, &state, ty != 4 && !wet)?;
                }
            }
        }
        let landing = block_physics::require_state_landing().unwrap();
        let double = selector(IDS[0], 4, false);
        for (distance, damage) in [(-0.1, 1.0), (1.0, f32::NAN)] {
            assert_eq!(
                landing.set(reg, &double, distance, damage),
                Err(RegistrationError::InvalidDefinition)
            );
        }
        landing.set(reg, &double, 0.5, 1.0)?;
        landing.set(reg, &selector(IDS[1], 4, false), 1.0, 0.5)?;
        assert_eq!(
            landing.set(reg, &double, 1.0, 0.5),
            Err(RegistrationError::DuplicateId)
        );
        assert_eq!(
            placement.set_face_support(reg, &selector(IDS[0], 0, false), 0),
            Err(RegistrationError::DuplicateId)
        );
        assert_eq!(
            placement.set_water_fill(reg, "minecraft:stone", true),
            Err(RegistrationError::InvalidDefinition)
        );
        let states = ["attached=false", "attached=true"].map(|properties| State {
            properties,
            physical: "minecraft:stone",
            model: "minecraft:block/stone",
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape: &[],
        });
        api.add_block(
            reg,
            &Block {
                id: SUPPORTED,
                display_name: "Supported fixture",
                entity: "",
                item_model: "minecraft:item/stone",
                states: &states,
            },
            None,
        )?;
        placement.set(reg, SUPPORTED, select, replace, false)?;
        api.on_can_survive(reg, survives)?;
        api.on_neighbor_shape(reg, neighbor_shape)?;
        weathering_copper::require().unwrap().register(reg, IDS)?;
        reg.add_command(
            "abi_placement_shapes",
            "Verify directional collision and full faces",
            0,
        )
    }

    fn command(&self, _: u64, command: Command<'_>) -> i32 {
        let passed = content::require()
            .ok()
            .and_then(|api| api.command_world(&command))
            .is_some_and(|world| {
                SHAPES.into_iter().enumerate().all(|(ty, shape)| {
                    let pos = Pos {
                        x: 1025 + ty as i32,
                        y: 105,
                        z: 1030,
                    };
                    let expected = CollisionBox {
                        min: shape.min.map(|n| f64::from(n) / 16.),
                        max: shape.max.map(|n| f64::from(n) / 16.),
                    };
                    world.collision_shape(pos).as_deref() == Some(&[expected])
                        && (0..6).all(|face| {
                            world.face_sturdy(pos, face) == (SUPPORT[ty] & (1 << face) != 0)
                        })
                })
            });
        moddedmc_api::info(&format!("abi placement shapes passed={passed}"));
        i32::from(passed)
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_placement");
