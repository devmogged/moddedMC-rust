//! Native cave biome selection and surface rules from the 2.0.2 defaults.

pub(crate) mod caves;
mod dino_bowl;
pub(crate) mod ferrocave;
mod layout;
mod noise;
mod noise_tables;
pub(crate) mod tesla_bulbs;

use std::sync::OnceLock;

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::Content,
    worldgen_biomes::{BiomeQuery, Biomes, ClimateSampler, Selector, SurfaceQuery, SurfaceRule},
};

const MAGNETIC_CAVES: &str = "alexscaves:magnetic_caves";
const PRIMORDIAL_CAVES: &str = "alexscaves:primordial_caves";
const TOXIC_CAVES: &str = "alexscaves:toxic_caves";
const FORLORN_HOLLOWS: &str = "alexscaves:forlorn_hollows";
const CAVE_BIOMES: [&str; 6] = [
    MAGNETIC_CAVES,
    PRIMORDIAL_CAVES,
    TOXIC_CAVES,
    "alexscaves:abyssal_chasm",
    FORLORN_HOLLOWS,
    "alexscaves:candy_cavity",
];

struct BiomeCondition {
    spawn_distance: i32,
    continentalness: [f32; 2],
    depth: [f32; 2],
    temperature: Option<[f32; 2]>,
}

// Indexed by the release's biome rarity offset.
const CAVE_CONDITIONS: [BiomeCondition; CAVE_BIOMES.len()] = [
    BiomeCondition {
        spawn_distance: 400,
        continentalness: [0.6, 1.0],
        depth: [0.2, 1.0],
        temperature: None,
    },
    BiomeCondition {
        spawn_distance: 450,
        continentalness: [0.4, 1.0],
        depth: [0.15, 1.5],
        temperature: None,
    },
    BiomeCondition {
        spawn_distance: 650,
        continentalness: [0.5, 1.0],
        depth: [0.3, 1.5],
        temperature: None,
    },
    BiomeCondition {
        spawn_distance: 400,
        continentalness: [-0.95, -0.65],
        depth: [0.2, 1.5],
        temperature: Some([-1.0, 0.5]),
    },
    BiomeCondition {
        spawn_distance: 650,
        continentalness: [0.6, 1.0],
        depth: [0.3, 1.5],
        temperature: None,
    },
    BiomeCondition {
        spawn_distance: 500,
        continentalness: [0.5, 1.0],
        depth: [0.15, 1.5],
        temperature: None,
    },
];
const OVERWORLD: &[&str] = &["minecraft:overworld"];
const SURFACE_BLOCKS: [&str; 8] = [
    "alexscaves:galena",
    "alexscaves:energized_galena_azure",
    "alexscaves:energized_galena_scarlet",
    "alexscaves:energized_galena_neutral",
    "alexscaves:radrock",
    "minecraft:packed_mud",
    "alexscaves:coprolith",
    "alexscaves:guanostone",
];

pub(crate) fn register(
    content: Content,
    biomes: Biomes,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for id in SURFACE_BLOCKS[..4]
        .iter()
        .copied()
        .chain(["alexscaves:galena_iron_ore", "alexscaves:metal_swarf"])
    {
        content.set_block_entityless(registry, id)?;
    }
    biomes.register_selector(
        registry,
        &Selector {
            id: "alexscaves:cave_biomes",
            dimensions: OVERWORLD,
            candidates: &CAVE_BIOMES,
            tag: 0,
        },
        select,
    )?;
    biomes.register_surface(
        registry,
        &SurfaceRule {
            id: "alexscaves:cave_surfaces",
            dimensions: OVERWORLD,
            biomes: &[MAGNETIC_CAVES, TOXIC_CAVES, FORLORN_HOLLOWS],
            tag: 0,
        },
        surface,
    )
}

fn select(sampler: &mut ClimateSampler<'_>, query: BiomeQuery<'_>) -> Option<u32> {
    let Pos { x, y, z } = query.quart;
    // The release converts quart coordinates with wrapping i32 arithmetic.
    let block_x = x.wrapping_mul(4);
    let block_z = z.wrapping_mul(4);
    let distance_squared = block_x
        .wrapping_mul(block_x)
        .wrapping_add(block_z.wrapping_mul(block_z));
    let depth = query.climate.depth as f32 / 10_000.0;
    // Every candidate excludes shallower samples and the 400-block spawn radius.
    if distance_squared < 400_i32.pow(2) || !(0.15..=1.5).contains(&depth) {
        return None;
    }
    let cell = layout::rare_biome_cell(query.seed, x, z)?;
    let condition = CAVE_CONDITIONS.get(usize::from(cell.rarity_offset))?;
    let [min_depth, max_depth] = condition.depth;
    if distance_squared < condition.spawn_distance.pow(2)
        || !(min_depth..=max_depth).contains(&depth)
    {
        return None;
    }
    let center = sampler.sample(Pos {
        x: cell.center_x,
        y,
        z: cell.center_z,
    })?;
    let continentalness = center.continentalness as f32 / 10_000.0;
    let temperature = center.temperature as f32 / 10_000.0;
    let [min_continent, max_continent] = condition.continentalness;
    ((min_continent..=max_continent).contains(&continentalness)
        && condition
            .temperature
            .is_none_or(|[min, max]| (min..=max).contains(&temperature)))
    .then_some(u32::from(cell.rarity_offset))
}

fn surface(query: SurfaceQuery<'_>) -> Option<u32> {
    static STATES: OnceLock<[Option<u32>; SURFACE_BLOCKS.len()]> = OnceLock::new();
    let content = crate::CONTENT.get()?;
    let states = STATES.get_or_init(|| SURFACE_BLOCKS.map(|id| content.state(id)));
    let index = match query.biome {
        MAGNETIC_CAVES => galena_stratum(query.position),
        TOXIC_CAVES => 4,
        FORLORN_HOLLOWS => {
            if query.stone_depth_above == 1 {
                5
            } else {
                let Pos { x, y, z } = query.position;
                let sample = noise::surface_noise([x + 3_000, y * 6 + 6_000, z - 9_000], 40.0);
                if sample > -0.2 && sample <= 0.4 { 6 } else { 7 }
            }
        }
        _ => return None,
    };
    states[index]
}

fn galena_stratum(Pos { x, y, z }: Pos) -> usize {
    let fits = |sample| sample > -0.025 && sample <= 0.025;
    let azure = fits(noise::surface_noise([x, y, z], 90.0));
    let scarlet = fits(noise::surface_noise(
        [x + 1_000, y + 2_000, z - 3_000],
        90.0,
    ));
    usize::from(azure) + usize::from(scarlet) * 2
}
