//! Native cave biome selection and surface rules from the 2.0.2 defaults.

pub(crate) mod abyssal_ruins;
mod cabins;
mod cake_cave;
pub(crate) mod caves;
mod deep_one_ruins;
mod dino_bowl;
mod donut_arch;
pub(crate) mod ferrocave;
mod frostmint_ceiling;
pub(crate) mod gingerbread_town;
mod layout;
pub(crate) mod licowitch_tower;
mod noise;
mod noise_tables;
mod ocean_trench;
mod primordial_features;
mod soda_bottle;
mod templates;
pub(crate) mod tesla_bulbs;
mod underground_ruins;
mod volcano;

pub(crate) use caves::smooth_min as release_smooth_min;
pub(crate) use noise::surface_noise as release_simplex_3d;

use std::{cell::RefCell, sync::OnceLock};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::Content,
    tags::Tags,
    worldgen_biomes::{BiomeQuery, Biomes, ClimateSampler, Selector, SurfaceQuery, SurfaceRule},
    worldgen_configured_features::{ConfiguredFeatures, Context, Region},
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
const MAGNETIC_NODE_FEATURE: u64 = 0;
const TESLA_BULB_FEATURE: u64 = 1;
const AMBERSOL_FEATURE: u64 = 2;
const CYCAD_FEATURE: u64 = 3;
const AMBER_MONOLITH_FEATURE: u64 = 4;
const NUCLEAR_SIREN_FEATURE: u64 = 5;
const CEILING_FROSTMINT_FEATURE: u64 = 6;
const DEEP_ONE_RUINS_FEATURE: u64 = 7;
const UNDERGROUND_RUINS_FEATURE: u64 = 8;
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

pub(crate) fn register_features(
    features: ConfiguredFeatures,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for (id, radius, tag) in [
        ("alexscaves:magnetic_node", 8, MAGNETIC_NODE_FEATURE),
        (crate::tesla_bulb::ID, 4, TESLA_BULB_FEATURE),
        (crate::ambersol::AMBERSOL, 5, AMBERSOL_FEATURE),
        ("alexscaves:cycad", 0, CYCAD_FEATURE),
        ("alexscaves:amber_monolith", 3, AMBER_MONOLITH_FEATURE),
        (crate::nuclear_siren::ID, 0, NUCLEAR_SIREN_FEATURE),
        (frostmint_ceiling::ID, 2, CEILING_FROSTMINT_FEATURE),
        (deep_one_ruins::ID, 8, DEEP_ONE_RUINS_FEATURE),
        (underground_ruins::ID, 12, UNDERGROUND_RUINS_FEATURE),
    ] {
        features.register(registry, id, radius, tag, place_feature)?;
    }
    Ok(())
}

fn place_feature(region: &mut Region<'_>, context: Context<'_>) -> bool {
    match context.tag {
        MAGNETIC_NODE_FEATURE => crate::magnetic_nodes::place(region, context),
        TESLA_BULB_FEATURE => tesla_bulbs::place(region, context),
        AMBERSOL_FEATURE => crate::ambersol::generate(region, context),
        CYCAD_FEATURE => primordial_features::cycad(region, context),
        AMBER_MONOLITH_FEATURE => primordial_features::amber_monolith(region, context),
        NUCLEAR_SIREN_FEATURE => crate::nuclear_siren::generate(region, context),
        CEILING_FROSTMINT_FEATURE => frostmint_ceiling::place(region, context),
        DEEP_ONE_RUINS_FEATURE => deep_one_ruins::place(region, context),
        UNDERGROUND_RUINS_FEATURE => underground_ruins::place(region, context),
        _ => false,
    }
}

fn shift(pos: Pos, dy: i32) -> Pos {
    Pos {
        y: pos.y + dy,
        ..pos
    }
}

fn has_tag(tags: Tags, region: &Region<'_>, pos: Pos, tag: &str) -> bool {
    region
        .read(pos)
        .and_then(block_id)
        .is_some_and(|id| tags.contains("block", tag, &id))
}

