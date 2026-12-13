//! FallenLogsModule picks species using the surface biome. Quark draws the
//! position and rarity from Zeta, then uses the separate region stream.
use std::{collections::HashSet, sync::OnceLock};

use moddedmc_api::{
    Pos,
    worldgen_environment::{BiomeWeather, Random},
    worldgen_features::{Placement, Region},
};

use super::{Host, JavaRandom, dimensions, write};
use crate::{CONTENT, module_enabled, world_generation};

const DEFAULT_TAGS: [&str; 8] = [
    "has_fallen_acacia=minecraft:acacia_log",
    "has_fallen_birch=minecraft:birch_log",
    "has_fallen_cherry=minecraft:cherry_log",
    "has_fallen_dark_oak=minecraft:dark_oak_log",
    "has_fallen_jungle=minecraft:jungle_log",
    "has_fallen_mangrove=minecraft:mangrove_log",
    "has_fallen_oak=minecraft:oak_log",
    "has_fallen_spruce=minecraft:spruce_log",
];

pub(super) struct Logs {
    pub dimensions: Vec<String>,
    rarity: i32,
    sparse: i32,
    water: f64,
    hollow: Option<f64>,
    species: Vec<String>,
    blocks: OnceLock<Blocks>,
}

struct Species {
    tag: String,
    normal: [u32; 2],
    hollow: Option<[u32; 2]>,
}

struct Blocks {
    ground: HashSet<u32>,
    flowers: HashSet<u32>,
    vegetation: HashSet<u32>,
    leaves: HashSet<u32>,
    species: Vec<Species>,
    water: u32,
    moss: u32,
    fern: u32,
    vines: [u32; 4],
}

impl Logs {
    pub fn load() -> Self {
        let cfg = world_generation::read("fallen-logs.json");
        let rarity = |key: &str, default| {
            cfg[key]
                .as_i64()
                .and_then(|v| i32::try_from(v).ok())
                .unwrap_or(default)
        };
        Self {
            dimensions: dimensions(&cfg),
            rarity: rarity("rarity", 5),
            sparse: rarity("sparseBiomeRarity", 12),
            water: cfg["onWaterChance"].as_f64().unwrap_or(0.1),
            hollow: module_enabled("hollow-logs.json")
                .then(|| cfg["hollowChance"].as_f64().unwrap_or(0.7)),
            species: world_generation::strings(&cfg["biomeTags"], &DEFAULT_TAGS),
            blocks: OnceLock::new(),
        }
    }

    pub fn candidate(&self, random: JavaRandom) -> bool {
        [self.rarity, self.sparse]
            .into_iter()
            .any(|n| n > 0 && random.clone().next_int(n) == 0)
    }

    fn blocks(&self, host: &Host) -> Option<&Blocks> {
        if let Some(blocks) = self.blocks.get() {
            return Some(blocks);
        }
        let content = CONTENT.get()?;
        let species = self
            .species
            .iter()
            .filter_map(|s| {
                let (tag, name) = s.split_once('=')?;
                let tag = if tag.contains(':') {
                    tag.to_string()
                } else {
                    format!("quark:{tag}")
                };
                let path = name.rsplit(':').next()?;
                let normal = [
                    content.state(&format!("{name}[axis=z]"))?,
                    content.state(&format!("{name}[axis=x]"))?,
                ];
                if normal[0] == normal[1] {
                    return None;
                }
                let hollow = self.hollow.and_then(|_| {
                    Some([
                        content.state(&format!("quark:hollow_{path}[axis=z,waterlogged=false]"))?,
                        content.state(&format!("quark:hollow_{path}[axis=x,waterlogged=false]"))?,
                    ])
                });
                Some(Species {
                    tag,
                    normal,
                    hollow,
                })
            })
            .collect();
        let blocks = Blocks {
            ground: host.blocks("quark:fallen_log_can_spawn_on")?,
            flowers: host.blocks("minecraft:flowers")?,
            vegetation: host.blocks("minecraft:supports_vegetation")?,
            leaves: host.blocks("minecraft:leaves")?,
            species,
            water: content.state("minecraft:water")?,
            moss: content.state("minecraft:moss_carpet")?,
            fern: content.state("minecraft:fern")?,
            vines: [
                content.state("minecraft:vine[north=true]")?,
                content.state("minecraft:vine[south=true]")?,
                content.state("minecraft:vine[west=true]")?,
                content.state("minecraft:vine[east=true]")?,
            ],
        };
        Some(self.blocks.get_or_init(|| blocks))
    }

