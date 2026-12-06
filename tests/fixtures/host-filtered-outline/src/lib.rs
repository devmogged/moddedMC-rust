use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    abi::{Pos, Vec3},
    content::{self, WorldExtension},
    entities::{self, EntitiesExtension},
    placement_presentation::{self, Cue, Update as PlacementUpdate},
    private_mesh::{self, Mesh, Quad},
};
use std::sync::Mutex;

static VIEWER: Mutex<i32> = Mutex::new(0);
static TARGET: Mutex<[f64; 3]> = Mutex::new([0.5, 150.62, 0.5]);
static TARGET_VALID: Mutex<bool> = Mutex::new(true);
static PULSE: Mutex<bool> = Mutex::new(true);
const QUAD: Quad = Quad {
    vertices: [
        [-1., -0.7, 0., 0., 1.],
        [-1., 0.7, 0., 0., 0.],
        [1., 0.7, 0., 1., 0.],
        [1., -0.7, 0., 1., 1.],
    ],
};

fn show(world: content::World<'_>, player: i32) -> bool {
    let target = *TARGET.lock().unwrap();
    let valid = *TARGET_VALID.lock().unwrap();
    let pulse = *PULSE.lock().unwrap();
    let mesh = private_mesh::require().unwrap().show(
        world,
        player,
        "abi_outline:private",
        &Mesh {
            texture: "minecraft:textures/block/white_wool.png",
            origin: target,
            color: 0xffff00ff,
            ttl: 20,
            first_person_only: true,
            quads: &[QUAD],
        },
    );
    placement_presentation::require().unwrap().show(
        world,
        player,
        "abi_outline:private",
        PlacementUpdate {
            target,
            ttl: 8,
            valid,
            cue: Cue::Triangle,
            texture: "",
            opacity: 0.75,
            pulse,
        },
    ) && mesh
}

fn tick(world: content::World<'_>, time: u64, _: &[content::ContentEvent]) {
    if time.is_multiple_of(5) {
        let viewer = VIEWER.lock().unwrap();
        if *viewer != 0 {
            let _ = show(world, *viewer);
        }
    }
}

