//! Generic native feature fixture, with a distant source and stage-ordered replacements.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::{self, Block, State},
    worldgen_biomes::{self, BiomeQuery, ClimateSampler, Selector, SurfaceQuery, SurfaceRule},
    worldgen_block_entities,
    worldgen_configured_features::{self, Context as ConfiguredPlacement},
    worldgen_features::{self, Feature, Placement, Region, Source, Step},
    worldgen_procedural_structures::{self as structures, Piece, PieceContext, Start},
};
use std::sync::OnceLock;

const MARKER: &str = "abi_worldgen:marker";
const DIMS: &[&str] = &["abi_worldgen:target", "abi_worldgen:wrong_biome"];
const VERTICAL_DIMS: &[&str] = &["abi_worldgen:vertical"];
const BIOMES: &[&str] = &["abi_worldgen:marker_biome"];
const BIOME_TAG: &[&str] = &["#abi_worldgen:marker_generation"];
const VERTICAL_BIOMES: &[&str] = &["abi_worldgen:vertical_marker"];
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
    spawner: u32,
    marker: u32,
    water: u32,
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
            spawner: api.state("minecraft:spawner").unwrap(),
            marker: api.state(MARKER).unwrap(),
            water: api.state("minecraft:water[level=0]").unwrap(),
        }
    })
}

fn sources(source: Source) -> Vec<Pos> {
    if source.chunk_z != 0 {
        return Vec::new();
    }
    if source.tag == 8 {
        return (source.chunk_x == 1)
            .then(|| pos(24, -59, 8))
            .into_iter()
            .collect();
    }
    if source.chunk_x != 0 {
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
            let distant = pos((placement.chunk_x << 4) + 48, anchor.y, anchor.z);
            assert_eq!(region.read(distant), None);
            assert_eq!(region.noise_biome_at(distant).as_deref(), Some(BIOMES[0]));
            let outside = pos((placement.chunk_x << 4) + 16 + 94, anchor.y, anchor.z);
            assert_eq!(region.noise_biome_at(outside), None);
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
            let entities = worldgen_block_entities::require().unwrap();
            // Named Java NBT compounds, deliberately omitting coordinates and entity ID.
            let chest = b"\x0a\0\0\x08\0\x09LootTable\0\x1eminecraft:chests/nether_bridge\0";
            let spawner = b"\x0a\0\0\x0a\0\x09SpawnData\x0a\0\x06entity\x08\0\x02id\0\x0fminecraft:blaze\0\0\0";
            let chest_pos = pos(anchor.x, 305, anchor.z);
            let spawner_pos = pos(anchor.x, 306, anchor.z);
            assert!(!entities.replace_generated(
                region,
                chest_pos,
                state.air,
                state.chest,
                b"invalid"
            ));
            assert!(!entities.replace_generated(region, chest_pos, state.gold, state.chest, chest));
            assert!(!entities.replace_generated(region, chest_pos, state.air, state.gold, chest));
            assert!(!entities.replace_generated(
                region,
                pos(anchor.x + 1, 305, anchor.z),
                state.air,
                state.chest,
                chest
            ));
            assert!(entities.replace_generated(region, chest_pos, state.air, state.chest, chest));
            assert!(!entities.replace_generated(
                region,
                chest_pos,
                state.chest,
                state.spawner,
                spawner
            ));
            assert!(entities.replace_generated(
                region,
                spawner_pos,
                state.air,
                state.spawner,
                spawner
            ));
            assert!(!region.replace(spawner_pos, state.spawner, state.air));
            moddedmc_api::info("native worldgen block entities initialized");
        }
        4 => {
            let old = region.read(anchor).unwrap();
            assert!(region.replace(anchor, old, state.marker));
        }
        8 => {
            let ocean_floor = region.ocean_floor_height(anchor.x, anchor.z).unwrap();
            let motion_blocking = region.motion_blocking_height(anchor.x, anchor.z).unwrap();
            assert!(motion_blocking >= ocean_floor + 2);
            assert_eq!(
                region.surface_height(anchor.x, anchor.z),
                Some(motion_blocking)
            );
            assert_eq!(
                region.read(pos(anchor.x, ocean_floor, anchor.z)),
                Some(state.water)
            );
            assert_eq!(
                region.read(pos(anchor.x, motion_blocking - 1, anchor.z)),
                Some(state.water)
            );
            let floor_block = region.read(pos(anchor.x, ocean_floor - 1, anchor.z));
            assert!(floor_block.is_some_and(|block| block != state.air && block != state.water));

            // The source is below the selected biome band; the resolved column is inside it.
            assert_ne!(region.biome_at(anchor).as_deref(), Some(VERTICAL_BIOMES[0]));
            assert_eq!(
                region.biome_at(pos(anchor.x, 64, anchor.z)).as_deref(),
                Some(VERTICAL_BIOMES[0])
            );
            assert_eq!(
                region
                    .biome_at(pos(anchor.x, motion_blocking, anchor.z))
                    .as_deref(),
                Some(VERTICAL_BIOMES[0])
            );

            // OCEAN_FLOOR_WG and biome reads obey the same bounded region as block reads.
            assert_eq!(region.ocean_floor_height(anchor.x + 48, anchor.z), None);
            assert_eq!(region.motion_blocking_height(anchor.x + 48, anchor.z), None);
            assert_eq!(
                region.biome_at(pos(anchor.x + 48, anchor.y, anchor.z)),
                None
            );
            assert!(
                region
                    .read(pos(anchor.x + 48, anchor.y, anchor.z))
                    .is_none()
            );
            moddedmc_api::info("native worldgen heightmap probe passed");
        }
        _ => panic!("excluded feature executed: {}", placement.source.tag),
    }
}

