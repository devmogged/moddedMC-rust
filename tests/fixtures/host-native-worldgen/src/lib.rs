//! Generic native feature fixture, with a distant source and stage-ordered replacements.
use moddedmc_api::{
    InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::{self, Block, State},
    worldgen_features::{self, Feature, Placement, Region, Source, Step},
};
use std::sync::OnceLock;

const MARKER: &str = "abi_worldgen:marker";
const DIMS: &[&str] = &["abi_worldgen:target", "abi_worldgen:wrong_biome"];
const BIOMES: &[&str] = &["abi_worldgen:marker_biome"];
const FIXTURE_FEATURES: [(&str, u64, Step, i32, u16, bool); 7] = [
    (
        "abi_worldgen:second",
        1,
        Step::UndergroundDecoration,
        10,
        0,
        false,
    ),
    (
        "abi_worldgen:first",
        0,
        Step::UndergroundDecoration,
        -10,
        0,
        false,
    ),
    (
        "abi_worldgen:cluster",
        2,
        Step::UndergroundDecoration,
        0,
        94,
        false,
    ),
    (
        "abi_worldgen:last",
        3,
        Step::TopLayerModification,
        0,
        0,
        false,
    ),
    ("abi_worldgen:below", 4, Step::UndergroundOres, 0, 0, true),
    ("abi_worldgen:above", 5, Step::UndergroundOres, 0, 0, true),
    (
        "abi_worldgen:invalid_source",
        6,
        Step::UndergroundOres,
        0,
        0,
        false,
    ),
];

fn pos(x: i32, y: i32, z: i32) -> Pos {
    Pos { x, y, z }
}

struct States {
    air: u32,
    gold: u32,
    emerald: u32,
    chest: u32,
    marker: u32,
}

fn states() -> &'static States {
    static STATES: OnceLock<States> = OnceLock::new();
    STATES.get_or_init(|| {
        let api = content::require().unwrap();
        States {
            air: api.state("minecraft:air").unwrap(),
            gold: api.state("minecraft:gold_block").unwrap(),
            emerald: api.state("minecraft:emerald_block").unwrap(),
            chest: api.state("minecraft:chest").unwrap(),
            marker: api.state(MARKER).unwrap(),
        }
    })
}

fn sources(source: Source) -> Vec<Pos> {
    if source.chunk_x != 0 || source.chunk_z != 0 {
        return Vec::new();
    }
    match source.tag {
        0 | 1 => vec![pos(8, 300, 8)],
        2 => vec![pos(15, 301, 8)],
        3 => vec![pos(8, 303, 8)],
        4 => vec![pos(8, -50, 8)],
        5 => vec![pos(8, 310, 8)],
        6 => vec![pos(16, 300, 8), pos(8, source.top_y, 8)],
        _ => vec![pos(8, 300, 8)],
    }
}

