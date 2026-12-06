use std::collections::HashMap;

use fastnbt::Value;

use super::map_raster::{MAP_SIDE, Raster};

pub(super) struct Art {
    pub(super) colors: Vec<i32>,
    pub(super) textures: Vec<Value>,
    pub(super) pixels: Vec<u8>,
    pub(super) labels: Vec<Value>,
}

pub(super) fn art(raster: Raster) -> Art {
    let Raster { biomes, pixels, .. } = raster;
    let labels = labels(&biomes, &pixels);
    let border = biomes.len() as u8;
    let mut colors = Vec::with_capacity(biomes.len() + 1);
    let mut textures = Vec::with_capacity(biomes.len() + 1);
    for (name, rgb) in biomes
        .iter()
        .map(|biome| background(biome))
        .chain([("border", 0x2e2930)])
    {
        colors.push((0xff00_0000_u32 | rgb).cast_signed());
        textures.push(Value::String(texture(&format!("{name}_background"))));
    }
    let pixels = pixels
        .iter()
        .enumerate()
        .map(|(index, &pixel)| {
            if is_cave(&biomes[usize::from(pixel)]) && is_border(&pixels, index) {
                border
            } else {
                pixel
            }
        })
        .collect();
    Art {
        colors,
        textures,
        pixels,
        labels,
    }
}

fn is_border(pixels: &[u8], index: usize) -> bool {
    let index = index as isize;
    let side = MAP_SIDE as isize;
    [-1, 1, -side, side].into_iter().any(|offset| {
        let neighbor = index + offset;
        // The release excludes the outer columns when looking at neighbors.
        neighbor >= 0
            && neighbor < pixels.len() as isize
            && (1..side - 1).contains(&(neighbor % side))
            && pixels[neighbor as usize] != pixels[index as usize]
    })
}

fn labels(biomes: &[String], pixels: &[u8]) -> Vec<Value> {
    // CaveMapRenderer uses Random(42) and leaves each sampled coordinate unchanged.
    let positions = [
        (64, 64),
        (83, 102),
        (107, 68),
        (82, 24),
        (13, 38),
        (33, 106),
    ];
    let mut accepted = Vec::new();
    for (x, y) in positions {
        let biome = pixels[x as usize + y as usize * MAP_SIDE];
        if accepted.iter().any(|&(other_x, other_y, other)| {
            other == biome
                || (x - other_x) * (x - other_x) + (y - other_y) * (y - other_y) <= 40 * 40
        }) {
            continue;
        }
        accepted.push((x, y, biome));
    }
    accepted
        .into_iter()
        .map(|(x, y, biome)| {
            let translation = format!("biome.{}", biomes[usize::from(biome)].replace(':', "."));
            Value::Compound(HashMap::from([
                ("x".to_owned(), Value::Int(x)),
                ("y".to_owned(), Value::Int(y)),
                ("rotation".to_owned(), Value::Float(((x - 64) / 2) as f32)),
                ("translation".to_owned(), Value::String(translation)),
            ]))
        })
        .collect()
}

pub(super) fn texture(name: &str) -> String {
    format!("alexscaves:textures/misc/map/{name}.png")
}

fn is_cave(biome: &str) -> bool {
    matches!(
        biome,
        "alexscaves:magnetic_caves"
            | "alexscaves:primordial_caves"
            | "alexscaves:toxic_caves"
            | "alexscaves:abyssal_chasm"
            | "alexscaves:forlorn_hollows"
            | "alexscaves:candy_cavity"
    )
}

fn background(biome: &str) -> (&str, u32) {
    match biome {
        "alexscaves:magnetic_caves" => ("magnetic_caves", 0x74578c),
        "alexscaves:primordial_caves" => ("primordial_caves", 0x477f26),
        "alexscaves:toxic_caves" => ("toxic_caves", 0x7fa242),
        "alexscaves:abyssal_chasm" => ("abyssal_chasm", 0x275278),
        "alexscaves:forlorn_hollows" => ("forlorn_hollows", 0x62495e),
        "alexscaves:candy_cavity" => ("candy_cavity", 0xc27b92),
        "minecraft:deep_dark" => ("deep_dark", 0x284044),
        "minecraft:lush_caves" => ("lush_caves", 0x718f55),
        "minecraft:dripstone_caves" => ("dripstone_caves", 0x9d7c64),
        "minecraft:frozen_ocean" | "minecraft:deep_frozen_ocean" => ("frozen_ocean", 0xb1cbd8),
        "minecraft:ocean"
        | "minecraft:deep_ocean"
        | "minecraft:warm_ocean"
        | "minecraft:lukewarm_ocean"
        | "minecraft:deep_lukewarm_ocean"
        | "minecraft:cold_ocean"
        | "minecraft:deep_cold_ocean"
        | "minecraft:river"
        | "minecraft:frozen_river" => ("water", 0x55759a),
        "minecraft:plains" | "minecraft:sunflower_plains" => ("plains", 0x91aa66),
        "minecraft:desert" => ("desert", 0xd4b983),
        "minecraft:forest"
        | "minecraft:flower_forest"
        | "minecraft:birch_forest"
        | "minecraft:old_growth_birch_forest" => ("forest", 0x65834e),
        "minecraft:jungle" | "minecraft:bamboo_jungle" | "minecraft:sparse_jungle" => {
            ("jungle", 0x598449)
        }
        "minecraft:taiga"
        | "minecraft:old_growth_pine_taiga"
        | "minecraft:old_growth_spruce_taiga" => ("taiga", 0x697c65),
        "minecraft:snowy_plains" => ("snowy", 0xd5d9dc),
        "minecraft:snowy_taiga" => ("snowy_taiga", 0xa1b3aa),
        "minecraft:badlands" | "minecraft:eroded_badlands" | "minecraft:wooded_badlands" => {
            ("badlands", 0xc48355)
        }
        "minecraft:meadow"
        | "minecraft:stony_peaks"
        | "minecraft:windswept_hills"
        | "minecraft:windswept_gravelly_hills"
        | "minecraft:windswept_forest" => ("mountain", 0x999083),
        "minecraft:grove"
        | "minecraft:snowy_slopes"
        | "minecraft:jagged_peaks"
        | "minecraft:frozen_peaks" => ("snowy_mountain", 0xc0c2bc),
        "minecraft:dark_forest" => ("roofed_forest", 0x506244),
        "minecraft:mushroom_fields" => ("mushroom", 0xb898a1),
        "minecraft:swamp" | "minecraft:mangrove_swamp" => ("swamp", 0x738358),
        "minecraft:savanna" | "minecraft:savanna_plateau" | "minecraft:windswept_savanna" => {
            ("savanna", 0xaf9e64)
        }
        "minecraft:ice_spikes" => ("ice_spikes", 0xc4d9e3),
        "minecraft:beach" | "minecraft:snowy_beach" => ("beach", 0xdac397),
        "minecraft:stony_shore" => ("stony_shore", 0xb1a692),
        _ => ("default", 0xd4b983),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_skip_the_same_biome_and_the_cave_outline_ignores_the_outer_columns() {
        let names = vec![
            "alexscaves:magnetic_caves".to_owned(),
            "minecraft:plains".to_owned(),
        ];
        let mut pixels = vec![0; MAP_SIDE * MAP_SIDE];
        pixels[83 + 102 * MAP_SIDE] = 1;
        assert_eq!(labels(&names, &pixels).len(), 2);

        let row = 10 * MAP_SIDE;
        pixels[row] = 1;
        assert!(!is_border(&pixels, row + 1));
        pixels[row + 2] = 1;
        assert!(is_border(&pixels, row + 1));
    }
}
