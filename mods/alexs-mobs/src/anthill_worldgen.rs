//! Jungle anthills placed by the surface-structure decoration step.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, content, tags,
    worldgen_features::{self, Feature, Placement, Region, Source, Step},
};

const TERRALITH: &[&str] = &[
    "terralith:amethyst_canyon",
    "terralith:amethyst_rainforest",
    "terralith:jungle_mountains",
    "terralith:rocky_jungle",
    "terralith:tropical_jungle",
    "terralith:skylands_summer",
];

pub fn require() -> Result<(), InterfaceUnavailable> {
    worldgen_features::require()?.require_terrain()
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    worldgen_features::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register(
            reg,
            &Feature {
                id: super::anthill::HILL,
                dimensions: &["minecraft:overworld"],
                biomes: &[],
                tag: 0,
                order: 0,
                radius: 6,
                step: Step::SurfaceStructures,
                column_biome: false,
                below_base_surface: false,
            },
            sources,
            generate,
        )
}

fn sources(source: Source) -> Vec<Pos> {
    // The release attempts one placement per eligible chunk with probability 0.0175.
    if source.seed % 10_000 >= 175 || !super::config::anthills_generate() {
        return Vec::new();
    }
    vec![Pos {
        x: source.chunk_x * 16 + 8,
        y: source.top_y - 1,
        z: source.chunk_z * 16 + 8,
    }]
}

fn generate(region: &mut Region<'_>, placement: Placement) {
    let (Ok(content), Ok(tags)) = (content::require(), tags::require()) else {
        return;
    };
    let mut origin = placement.anchor;
    let Some(height) = region.surface_height(origin.x, origin.z) else {
        return;
    };
    origin.y = height;
    let Some(biome) = region.biome_at(origin) else {
        return;
    };
    if !TERRALITH.contains(&biome.as_str())
        && (biome == "minecraft:bamboo_jungle"
            || !tags.contains("worldgen/biome", "minecraft:is_overworld", &biome)
            || !tags.contains("worldgen/biome", "minecraft:is_jungle", &biome))
    {
        return;
    }
    let floor = offset(origin, 0, -1, 0);
    let Some(floor) = region
        .read(floor)
        .and_then(|state| content.describe_state(state))
    else {
        return;
    };
    if floor.contains("waterlogged=true")
        || matches!(
            floor.split('[').next(),
            Some("minecraft:water" | "minecraft:lava" | "minecraft:bubble_column")
        )
    {
        return;
    }

    let mut seed = placement.source.seed;
    let mut roll = |upper: i32| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((seed >> 32) as u32 % upper as u32) as i32
    };
    let mound_height = 2 + roll(2);
    let cap = offset(origin, -roll(2), mound_height - 1, -roll(2));
    let occupants = 3 + roll(3);
    let (Some(dirt), Some(coarse), Some(air), Some(hill), Some(chamber)) = (
        content.state("minecraft:dirt"),
        content.state("minecraft:coarse_dirt"),
        content.state("minecraft:air"),
        content.state(&super::anthill::hill_selector(occupants)),
        content.state(super::anthill::CHAMBER),
    ) else {
        return;
    };

    for layer in 0..mound_height {
        let span_x = roll(mound_height - layer) + 2;
        let span_z = roll(mound_height - layer) + 2;
        let radius = f64::from(span_x + span_z) * 0.333;
        for x in -span_x..=span_x {
            for z in -span_z..=span_z {
                for y in 0..=3 {
                    if f64::from(x * x + y * y + z * z) <= radius * radius {
                        place(
                            region,
                            offset(origin, x, y, z),
                            if roll(5) == 0 { dirt } else { coarse },
                        );
                    }
                }
            }
        }
    }
    place(region, cap, hill);
    for [x, z] in [[0, -1], [1, 0], [0, 1], [-1, 0]] {
        if roll(2) == 0 {
            for depth in 0..=2 {
                place(region, offset(cap, x, -depth, z), coarse);
            }
        }
    }
    for y in 1..=2 {
        place(region, offset(cap, 0, y, 0), air);
    }
    let depth = 1 + roll(2);
    let column = offset(cap, 0, -cap.y + origin.y, 0);
    for y in -depth..(mound_height - 1) {
        place(region, offset(column, 0, y, 0), chamber);
    }
    let cellar = offset(column, roll(2), -depth - 1, roll(2));
    for x in -1_i32..=1 {
        for y in -1_i32..=1 {
            for z in -1_i32..=1 {
                if x * x + y * y + z * z < 3 {
                    place(region, offset(cellar, x, y, z), chamber);
                }
            }
        }
    }
}

fn offset(pos: Pos, x: i32, y: i32, z: i32) -> Pos {
    Pos {
        x: pos.x + x,
        y: pos.y + y,
        z: pos.z + z,
    }
}

fn place(region: &mut Region<'_>, pos: Pos, state: u32) {
    if let Some(current) = region.read(pos)
        && current != state
    {
        region.replace(pos, current, state);
    }
}
