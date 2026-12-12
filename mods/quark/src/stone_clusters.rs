//! Quark 4.1-490 stone clusters and underground styles share Zeta's source
//! selection and shape sampler. Each invocation writes only its target chunk.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    tags::{self, Tags},
    worldgen_features::{self, Feature, Features, Placement, Region, Source, Step},
    worldgen_sampling::{self, Sampling, Simplex},
};

use crate::{
    CONTENT,
    world_generation::{self, JavaRandom, chunk_seeds},
};

mod config;
mod shape;
mod styles;

const TAG_BASE: u64 = 0x7175_6172_6b00_0000;
const CHUNK: i32 = 16;

struct Host {
    features: Features,
    sampling: Sampling,
    tags: Tags,
    clusters: Vec<Cluster>,
    crystals: styles::Crystals,
}

static HOST: OnceLock<Host> = OnceLock::new();

enum Kind {
    Stone {
        block: &'static str,
        in_air: bool,
        replace: Vec<String>,
    },
    Permafrost,
    Corundum,
}

pub(crate) struct Cluster {
    id: String,
    dimension: String,
    biomes: config::Biomes,
    kind: Kind,
    rarity: i32,
    min_y: i32,
    range: i32,
    size: [i32; 2],
    variation: [i32; 2],
    salt: i64,
    noise: Simplex,
    blocks: OnceLock<Blocks>,
}

struct Blocks {
    output: u32,
    replace: Vec<u32>,
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let sampling = worldgen_sampling::require()?;
    let features = worldgen_features::require()?;
    features.require_generator_biomes()?;
    let (clusters, crystals) = config::load(sampling);
    let _ = HOST.set(Host {
        features,
        sampling,
        tags: tags::require()?,
        clusters,
        crystals,
    });
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let Some(host) = HOST.get() else {
        return Ok(());
    };
    for (index, cluster) in host.clusters.iter().enumerate() {
        let underground = !matches!(cluster.kind, Kind::Stone { .. });
        let biomes: Vec<_> = cluster.biomes.allow.iter().map(String::as_str).collect();
        host.features.register(
            reg,
            &Feature {
                id: &cluster.id,
                dimensions: &[&cluster.dimension],
                biomes: &biomes,
                tag: TAG_BASE + index as u64,
                order: i32::from(underground),
                radius: (cluster.size[0] + cluster.variation[0]) as u16,
                step: Step::UndergroundDecoration,
                column_biome: true,
                below_base_surface: underground,
            },
            world_generation::sources,
            world_generation::generate,
        )?;
    }
    Ok(())
}

pub(crate) fn count_in(dimension: &str) -> u64 {
    HOST.get().map_or(0, |host| {
        host.clusters
            .iter()
            .filter(|c| c.dimension == dimension)
            .count() as u64
    })
}

pub(crate) fn lookup(tag: u64) -> Option<&'static Cluster> {
    let index = usize::try_from(tag.checked_sub(TAG_BASE)?).ok()?;
    HOST.get()?.clusters.get(index)
}

fn source_pos(
    random: &mut JavaRandom,
    src: Source,
    rarity: i32,
    low: i32,
    range: i32,
) -> Option<Pos> {
    if random.next_int(rarity) != 0 {
        return None;
    }
    Some(Pos {
        x: src.chunk_x * CHUNK + random.next_int(CHUNK),
        y: low + random.next_int(range),
        z: src.chunk_z * CHUNK + random.next_int(CHUNK),
    })
}

impl Cluster {
    pub(super) fn source(&self, src: Source) -> Option<Pos> {
        let seed = chunk_seeds(src.world_seed as i64, self.salt);
        let mut random = JavaRandom::new(seed(src.chunk_x, src.chunk_z));
        source_pos(&mut random, src, self.rarity, self.min_y, self.range)
    }

