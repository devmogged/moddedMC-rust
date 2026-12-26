//! Read-only checks for the native Beak; this fixture never registers its block.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::{self, CollisionBox, World, WorldExtension},
};

const HORIZONTAL: CollisionBox = CollisionBox {
    min: [0., 0.25, 0.],
    max: [1., 0.75, 1.],
};
const VERTICAL: CollisionBox = CollisionBox {
    min: [0., 0., 0.25],
    max: [1., 1., 0.75],
};
const FULL: CollisionBox = CollisionBox {
    min: [0.; 3],
    max: [1.; 3],
};
const FACES: [&str; 6] = ["north", "south", "east", "west", "up", "down"];

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let api = content::require()?;
        for ext in [
            WorldExtension::CollisionShape,
            WorldExtension::Outline,
            WorldExtension::ClipColliders,
        ] {
            api.require_extension(ext)?;
        }
        content::require_selection_shape().map(|_| ())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        reg.add_command(
            "am_beak_geometry_check",
            "Check the pinned native Beak's geometry",
            0,
        )
    }

    fn command(&self, _tag: u64, cmd: Command<'_>) -> i32 {
        let (Ok(api), Ok(shape)) = (content::require(), content::require_selection_shape()) else {
            return 0;
        };
        let Some(world) = api.command_world(&cmd) else {
            return 0;
        };
        let mut control_checks = 0;
        for (z, id, expected) in [
            (1025, "minecraft:stone", &[FULL][..]),
            (1026, "minecraft:air", &[][..]),
        ] {
            let pos = Pos { x: 1031, y: 185, z };
            let ok = state_matches(api, world, pos, id)
                && shape.read(world, pos).as_deref() == Some(expected)
                && world.collision_shape(pos).as_deref() == Some(expected)
                && ray_matches(
                    world,
                    pos,
                    0.5,
                    0.5,
                    !expected.is_empty(),
                    !expected.is_empty(),
                );
            control_checks += usize::from(ok);
            if !ok {
                moddedmc_api::info(&format!("am_beak control mismatch {id}: {pos:?}"));
            }
        }
        let mut checked = 0;
        for (index, face) in FACES.into_iter().enumerate() {
            let vertical = matches!(face, "up" | "down");
            let expected = [if vertical { VERTICAL } else { HORIZONTAL }];
            for powered in [false, true] {
                let pos = Pos {
                    x: if powered { 1034 } else { 1028 },
                    y: 185,
                    z: 1027 + 2 * i32::try_from(index).unwrap(),
                };
                let selector = format!("alexsmobs:void_worm_beak[facing={face},powered={powered}]");
                let state = state_matches(api, world, pos, &selector);
                let outline = shape.read(world, pos);
                let collision = world.collision_shape(pos);
                let rays = ray_matches(world, pos, 0.5, 0.5, true, false)
                    && ray_matches(world, pos, 0.125, 0.5, vertical, false)
                    && ray_matches(world, pos, 0.5, 0.125, !vertical, false);
                let ok = state
                    && outline.as_deref() == Some(&expected)
                    && collision.as_deref() == Some(&[])
                    && rays;
                checked += usize::from(ok);
                if !ok {
                    moddedmc_api::info(&format!(
                        "am_beak mismatch {selector}: state={state} outline={outline:?} collision={collision:?} rays={rays}"
                    ));
                }
            }
        }
        let summary = format!("am_beak geometry {checked}/12 controls {control_checks}/2");
        moddedmc_api::info(&summary);
        cmd.reply(&summary);
        i32::from(checked == 12 && control_checks == 2)
    }
}

fn state_matches(api: content::Content, world: World<'_>, pos: Pos, selector: &str) -> bool {
    let mut actual = [0];
    world.read(&[pos], &mut actual) && api.state(selector) == Some(actual[0])
}

fn ray_matches(
    world: World<'_>,
    pos: Pos,
    y_fraction: f64,
    z_fraction: f64,
    outline: bool,
    collision: bool,
) -> bool {
    let x = f64::from(pos.x);
    let y = f64::from(pos.y) + y_fraction;
    let z = f64::from(pos.z) + z_fraction;
    let from = [x - 0.5, y, z];
    let to = [x + 1.5, y, z];
    let matches = |hit: moddedmc_api::abi::OutlineHit, expected| {
        hit.hit == expected && (!expected || hit.block == pos)
    };
    world
        .outline(from, to)
        .is_some_and(|hit| matches(hit, outline))
        && world
            .clip_colliders(from, to)
            .is_some_and(|hit| matches(hit, collision))
}

moddedmc_api::export_mod!(Fixture, id = "alexs-mobs-beak-geometry");
