use moddedmc_api::{Pos, content::World, worldgen_lookup::WorldgenLookup};

use super::map_search::to_quart;

pub(super) const MAP_SIDE: usize = 128;
pub(super) const MAP_SCALE: i32 = 7;

const ABYSSAL_CHASM: &str = "alexscaves:abyssal_chasm";
const MAX_QUERY: usize = 256;
const WORLD_LIMIT: i32 = 30_000_000;

pub(super) struct Raster {
    center: Pos,
    heights: Vec<i32>,
    pub(super) biomes: Vec<String>,
    pub(super) pixels: Vec<u8>,
}

impl Raster {
    pub(super) fn new(center: Pos, target: &str, bottom_y: i32, sea_level: i32) -> Option<Self> {
        let heights: Vec<_> = if target == ABYSSAL_CHASM {
            vec![center.y - 5]
        } else {
            (bottom_y + 1..sea_level).step_by(32).collect()
        };
        if heights.is_empty() || heights.len() > MAX_QUERY {
            return None;
        }
        Some(Self {
            center,
            heights,
            biomes: vec!["minecraft:plains".to_owned()],
            pixels: Vec::with_capacity(MAP_SIDE * MAP_SIDE),
        })
    }

    pub(super) fn advance(
        &mut self,
        host: WorldgenLookup,
        world: World<'_>,
        target: &str,
    ) -> Option<bool> {
        let pixels_per_batch = MAX_QUERY / self.heights.len();
        let end = (self.pixels.len() + pixels_per_batch).min(MAP_SIDE * MAP_SIDE);
        let mut samples = Vec::with_capacity(MAX_QUERY);
        for index in self.pixels.len()..end {
            let pixel_x = (index % MAP_SIDE) as i32;
            let pixel_z = (index / MAP_SIDE) as i32;
            let x = map_coordinate(self.center.x, pixel_x);
            let z = map_coordinate(self.center.z, pixel_z);
            samples.extend(self.heights.iter().map(|&y| to_quart(Pos { x, y, z })));
        }
        let biomes = host.noise_biomes(world, &samples)?;
        for column in biomes.chunks_exact(self.heights.len()) {
            let biome = column
                .iter()
                .find(|biome| *biome == target)
                .or_else(|| column.last())?;
            let index = if let Some(index) = self.biomes.iter().position(|id| id == biome) {
                index as u8
            } else if self.biomes.len() < usize::from(u8::MAX) {
                let index = self.biomes.len() as u8;
                self.biomes.push(biome.clone());
                index
            } else {
                0
            };
            self.pixels.push(index);
        }
        Some(end == MAP_SIDE * MAP_SIDE)
    }
}

fn map_coordinate(center: i32, pixel: i32) -> i32 {
    ((center / MAP_SCALE + pixel - MAP_SIDE as i32 / 2) * MAP_SCALE)
        .clamp(-WORLD_LIMIT, WORLD_LIMIT)
}

pub(super) fn center(
    host: WorldgenLookup,
    world: World<'_>,
    origin: Pos,
    target: &str,
) -> Option<Pos> {
    let y = if target == ABYSSAL_CHASM {
        origin.y + edge(host, world, origin, target, [0, 1, 0], 1, 256)? - 10
    } else {
        let up = edge(host, world, origin, target, [0, 1, 0], 8, 32)?;
        let down = edge(host, world, origin, target, [0, -1, 0], 8, 64)?;
        up / 4 - down
    };
    let vertical = Pos { y, ..origin };
    let north = edge(host, world, vertical, target, [0, 0, -1], 8, 800)?;
    let south = edge(host, world, vertical, target, [0, 0, 1], 8, 800)?;
    let east = edge(host, world, vertical, target, [1, 0, 0], 8, 800)?;
    let west = edge(host, world, vertical, target, [-1, 0, 0], 8, 800)?;
    Some(Pos {
        x: vertical.x + east - west,
        y,
        z: vertical.z + south - north,
    })
}

fn edge(
    host: WorldgenLookup,
    world: World<'_>,
    origin: Pos,
    target: &str,
    [dx, dy, dz]: [i32; 3],
    step: usize,
    limit: i32,
) -> Option<i32> {
    let samples: Vec<_> = (0..limit)
        .step_by(step)
        .map(|offset| Pos {
            x: origin.x + offset * dx,
            y: origin.y + offset * dy,
            z: origin.z + offset * dz,
        })
        .take_while(|pos| pos.x.abs() <= WORLD_LIMIT && pos.z.abs() <= WORLD_LIMIT)
        .map(to_quart)
        .collect();
    let count = host
        .noise_biomes(world, &samples)?
        .into_iter()
        .take_while(|biome| biome == target)
        .count();
    Some((count * step) as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raster_truncates_negative_map_centers_toward_zero() {
        assert_eq!(map_coordinate(-6, 64), 0);
        assert_eq!(map_coordinate(-8, 64), -7);
        assert_eq!(map_coordinate(-8, 65), 0);
    }
}