fn probe_fluid(
    region: &mut worldgen_configured_features::Region<'_>,
    placement: ConfiguredPlacement<'_>,
) -> bool {
    let content = content::require().unwrap();
    let origin = placement.origin;
    let dry = region.fluid_at(origin).unwrap();
    assert_eq!(dry.0, "minecraft:empty");
    assert_eq!(region.read(origin), Some(states().air));
    assert_eq!(region.block_solid(origin), Some(false));
    let solid = pos(origin.x, origin.y, origin.z + 1);
    let stone = content.state("minecraft:stone").unwrap();
    assert!(region.replace(solid, states().air, stone));
    assert_eq!(region.block_solid(solid), Some(true));

    for (offset, block, id, source, falling) in [
        (
            1,
            "minecraft:water[level=0]",
            "minecraft:water",
            true,
            false,
        ),
        (
            2,
            "minecraft:water[level=1]",
            "minecraft:flowing_water",
            false,
            false,
        ),
        (
            3,
            "minecraft:water[level=8]",
            "minecraft:flowing_water",
            false,
            true,
        ),
        (4, "minecraft:lava[level=0]", "minecraft:lava", true, false),
        (
            5,
            "minecraft:oak_slab[type=bottom,waterlogged=true]",
            "minecraft:water",
            true,
            false,
        ),
    ] {
        let location = pos(origin.x + offset, origin.y, origin.z);
        let state = content.state(block).unwrap();
        assert!(region.replace(location, states().air, state));
        assert_eq!(region.read(location), Some(state));
        let (fluid, properties) = region.fluid_at(location).unwrap();
        assert_eq!(fluid, id);
        assert_eq!(properties.is_source, source);
        assert_eq!(properties.falling, falling);
    }

    assert_eq!(region.fluid_at(pos(origin.x + 6, origin.y, origin.z)), None);
    assert_eq!(
        region.block_solid(pos(origin.x + 6, origin.y, origin.z)),
        None
    );
    region.replace(origin, states().air, states().marker)
}

fn select_vertical_biome(_sampler: &mut ClimateSampler<'_>, query: BiomeQuery<'_>) -> Option<u32> {
    ((4..16).contains(&query.quart.x) && query.quart.y >= 0 && query.seed & 1 == 1).then_some(0)
}

fn replace_vertical_surface(query: SurfaceQuery<'_>) -> Option<u32> {
    // Put water into the surface before the post-carver heightmaps are frozen.
    if (23..=25).contains(&query.position.x)
        && (7..=9).contains(&query.position.z)
        && query.position.y >= 0
        && query.stone_depth_above <= 2
    {
        Some(states().water)
    } else {
        None
    }
}

fn find_cache(
    start: &mut Start<'_>,
    context: moddedmc_api::abi::ProceduralStructureStart,
) -> Option<Pos> {
    if (context.chunk_x, context.chunk_z) != (0, 0) {
        return None;
    }
    let first = pos(15, 300, 8);
    start
        .add_piece(first, pos(16, 300, 8), &[])
        .then_some(first)
}

