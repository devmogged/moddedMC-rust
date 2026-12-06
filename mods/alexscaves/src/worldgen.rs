//! Magnetic Caves selection and terrain from the Alex's Caves 2.0.2 defaults.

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

const MAGNETIC_RARITY_OFFSET: u8 = 0;
const MAGNETIC_CAVES: &str = "alexscaves:magnetic_caves";
const OVERWORLD: &[&str] = &["minecraft:overworld"];
const SURFACE_BLOCKS: [&str; 4] = [
    "alexscaves:galena",
    "alexscaves:energized_galena_azure",
    "alexscaves:energized_galena_scarlet",
    "alexscaves:energized_galena_neutral",
];

pub(crate) fn register(
    content: Content,
    biomes: Biomes,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for id in SURFACE_BLOCKS
        .into_iter()
        .chain(["alexscaves:galena_iron_ore", "alexscaves:metal_swarf"])
    {
        content.set_block_entityless(registry, id)?;
    }
    biomes.register_selector(
        registry,
        &Selector {
            id: "alexscaves:cave_biomes",
            dimensions: OVERWORLD,
            candidates: &[MAGNETIC_CAVES],
            tag: 0,
        },
        select,
    )?;
    biomes.register_surface(
        registry,
        &SurfaceRule {
            id: "alexscaves:magnetic_surface",
            dimensions: OVERWORLD,
            biomes: &[MAGNETIC_CAVES],
            tag: 0,
        },
        surface,
    )
}

fn select(sampler: &mut ClimateSampler<'_>, query: BiomeQuery<'_>) -> Option<u32> {
    const MIN_DISTANCE: i32 = 400;
    let Pos { x, y, z } = query.quart;
    // The release converts quart coordinates with wrapping i32 arithmetic.
    let block_x = x.wrapping_mul(4);
    let block_z = z.wrapping_mul(4);
    let distance_squared = block_x
        .wrapping_mul(block_x)
        .wrapping_add(block_z.wrapping_mul(block_z));
    let depth = query.climate.depth as f32 / 10_000.0;
    if distance_squared < MIN_DISTANCE * MIN_DISTANCE || !(0.2..=1.0).contains(&depth) {
        return None;
    }
    let cell = layout::rare_biome_cell(query.seed, x, z)?;
    if cell.rarity_offset != MAGNETIC_RARITY_OFFSET {
        return None;
    }
    let center = sampler.sample(Pos {
        x: cell.center_x,
        y,
        z: cell.center_z,
    })?;
    let continentalness = center.continentalness as f32 / 10_000.0;
    (0.6..=1.0).contains(&continentalness).then_some(0)
}

fn surface(query: SurfaceQuery<'_>) -> Option<u32> {
    static STATES: OnceLock<[Option<u32>; 4]> = OnceLock::new();
    let content = crate::CONTENT.get()?;
    let states = STATES.get_or_init(|| SURFACE_BLOCKS.map(|id| content.state(id)));
    states[galena_stratum(query.position)]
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