struct Fixture;
impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::Movement)?;
        let content = content::require()?;
        content.require_extension(WorldExtension::FilteredOutline)?;
        content.require_extension(WorldExtension::Outline)?;
        private_mesh::require()?;
        placement_presentation::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        reg.add_command("abi_outline_check", "Check filtered outline", 0)?;
        reg.add_command("abi_mesh_show", "Refresh a private test mesh", 1)?;
        reg.add_command("abi_mesh_clear", "Clear a private test mesh", 2)?;
        reg.add_command("abi_mesh_expire", "Stop refreshing a private test mesh", 3)?;
        reg.add_command(
            "abi_place_retarget",
            "Retarget a private placement ghost",
            4,
        )?;
        reg.add_command(
            "abi_place_invalid",
            "Fade a placement ghost after target loss",
            5,
        )?;
        reg.add_command(
            "abi_place_sneak",
            "Fade a placement ghost while sneaking",
            6,
        )?;
        reg.add_command("abi_place_constant", "Use constant placement opacity", 7)?;
        content::require().unwrap().on_tick(reg, tick)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        if tag != 0 {
            let result = command
                .player
                .and_then(|player| {
                    player.with_entity_context(|world, entity| {
                        let viewer = entity.id();
                        let mut active = VIEWER.lock().unwrap();
                        match tag {
                            1 => {
                                *active = viewer;
                                *PULSE.lock().unwrap() = true;
                                show(world, viewer)
                            }
                            2 => {
                                *active = 0;
                                private_mesh::require().unwrap().clear(
                                    world,
                                    viewer,
                                    "abi_outline:private",
                                ) && placement_presentation::require().unwrap().clear(
                                    world,
                                    viewer,
                                    "abi_outline:private",
                                )
                            }
                            3 => {
                                *active = 0;
                                true
                            }
                            4 => {
                                *TARGET.lock().unwrap() = [4.5, 150.62, 0.5];
                                *TARGET_VALID.lock().unwrap() = true;
                                *PULSE.lock().unwrap() = true;
                                *active = viewer;
                                show(world, viewer)
                            }
                            5 => {
                                *TARGET_VALID.lock().unwrap() = false;
                                *active = viewer;
                                show(world, viewer)
                            }
                            6 => {
                                if entity.flags() & entities::ENTITY_SNEAKING == 0 {
                                    false
                                } else {
                                    *active = 0;
                                    private_mesh::require().unwrap().clear(
                                        world,
                                        viewer,
                                        "abi_outline:private",
                                    ) && placement_presentation::require().unwrap().clear(
                                        world,
                                        viewer,
                                        "abi_outline:private",
                                    )
                                }
                            }
                            7 => {
                                *PULSE.lock().unwrap() = false;
                                *TARGET_VALID.lock().unwrap() = true;
                                *active = viewer;
                                show(world, viewer)
                            }
                            _ => false,
                        }
                    })
                })
                .unwrap_or(false);
            moddedmc_api::info(&format!("private mesh command {tag} passed={result}"));
            return i32::from(result);
        }
        let passed = command.player.and_then(|player| player.with_entity_context(|world, _| {
            let ray = |from, to, tag| world.filtered_outline(from, to, tag);
            let from = [3200.5, 300.5, 3200.5];
            let end = [3205.5, 300.5, 3200.5];
            let log = ray(from, end, "#minecraft:logs");
            let custom = ray(from, end, "abi_outline:shield");
            let endpoint = ray(from, [3203., 300.5, 3200.5], "minecraft:logs");
            let inside = ray([3203.5, 300.5, 3200.5], end, "minecraft:logs");
            let miss = ray([3200.5, 300.75, 3202.5], [3205.5, 300.75, 3202.5], "minecraft:slabs");
            let slab = ray([3200.5, 300.25, 3202.5], [3205.5, 300.25, 3202.5], "minecraft:slabs");
            let cauldron = ray([3203.5, 302., 3204.5], [3204., 300.4, 3204.5], "minecraft:cauldrons");
            let first = world.outline(from, end);
            let torch = world.outline([3200.5, 300.3, 3206.5], [3205.5, 300.3, 3206.5]);
            let unfiltered_miss = world.outline([3200.5, 300.75, 3202.5], [3205.5, 300.75, 3202.5]);
            moddedmc_api::info(&format!("unfiltered outline first={first:?} torch={torch:?} miss={unfiltered_miss:?}"));
            moddedmc_api::info(&format!("outline fixture log={log:?} custom={custom:?} endpoint={endpoint:?} inside={inside:?} miss={miss:?} slab={slab:?} cauldron={cauldron:?}"));
            let at = |x, z| Pos { x, y: 300, z };
            log.is_some_and(|h| h.hit && h.tagged && !h.inside && h.face == 4 && h.block == at(3203, 3200) && h.location == Vec3([3203., 300.5, 3200.5]))
                && custom.is_some_and(|h| h.hit && h.tagged && h.block == at(3201, 3200) && h.location == Vec3([3201., 300.5, 3200.5]))
                && endpoint.is_some_and(|h| !h.hit && h.tagged && h.block == at(3203, 3200) && h.location == Vec3([3203., 300.5, 3200.5]))
                && inside.is_some_and(|h| h.hit && h.inside && h.tagged && (h.location.0[0] - 3203.502).abs() < 1e-8)
                && miss.is_some_and(|h| !h.hit && !h.tagged && h.block == at(3205, 3202))
                && slab.is_some_and(|h| h.hit && h.tagged && h.block == at(3203, 3202))
                && cauldron.is_some_and(|h| h.hit && h.tagged && h.face == 1 && (h.location.0[0] - 3203.875).abs() < 1e-8)
                && ray(from, end, "abi_outline:missing").is_none()
                && ray(from, [f64::NAN, 300., 3200.], "minecraft:logs").is_none()
                && ray([1000000., 300., 1000000.], [1000001., 300., 1000000.], "minecraft:logs").is_none()
                && ray(from, [4200., 300., 3200.], "minecraft:logs").is_none()
                && first.is_some_and(|h| h.hit && !h.tagged && !h.inside && h.face == 4 && h.block == at(3201, 3200) && h.location == Vec3([3201., 300.5, 3200.5]))
                && torch.is_some_and(|h| h.hit && !h.tagged && h.block == at(3202, 3206) && h.location.0[0] > 3202. && h.location.0[0] < 3203.)
                && unfiltered_miss.is_some_and(|h| !h.hit && !h.tagged && h.location == Vec3([3205.5, 300.75, 3202.5]))
                && world.outline(from, [f64::NAN, 300., 3200.]).is_none()
                && world.outline([1000000., 300., 1000000.], [1000001., 300., 1000000.]).is_none()
                && world.outline(from, [4200., 300., 3200.]).is_none()
        })).unwrap_or(false);
        moddedmc_api::info(&format!("abi outline passed={passed}"));
        i32::from(passed)
    }
}
moddedmc_api::export_mod!(Fixture, id = "abi_outline");