    pub fn generate(
        &self,
        host: &Host,
        region: &mut Region<'_>,
        placement: Placement,
        biome: &str,
        mut random: JavaRandom,
    ) {
        let n = if host.tagged(biome, "quark:has_lower_fallen_tree_density") {
            self.sparse
        } else {
            self.rarity
        };
        if n <= 0 || random.next_int(n) != 0 {
            return;
        }
        let Some(blocks) = self.blocks(host) else {
            return;
        };
        let anchor = placement.anchor;
        let Some(y) = region.ocean_floor_height(anchor.x, anchor.z) else {
            return;
        };
        let origin = Pos { y, ..anchor };
        let Some(biome) = region.biome_at(origin) else {
            return;
        };
        let choices: Vec<_> = blocks
            .species
            .iter()
            .filter(|s| host.tagged(&biome, &s.tag))
            .collect();
        if choices.is_empty() {
            return;
        }
        let src = placement.source;
        let Some(mut rng) =
            host.environment
                .region_random(src.world_seed, src.chunk_x, src.chunk_z)
        else {
            return;
        };
        let Some(choice) = rng.next_int(choices.len() as i32) else {
            return;
        };
        let kind = choices[choice as usize];
        let states = if self
            .hollow
            .is_some_and(|chance| f64::from(rng.next_float()) < chance)
        {
            kind.hollow.unwrap_or(kind.normal)
        } else {
            kind.normal
        };
        for _ in 0..5 {
            let Some(dir) = rng.next_int(4) else { return };
            let Some(extra) = rng.next_int(2) else { return };
            let mut log = Log {
                host,
                blocks,
                region,
                origin,
                dir: dir as usize,
                len: 3 + extra,
                changes: Vec::new(),
            };
            let state = states[dir as usize / 2];
            if !log.valid(f64::from(rng.next_float()) < self.water, state, placement) {
                continue;
            }
            let Some(climate) = host.environment.weather(&biome) else {
                return;
            };
            let decor = decoration(climate);
            log.create(state, &decor, &mut rng);
            for (pos, id) in log.changes {
                write(region, placement, pos, id);
            }
            break;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Decor {
    Moss,
    Vine,
    Fern,
}

fn decoration(climate: BiomeWeather) -> Vec<Decor> {
    let t = f64::from(climate.temperature.clamp(0.0, 1.0));
    let humidity = t * f64::from(climate.downfall.clamp(0.0, 1.0));
    let mut kinds = Vec::new();
    if t < 0.3 {
        kinds.push(Decor::Fern)
    }
    if humidity > 0.5 {
        kinds.push(Decor::Moss)
    }
    if humidity > 0.75 {
        kinds.push(Decor::Vine)
    }
    kinds
}

// Zeta MiscUtil.HORIZONTALS, in release order.
const DIRECTIONS: [(i32, i32); 4] = [(0, -1), (0, 1), (-1, 0), (1, 0)];

fn relative(pos: Pos, dir: usize, length: i32) -> Pos {
    let (dx, dz) = DIRECTIONS[dir];
    pos.offset(dx * length, 0, dz * length)
}

struct Log<'a, 'r> {
    host: &'a Host,
    blocks: &'a Blocks,
    region: &'a Region<'r>,
    origin: Pos,
    dir: usize,
    len: i32,
    changes: Vec<(Pos, u32)>,
}

impl Log<'_, '_> {
    fn cell(&self, pos: Pos) -> Option<u32> {
        self.changes
            .iter()
            .rev()
            .find(|(p, _)| *p == pos)
            .map(|(_, s)| *s)
            .or_else(|| self.region.read(pos))
    }

    fn air(&self, pos: Pos) -> bool {
        self.cell(pos)
            .and_then(|id| self.host.sampling.terrain_state(id))
            .is_some_and(|s| s.air)
    }

    fn valid(&self, water: bool, log: u32, placement: Placement) -> bool {
        (0..self.len).all(|i| {
            let p = relative(self.origin, self.dir, i);
            let Some(state) = self.host.state(self.region, p) else {
                return false;
            };
            let previous = (p.x >> 4 != placement.chunk_x || p.z >> 4 != placement.chunk_z)
                && self.cell(p) == Some(log);
            if !previous
                && !state.air
                && !state.replaceable
                && !self.blocks.flowers.contains(&state.default_state)
            {
                return false;
            }
            self.host
                .state(self.region, p.offset(0, -1, 0))
                .is_some_and(|s| {
                    self.blocks.ground.contains(&s.default_state)
                        || (water && s.default_state == self.blocks.water)
                })
        })
    }

    fn create(&mut self, state: u32, decor: &[Decor], rng: &mut Random) {
        let sides = if self.dir < 2 { [3, 2] } else { [0, 1] };
        for i in 0..self.len {
            let pos = relative(self.origin, self.dir, i);
            self.changes.push((pos, state));
            let above = pos.offset(0, 1, 0);
            if rng.next_int(10).is_some_and(|v| v < 7)
                && decor.contains(&Decor::Moss)
                && self.air(above)
            {
                self.changes.push((above, self.blocks.moss));
            }
            for side in sides {
                if rng.next_int(5).is_some_and(|v| v < 3) {
                    self.decorate(relative(pos, side, 1), side, decor, rng);
                }
            }
            // The two ends are retried for every segment in FallenLogGenerator.
            if rng.next_int(10).is_some_and(|v| v < 4) {
                self.decorate(relative(self.origin, self.dir, -1), self.dir, decor, rng);
            }
            if rng.next_int(10).is_some_and(|v| v < 4) {
                self.decorate(
                    relative(self.origin, self.dir, self.len),
                    self.dir ^ 1,
                    decor,
                    rng,
                );
            }
        }
    }

    fn decorate(&mut self, pos: Pos, side: usize, decor: &[Decor], rng: &mut Random) {
        if decor.is_empty() || !self.air(pos) {
            return;
        }
        let Some(index) = rng.next_int(decor.len() as i32) else {
            return;
        };
        let Some(below) = self.cell(pos.offset(0, -1, 0)) else {
            return;
        };
        let id = match decor[index as usize] {
            Decor::Moss if self.host.environment.is_solid(below) => self.blocks.moss,
            Decor::Fern
                if self
                    .host
                    .sampling
                    .terrain_state(below)
                    .is_some_and(|s| self.blocks.vegetation.contains(&s.default_state)) =>
            {
                self.blocks.fern
            }
            Decor::Vine if self.vine_attaches(pos, side ^ 1) => self.blocks.vines[side ^ 1],
            _ => return,
        };
        self.changes.push((pos, id));
    }

    fn vine_attaches(&self, pos: Pos, face: usize) -> bool {
        let Some(against) = self.cell(relative(pos, face, 1)) else {
            return false;
        };
        self.host
            .properties
            .get(against)
            .is_some_and(|s| s.face_sturdy((face ^ 1) as u8 + 2))
            || self
                .host
                .sampling
                .terrain_state(against)
                .is_some_and(|s| self.blocks.leaves.contains(&s.default_state))
            || self.cell(pos.offset(0, 1, 0)) == Some(self.blocks.vines[face])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decor_uses_clamped_temperature_times_downfall_and_strict_cutoffs() {
        let at = |temperature, downfall| {
            decoration(BiomeWeather {
                temperature,
                downfall,
                has_precipitation: true,
            })
        };
        assert_eq!(at(-0.5, 0.4), [Decor::Fern]);
        assert!(at(0.3, 1.0).is_empty());
        assert!(at(2.0, 0.5).is_empty());
        assert_eq!(at(0.7, 0.8), [Decor::Moss]);
        assert_eq!(at(0.75, 1.0), [Decor::Moss]);
        assert_eq!(at(0.95, 0.9), [Decor::Moss, Decor::Vine]);
    }
}
