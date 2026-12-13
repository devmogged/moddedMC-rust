//! FairyRingGenerator scans for soil from Y 128 and buries a small ore vein.
use std::{collections::HashSet, sync::OnceLock};

use moddedmc_api::worldgen_features::{Placement, Region};

use super::{Host, JavaRandom, dimensions, write};
use crate::{CONTENT, adjacent, world_generation};

pub(super) struct Rings {
    pub dimensions: Vec<String>,
    pub forest: f64,
    pub plains: f64,
    ores: Vec<String>,
    blocks: OnceLock<Blocks>,
}

struct Blocks {
    air: u32,
    daisy: u32,
    soil: HashSet<u32>,
    flowers: HashSet<u32>,
    stone: HashSet<u32>,
    ores: Vec<u32>,
}

impl Rings {
    pub fn load() -> Self {
        let cfg = world_generation::read("fairy-rings.json");
        Self {
            dimensions: dimensions(&cfg),
            forest: cfg["forestChance"].as_f64().unwrap_or(0.00625),
            plains: cfg["plainsChance"].as_f64().unwrap_or(0.0025),
            ores: world_generation::strings(
                cfg.get("ores").unwrap_or(&cfg["oresRaw"]),
                &["minecraft:emerald_ore", "minecraft:diamond_ore"],
            ),
            blocks: OnceLock::new(),
        }
    }

    fn blocks(&self, host: &Host) -> Option<&Blocks> {
        if let Some(blocks) = self.blocks.get() {
            return Some(blocks);
        }
        let content = CONTENT.get()?;
        let blocks = Blocks {
            air: content.state("minecraft:air")?,
            daisy: content.state("minecraft:oxeye_daisy")?,
            soil: host.blocks("minecraft:substrate_overworld")?,
            flowers: host.blocks("minecraft:small_flowers")?,
            stone: host.blocks("c:stones")?,
            ores: self
                .ores
                .iter()
                .filter_map(|id| content.state(id))
                .filter(|&id| host.sampling.terrain_state(id).is_some_and(|s| !s.air))
                .collect(),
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
        let chance = if host.tagged(biome, "minecraft:is_forest") {
            self.forest
        } else if host.tagged(biome, "c:is_plains") {
            self.plains
        } else {
            return;
        };
        if random.next_double() >= chance {
            return;
        }
        let Some(blocks) = self.blocks(host) else {
            return;
        };
        let mut ground = placement.anchor;
        loop {
            let Some(state) = host.state(region, ground) else {
                return;
            };
            if blocks.soil.contains(&state.default_state) {
                break;
            }
            if ground.y <= 30 {
                return;
            }
            ground = ground.offset(0, -1, 0);
        }
        let center = ground.offset(0, -1, 0);
        let Some(biome) = region.biome_at(center) else {
            return;
        };
        let Some(mut rng) = host.environment.legacy_random(random.resume_seed()) else {
            return;
        };
        let mut flower = None;
        for x in -3..=3 {
            for z in -3..=3 {
                if (7..=10).contains(&(x * x + z * z)) {
                    for y in (-3..=5).rev() {
                        let below = center.offset(x, y, z);
                        let Some(state) = host.state(region, below) else {
                            continue;
                        };
                        if !blocks.soil.contains(&state.default_state) {
                            continue;
                        }
                        let pos = below.offset(0, 1, 0);
                        if !host.state(region, pos).is_some_and(|s| s.air) {
                            continue;
                        }
                        // The release places a single chosen feature once and reuses
                        // that exact flower even where the biome changes.
                        let id = *flower.get_or_insert_with(|| {
                            rng.bonemeal_plant(&biome, pos).unwrap_or(blocks.daisy)
                        });
                        write(region, placement, pos, id);
                        break;
                    }
                } else {
                    for y in (-2..=6).rev() {
                        let pos = center.offset(x, y, z);
                        if host
                            .state(region, pos)
                            .is_some_and(|s| blocks.flowers.contains(&s.default_state))
                        {
                            write(region, placement, pos, blocks.air);
                            break;
                        }
                    }
                }
            }
        }
        let Some(depth) = rng.next_int(10) else {
            return;
        };
        let Some(index) = rng.next_int(blocks.ores.len() as i32) else {
            return;
        };
        let ore = blocks.ores[index as usize];
        let replay = (placement.chunk_x, placement.chunk_z)
            != (placement.source.chunk_x, placement.source.chunk_z);
        for down in 0..=10 {
            let pos = center.offset(0, -25 - depth - down, 0);
            // A neighboring slice can already contain this vein. Skipping its
            // center as non-stone would sink the crossing arm below the vein.
            let Some(id) = region.read(pos) else { return };
            let stone = host
                .sampling
                .terrain_state(id)
                .is_some_and(|s| blocks.stone.contains(&s.default_state));
            if !(stone || replay && id == ore) {
                continue;
            }
            write(region, placement, pos, ore);
            for face in 0..6 {
                if rng.next_int(2) == Some(1)
                    && let Some(adj) = adjacent(pos, face)
                {
                    write(region, placement, adj, ore);
                }
            }
            break;
        }
    }
}