fn place_cache(piece: &mut Piece<'_>, context: PieceContext<'_>) {
    let state = states();
    let x = context.chunk_bounds[0].x.max(15);
    let here = pos(x, 307, 8);
    let other = pos(31 - x, 307, 8);
    assert!(piece.terrain(pos(14, 307, 8)).is_none());
    assert!(piece.terrain(here).unwrap().air);
    assert!(piece.ocean_floor(x, 8).is_some());
    if let Some(y) = piece.floor() {
        assert_eq!(y, 307);
        assert_eq!(context.bounds[0].y, y);
    } else {
        assert!(piece.terrain(other).is_some());
        assert!(piece.read(here).is_none());
        assert!(piece.align_floor(here.y));
    }
    assert!(!piece.align_floor(308));
    let mut nbt =
        b"\x0a\0\0\x08\0\x09LootTable\0\x1eminecraft:chests/nether_bridge\x04\0\x0dLootTableSeed"
            .to_vec();
    nbt.extend(piece.next_i64().unwrap().to_be_bytes());
    assert!(!piece.replace_with_block_entity(here, state.air, state.chest, &nbt));
    nbt.push(0);
    assert!(!piece.replace_with_block_entity(other, state.air, state.chest, &nbt));
    assert!(!piece.replace_with_block_entity(here, state.gold, state.chest, &nbt));
    assert!(piece.replace_with_block_entity(here, state.air, state.chest, &nbt));
    assert!(!piece.replace_with_block_entity(here, state.chest, state.chest, &nbt));
}

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        std::panic::set_hook(Box::new(|panic| {
            moddedmc_api::error(&format!("native worldgen fixture assertion: {panic}"));
        }));
        content::require()?;
        let features = worldgen_features::require()?;
        features.require_terrain()?;
        features.require_pool_templates()?;
        features.require_generator_biomes()?;
        worldgen_configured_features::require()?.require_region_queries()?;
        worldgen_biomes::require()?;
        worldgen_block_entities::require()?;
        structures::require()?.require_block_entities()?;
        structures::require()?.require_terrain()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        structures::require().unwrap().register(
            reg,
            "abi_worldgen:cache",
            0,
            find_cache,
            place_cache,
        )?;
        reg.add_command(
            "abi_worldgen_spawner_edit",
            "Check and replace generated spawner",
            1,
        )?;
        reg.add_command(
            "abi_worldgen_spawner_check",
            "Check persisted spawner target",
            2,
        )?;
        content::require().unwrap().add_block(
            reg,
            &Block {
                id: MARKER,
                display_name: "Generation marker",
                entity: "",
                item_model: "minecraft:block/stone",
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
        worldgen_configured_features::require().unwrap().register(
            reg,
            "abi_worldgen:fluid_probe",
            5,
            0,
            probe_fluid,
        )?;
        let biomes = worldgen_biomes::require().unwrap();
        biomes.register_selector(
            reg,
            &Selector {
                id: "abi_worldgen:vertical_band",
                dimensions: VERTICAL_DIMS,
                candidates: VERTICAL_BIOMES,
                tag: 0,
            },
            select_vertical_biome,
        )?;
        biomes.register_surface(
            reg,
            &SurfaceRule {
                id: "abi_worldgen:water_cap",
                dimensions: VERTICAL_DIMS,
                biomes: VERTICAL_BIOMES,
                tag: 0,
            },
            replace_vertical_surface,
        )?;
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
                    biomes: BIOME_TAG,
                    column_biome: true,
                    below_base_surface,
                },
                sources,
                generate,
            )?;
        }
        api.register(
            reg,
            &Feature {
                id: "abi_worldgen:heightmap_probe",
                tag: 8,
                step: Step::VegetalDecoration,
                order: 0,
                radius: 0,
                dimensions: VERTICAL_DIMS,
                // Check the biome after resolving MOTION_BLOCKING in the callback.
                biomes: &[],
                column_biome: false,
                below_base_surface: false,
            },
            sources,
            generate,
        )?;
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

    fn command(&self, tag: u64, cmd: Command<'_>) -> i32 {
        let Some(world) = content::require().unwrap().command_world(&cmd) else {
            return 0;
        };
        let api = worldgen_block_entities::require().unwrap();
        let spawner = pos(8, 306, 8);
        let chest = pos(8, 305, 8);
        if tag == 1 {
            assert_eq!(
                api.spawner_target(world, spawner).as_deref(),
                Some("minecraft:blaze")
            );
            assert_eq!(api.spawner_target(world, chest), None);
            assert!(!api.replace_spawner_target(
                world,
                chest,
                "minecraft:blaze",
                "minecraft:zombie"
            ));
            assert!(!api.replace_spawner_target(
                world,
                spawner,
                "minecraft:pig",
                "minecraft:zombie"
            ));
            assert!(!api.replace_spawner_target(
                world,
                spawner,
                "minecraft:blaze",
                "fixture:missing"
            ));
            assert!(api.replace_spawner_target(
                world,
                spawner,
                "minecraft:blaze",
                "minecraft:zombie"
            ));
        }
        assert_eq!(
            api.spawner_target(world, spawner).as_deref(),
            Some("minecraft:zombie")
        );
        moddedmc_api::info("native worldgen spawner edit verified");
        1
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_worldgen");