pub(crate) fn block_id(state: u32) -> Option<String> {
    let mut description = crate::CONTENT.get()?.describe_state(state)?;
    if let Some(index) = description.find('[') {
        description.truncate(index);
    }
    Some(description)
}

pub(crate) fn roll(region: &mut Region<'_>, bound: i32) -> i32 {
    region.next_int(bound).unwrap_or_default()
}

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
    let cell = cached_rare_biome_cell(query.seed, x, z)?;
    let condition = CAVE_CONDITIONS.get(usize::from(cell.rarity_offset))?;
    let [min_depth, max_depth] = condition.depth;
    if distance_squared < condition.spawn_distance.pow(2)
        || !(min_depth..=max_depth).contains(&depth)
    {
        return None;
    }
    let (continentalness, temperature) =
        cached_center_climate(query.seed, cell.center_x, y, cell.center_z, sampler)?;
    let [min_continent, max_continent] = condition.continentalness;
    ((min_continent..=max_continent).contains(&continentalness)
        && condition
            .temperature
            .is_none_or(|[min, max]| (min..=max).contains(&temperature)))
    .then_some(u32::from(cell.rarity_offset))
}

#[derive(Clone, Copy)]
struct CellCacheEntry {
    valid: bool,
    seed: u64,
    x: i32,
    z: i32,
    cell: Option<layout::BiomeCell>,
}

impl CellCacheEntry {
    const EMPTY: Self = Self {
        valid: false,
        seed: 0,
        x: 0,
        z: 0,
        cell: None,
    };
}

#[derive(Clone, Copy)]
struct ClimateCacheEntry {
    valid: bool,
    seed: u64,
    x: i32,
    y: i32,
    z: i32,
    continentalness: f32,
    temperature: f32,
}

impl ClimateCacheEntry {
    const EMPTY: Self = Self {
        valid: false,
        seed: 0,
        x: 0,
        y: 0,
        z: 0,
        continentalness: 0.0,
        temperature: 0.0,
    };
}

thread_local! {
    static CELL_CACHE: RefCell<[CellCacheEntry; 64]> =
        const { RefCell::new([CellCacheEntry::EMPTY; 64]) };
    static CLIMATE_CACHE: RefCell<[ClimateCacheEntry; 256]> =
        const { RefCell::new([ClimateCacheEntry::EMPTY; 256]) };
}

fn cached_rare_biome_cell(seed: u64, x: i32, z: i32) -> Option<layout::BiomeCell> {
    let slot = (((x as usize) & 7) << 3) | ((z as usize) & 7);
    CELL_CACHE.with(|cache| {
        let mut entries = cache.borrow_mut();
        let entry = &mut entries[slot];
        if entry.valid && entry.seed == seed && entry.x == x && entry.z == z {
            return entry.cell;
        }
        let cell = layout::rare_biome_cell(seed, x, z);
        *entry = CellCacheEntry {
            valid: true,
            seed,
            x,
            z,
            cell,
        };
        cell
    })
}

fn cached_center_climate(
    seed: u64,
    center_x: i32,
    y: i32,
    center_z: i32,
    sampler: &mut ClimateSampler<'_>,
) -> Option<(f32, f32)> {
    let slot = (y as usize)
        .wrapping_add((center_x as usize).wrapping_mul(131))
        .wrapping_add((center_z as usize).wrapping_mul(257))
        & 255;
    if let Some(hit) = CLIMATE_CACHE.with(|cache| {
        let entry = cache.borrow()[slot];
        (entry.valid
            && entry.seed == seed
            && entry.x == center_x
            && entry.y == y
            && entry.z == center_z)
            .then_some((entry.continentalness, entry.temperature))
    }) {
        return Some(hit);
    }
    let center = sampler.sample(Pos {
        x: center_x,
        y,
        z: center_z,
    })?;
    let continentalness = center.continentalness as f32 / 10_000.0;
    let temperature = center.temperature as f32 / 10_000.0;
    CLIMATE_CACHE.with(|cache| {
        cache.borrow_mut()[slot] = ClimateCacheEntry {
            valid: true,
            seed,
            x: center_x,
            y,
            z: center_z,
            continentalness,
            temperature,
        };
    });
    Some((continentalness, temperature))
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
