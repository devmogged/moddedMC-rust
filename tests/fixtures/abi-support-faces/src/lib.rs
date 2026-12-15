//! Independent live-world support geometry and CENTER checks.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::{self, Block, BlockUpdate, CollisionBox, Content, State, WorldExtension},
};
use std::sync::OnceLock;

static API: OnceLock<Content> = OnceLock::new();
static SHAPES: OnceLock<content::SelectionShape> = OnceLock::new();

fn pos(x: i32) -> Pos {
    Pos { x, y: 150, z: 0 }
}

fn cube(height: f64) -> CollisionBox {
    CollisionBox {
        min: [0., 0., 0.],
        max: [1., height, 1.],
    }
}

struct Fixture;
impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let api = content::require()?;
        api.require_extension(WorldExtension::SupportFaces)?;
        let _ = SHAPES.set(content::require_selection_shape()?);
        let _ = API.set(api);
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let api = *API.get().unwrap();
        api.add_block(
            reg,
            &Block {
                id: "abi_support:farmland",
                display_name: "Support fixture",
                entity: "",
                item_model: "minecraft:block/farmland",
                states: &[State {
                    properties: "",
                    physical: "minecraft:farmland[moisture=0]",
                    model: "minecraft:block/farmland",
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0., 0., 0., 1.],
                    shape: &[],
                }],
            },
            None,
        )?;
        reg.add_command("abi_support_check", "Check live support faces", 0)?;
        reg.add_command("abi_support_open", "Check open shulker support", 1)?;
        reg.add_command("abi_support_closed", "Check closed shulker support", 2)
    }

    fn command(&self, tag: u64, cmd: Command<'_>) -> i32 {
        let api = *API.get().unwrap();
        let Some(world) = api.command_world(&cmd) else {
            return 0;
        };
        if tag == 1 || tag == 2 {
            let open = tag == 1;
            let passed = (0..6).all(|face| {
                let geometry = match (open, face) {
                    (true, 1) => Vec::new(),
                    (true, 2..=5) => vec![cube(1. / 16.)],
                    _ => vec![cube(1.)],
                };
                let expected = !open || face == 0;
                let actual = world.support_face_shape(pos(5), face);
                let center = world.center_support(pos(5), face);
                let guarded = world.can_support_center(pos(5), face);
                let ok = actual == Some(geometry.clone())
                    && center == Some(expected)
                    && guarded == Some(expected);
                if !ok {
                    moddedmc_api::error(&format!(
                        "abi_support shulker mismatch open={open} face={face}: expected {geometry:?}/{expected}, got {actual:?}/{center:?}/{guarded:?}"
                    ));
                }
                ok
            });
            moddedmc_api::info(&format!("abi_support shulker open={open} passed={passed}"));
            return i32::from(passed);
        }
        // Exact 26.3 Java oracle: stone, farmland, one snow layer, bottom slab,
        // and a native block using the farmland physical template.
        let checks = [
            (0, 63, 63, 1.),
            (1, 61, 1, 15. / 16.),
            (2, 1, 1, 2. / 16.),
            (3, 1, 1, 0.5),
            (4, 61, 1, 15. / 16.),
        ];
        let mut passed = true;
        for (x, center, full, height) in checks {
            let p = pos(x);
            for face in 0..6 {
                let expected = center & (1 << face) != 0;
                let face_boxes = match face {
                    0 => vec![cube(1.)],
                    1 if height != 1. => Vec::new(),
                    1 => vec![cube(1.)],
                    _ => vec![cube(height)],
                };
                let center = world.center_support(p, face);
                let guarded = world.can_support_center(p, face);
                let sturdy = world.face_sturdy(p, face);
                let actual = world.support_face_shape(p, face);
                let ok = center == Some(expected)
                    && guarded == Some(expected)
                    && sturdy == (full & (1 << face) != 0)
                    && actual == Some(face_boxes.clone());
                if !ok {
                    moddedmc_api::error(&format!(
                        "abi_support mismatch x={x} face={face}: expected {face_boxes:?}/{expected}, got {actual:?}/{center:?}/{guarded:?}/full={sturdy}"
                    ));
                }
                passed &= ok;
            }
        }
        // Vanilla closed north-facing fence gate: support reaches above the
        // block and is not its collision box. Its bottom-center tag is guarded.
        for face in 0..6 {
            let expected = match face {
                1 => vec![CollisionBox {
                    min: [0., 0., 0.375],
                    max: [1., 1., 0.625],
                }],
                4 | 5 => vec![CollisionBox {
                    min: [0., 0.3125, 0.375],
                    max: [1., 1.5, 0.625],
                }],
                _ => Vec::new(),
            };
            let actual = world.support_face_shape(pos(6), face);
            let center = world.center_support(pos(6), face);
            let guarded = world.can_support_center(pos(6), face);
            let ok = actual == Some(expected.clone())
                && center == Some(face == 1)
                && guarded == Some(face == 1)
                && !world.face_sturdy(pos(6), face);
            if !ok {
                moddedmc_api::error(&format!(
                    "abi_support gate mismatch face={face}: expected {expected:?}, got {actual:?}/{center:?}/{guarded:?}"
                ));
            }
            passed &= ok;
        }
        // A snow layer has no collision and a wet top slab has no selectable
        // water box below it. The native farmland inherits its template.
        let shapes = *SHAPES.get().unwrap();
        let wet = Pos { x: 4, y: 149, z: 1 };
        let distant = pos(20_000);
        passed &= shapes.read(world, distant).is_none()
            && shapes.read(world, Pos { y: 151, ..pos(0) }) == Some(Vec::new())
            && shapes.read(world, pos(2)) == Some(vec![cube(2. / 16.)])
            && shapes.read(world, pos(4)) == Some(vec![cube(15. / 16.)])
            && shapes.read(world, wet)
                == Some(vec![CollisionBox {
                    min: [0., 0.5, 0.],
                    max: [1.; 3],
                }]);
        passed &= world.center_support(distant, 1).is_none()
            && world.can_support_center(distant, 1).is_none()
            && world.support_face_shape(distant, 1).is_none()
            && world.center_support(pos(0), 6).is_none()
            && world.can_support_center(pos(0), 6).is_none()
            && world.support_face_shape(pos(0), 6).is_none()
            && world.collision_shape(pos(2)) == Some(Vec::new());
        if passed {
            let state = api.state("minecraft:gold_block").unwrap();
            passed &= world.write(&[BlockUpdate {
                position: Pos { x: 0, y: 150, z: 2 },
                state,
                flags: content::UPDATE_ALL,
            }]) == 1;
        }
        moddedmc_api::info(&format!("abi_support checks passed={passed}"));
        cmd.reply(if passed {
            "Support faces verified"
        } else {
            "Support face mismatch"
        });
        i32::from(passed)
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_support");