fn generate(region: &mut Region<'_>, placement: Placement) {
    let state = states();
    let anchor = placement.anchor;
    match placement.source.tag {
        0 => {
            // Must see the vanilla decoration in this same stage first.
            assert_eq!(region.read(anchor), Some(state.gold));
            assert!(region.surface_height(anchor.x, anchor.z).unwrap() < anchor.y);
            assert_eq!(
                region.motion_blocking_height(anchor.x, anchor.z),
                Some(anchor.y + 1)
            );
            assert_eq!(region.biome_at(anchor).as_deref(), Some(BIOMES[0]));
            assert_eq!(region.motion_blocking_height(anchor.x + 48, anchor.z), None);
            assert_eq!(
                region.biome_at(pos(anchor.x, placement.source.top_y, anchor.z)),
                None
            );
            assert!(
                region
                    .read(pos(anchor.x + 48, anchor.y, anchor.z))
                    .is_none()
            );
            assert!(
                region
                    .read(pos(anchor.x, placement.source.top_y, anchor.z))
                    .is_none()
            );
            assert!(!region.replace(anchor, state.air, state.marker));
            assert!(!region.replace(anchor, state.gold, u32::MAX));
            assert!(!region.replace(anchor, state.gold, state.chest));
            assert!(!region.replace(
                pos(anchor.x + 1, anchor.y, anchor.z),
                state.air,
                state.marker
            ));
            assert!(!region.replace(
                pos(anchor.x + 16, anchor.y, anchor.z),
                state.air,
                state.marker
            ));
            assert!(region.replace(anchor, state.gold, state.marker));
        }
        1 => assert!(region.replace(anchor, state.marker, state.emerald)),
        2 => {
            // Replay a single 94-block source into every intersected target.
            // No generation or writes to the distant source chunk are needed.
            if placement.chunk_z != 0 {
                return;
            }
            let min = (placement.chunk_x << 4).max(anchor.x - 94);
            let max = ((placement.chunk_x << 4) + 15).min(anchor.x + 94);
            for x in min..=max {
                let target = pos(x, anchor.y, anchor.z);
                assert!(region.replace(target, state.air, state.marker));
                // A seed-dependent marker one block higher; independent of target order.
                if (placement.source.seed ^ x as u64) & 1 == 0 {
                    assert!(region.replace(
                        pos(x, anchor.y + 1, anchor.z),
                        state.air,
                        state.marker
                    ));
                }
            }
            assert!(!region.replace(pos(max + 1, anchor.y, anchor.z), state.air, state.marker));
        }
        3 => {
            assert_eq!(region.read(pos(8, 300, 8)), Some(state.emerald));
            assert!(region.replace(anchor, state.gold, state.marker));
        }
        4 => {
            let old = region.read(anchor).unwrap();
            assert!(region.replace(anchor, old, state.marker));
        }
        _ => panic!("excluded feature executed: {}", placement.source.tag),
    }
}

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        std::panic::set_hook(Box::new(|panic| {
            moddedmc_api::error(&format!("native worldgen fixture assertion: {panic}"));
        }));
        content::require()?;
        worldgen_features::require()?.require_terrain()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        content::require().unwrap().add_block(
            reg,
            &Block {
                id: MARKER,
                display_name: "Generation marker",
                entity: "",
                item_model: "minecraft:item/stone",
                states: &[State {
                    properties: "",
                    physical: "minecraft:stone",
                    model: "minecraft:block/stone",
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0., 0., 0., 1.],
                    shape: &[],
                }],
            },
            None,
        )?;
        let api = worldgen_features::require().unwrap();
        for (id, tag, step, order, radius, below_base_surface) in FIXTURE_FEATURES {
            api.register(
                reg,
                &Feature {
                    id,
                    tag,
                    step,
                    order,
                    radius,
                    dimensions: DIMS,
                    biomes: BIOMES,
                    column_biome: true,
                    below_base_surface,
                },
                sources,
                generate,
            )?;
        }
        let mut rejected = Feature {
            id: "abi_worldgen:first",
            tag: 7,
            step: Step::UndergroundDecoration,
            order: 0,
            radius: 0,
            dimensions: DIMS,
            biomes: BIOMES,
            column_biome: false,
            below_base_surface: false,
        };
        assert_eq!(
            api.register(reg, &rejected, sources, generate),
            Err(RegistrationError::DuplicateId)
        );
        rejected.id = "abi_worldgen:too_large";
        rejected.radius = 129;
        assert_eq!(
            api.register(reg, &rejected, sources, generate),
            Err(RegistrationError::InvalidDefinition)
        );
        rejected.id = "abi_worldgen:wrong_dimension";
        rejected.radius = 0;
        rejected.dimensions = &["abi_worldgen:absent"];
        api.register(reg, &rejected, sources, generate)?;
        rejected.id = "abi_worldgen:wrong_biome";
        rejected.dimensions = DIMS;
        rejected.biomes = &["minecraft:desert"];
        api.register(reg, &rejected, sources, generate)?;
        Ok(())
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_worldgen");