    fn resolve_blocks(&self, host: &Host) -> Option<Blocks> {
        let content = CONTENT.get()?;
        let (output, replace) = match &self.kind {
            Kind::Stone { block, replace, .. } => (content.state(block)?, replace.clone()),
            Kind::Permafrost | Kind::Corundum => {
                let output = if matches!(self.kind, Kind::Permafrost) {
                    content.state("quark:permafrost")?
                } else {
                    content.state("minecraft:stone")?
                };
                (
                    output,
                    host.tags
                        .values("block", "quark:underground_biome_replaceable")?,
                )
            }
        };
        let replace = replace
            .iter()
            .filter_map(|name| content.state(name))
            .filter(|&id| host.sampling.terrain_state(id).is_some_and(|s| !s.air))
            .collect();
        Some(Blocks { output, replace })
    }

    pub(super) fn generate(&self, region: &mut Region<'_>, placement: Placement) {
        let Some(host) = HOST.get() else { return };
        let src = placement.source;
        let center = placement.anchor;
        if let Some(filter) = &self.biomes.additional {
            let Some(biome) = region.noise_biome_at(Pos {
                y: src.top_y - 1,
                ..center
            }) else {
                return;
            };
            if filter.entries.iter().any(|id| {
                id == &biome
                    || id
                        .strip_prefix('#')
                        .is_some_and(|tag| host.tags.contains("worldgen/biome", tag, &biome))
            }) == filter.blacklist
            {
                return;
            }
        }
        let underground = !matches!(self.kind, Kind::Stone { .. });
        if underground
            && region
                .surface_height(center.x, center.z)
                .is_some_and(|y| y < center.y)
        {
            return;
        }
        let blocks = if let Some(blocks) = self.blocks.get() {
            blocks
        } else {
            let Some(blocks) = self.resolve_blocks(host) else {
                return;
            };
            self.blocks.get_or_init(|| blocks)
        };
        let shape = shape::Shape::around(self, center);
        let [rx, ry, rz] = shape.radius;
        let (cx, cz) = (placement.chunk_x * CHUNK, placement.chunk_z * CHUNK);
        let min_y = (center.y - ry).max(src.bottom_y + 1);
        let max_y = (center.y + ry).min(src.top_y - 1);
        let min_z = (center.z - rz).max(cz);
        let max_z = (center.z + rz).min(cz + CHUNK - 1);
        let seed = chunk_seeds(src.world_seed as i64, self.salt);
        let mut stream =
            styles::Stream::for_target(placement, seed(placement.chunk_x, placement.chunk_z));
        let mut style = styles::Style::new(host, &self.kind, blocks, center, &mut stream.random);
        // Zeta iterates X, then Y, then Z. Crystal growth consumes this stream in that order.
        for x in (center.x - rx).max(cx)..=(center.x + rx).min(cx + CHUNK - 1) {
            let mut tops = [src.top_y; CHUNK as usize];
            if underground {
                for z in min_z..=max_z {
                    tops[(z - cz) as usize] = region.surface_height(x, z).unwrap_or(src.bottom_y);
                }
            }
            for y in min_y..max_y {
                for z in min_z..=max_z {
                    if y >= tops[(z - cz) as usize] {
                        continue;
                    }
                    let pos = Pos { x, y, z };
                    let Some(old) = region.read(pos) else {
                        continue;
                    };
                    let Some(state) = host.sampling.terrain_state(old) else {
                        continue;
                    };
                    if let Kind::Stone { in_air, .. } = self.kind {
                        let valid = if in_air {
                            state.air
                        } else {
                            blocks.replace.contains(&state.default_state)
                        };
                        if valid && shape.contains(pos) {
                            region.replace(pos, old, blocks.output);
                        }
                    } else if !state.unbreakable
                        && (blocks.replace.contains(&state.default_state)
                            || (state.replaceable && state.solid_render))
                        && shape.contains(pos)
                    {
                        style.fill(region, pos, old, state);
                    }
                }
            }
        }
        if underground {
            stream.finish();
        }
    }
}
