//! Quark 4.1-490 stone clusters and underground styles share Zeta's source
//! selection and shape sampler. Each invocation writes only its target chunk.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    tags::{self, Tags},
    worldgen_features::{self, Feature, Features, Placement, Region, Source, Step},
    worldgen_sampling::{self, Sampling, TerrainState},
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
    biomes: world_generation::Biomes,
    kind: Kind,
    rarity: i32,
    min_y: i32,
    range: i32,
    size: [i32; 2],
    variation: [i32; 2],
    salt: i64,
    noise: shape::OctaveSimplex,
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
    let (clusters, crystals) = config::load();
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
        if self.biomes.needs_filter() {
            let Some(biome) = region.noise_biome_at(Pos {
                y: src.top_y - 1,
                ..center
            }) else {
                return;
            };
            if !self.biomes.matches(host.tags, &biome) {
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
        let seed = chunk_seeds(src.world_seed as i64, self.salt);
        let mut stream =
            styles::Stream::for_target(placement, seed(placement.chunk_x, placement.chunk_z));
        let mut style = styles::Style::new(host, &self.kind, blocks, center, &mut stream.random);
        self.fill_chunk(
            host,
            region,
            placement,
            blocks,
            &shape,
            underground,
            &mut style,
        );
        if underground {
            stream.finish();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn fill_chunk(
        &self,
        host: &Host,
        region: &mut Region<'_>,
        placement: Placement,
        blocks: &Blocks,
        shape: &shape::Shape<'_>,
        underground: bool,
        style: &mut styles::Style<'_>,
    ) {
        let src = placement.source;
        let center = placement.anchor;
        let [rx, ry, rz] = shape.radius;
        let (cx, cz) = (placement.chunk_x * CHUNK, placement.chunk_z * CHUNK);
        let min_y = (center.y - ry).max(src.bottom_y + 1);
        let max_y = (center.y + ry).min(src.top_y - 1);
        let min_z = (center.z - rz).max(cz);
        let max_z = (center.z + rz).min(cz + CHUNK - 1);
        let (rx_f, ry_f, rz_f) = (f64::from(rx), f64::from(ry), f64::from(rz));
        let mut dzs = [0.0_f64; CHUNK as usize];
        let mut dz2s = [0.0_f64; CHUNK as usize];
        for z in min_z..=max_z {
            let zi = (z - cz) as usize;
            let dz = f64::from(z - center.z) / rz_f;
            dzs[zi] = dz;
            dz2s[zi] = dz * dz;
        }
        let mut state_cache = [(u32::MAX, Option::<TerrainState>::None); 8];
        // Zeta iterates X, then Y, then Z. Crystal growth consumes this stream in that order.
        for x in (center.x - rx).max(cx)..=(center.x + rx).min(cx + CHUNK - 1) {
            let dx = f64::from(x - center.x) / rx_f;
            let dx2 = dx * dx;
            if dx2 > 1.0 {
                continue;
            }
            let mut cols = [shape::Column::default(); CHUNK as usize];
            let mut z_in_disk = [false; CHUNK as usize];
            let mut any_z = false;
            for z in min_z..=max_z {
                let zi = (z - cz) as usize;
                if dx2 + dz2s[zi] <= 1.0 {
                    cols[zi] = shape.column(dzs[zi].atan2(dx));
                    z_in_disk[zi] = true;
                    any_z = true;
                }
            }
            if !any_z {
                continue;
            }
            let mut tops = [src.top_y; CHUNK as usize];
            let mut max_top = max_y;
            let clamp_to_surface =
                underground || matches!(self.kind, Kind::Stone { in_air: false, .. });
            if clamp_to_surface {
                let mut highest = src.bottom_y;
                for z in min_z..=max_z {
                    let zi = (z - cz) as usize;
                    if z_in_disk[zi] {
                        let top = region.surface_height(x, z).unwrap_or(src.bottom_y);
                        tops[zi] = top;
                        highest = highest.max(top);
                    }
                }
                max_top = max_y.min(highest);
            }
            for y in min_y..max_top {
                let dy = f64::from(y - center.y) / ry_f;
                let dxy2 = dx2 + dy * dy;
                if dxy2 > 1.0 {
                    continue;
                }
                for z in min_z..=max_z {
                    let zi = (z - cz) as usize;
                    if !z_in_disk[zi] || y >= tops[zi] {
                        continue;
                    }
                    let distance_sq = dxy2 + dz2s[zi];
                    if distance_sq > 1.0 || !shape.contains_unit_col(&cols[zi], dy, distance_sq) {
                        continue;
                    }
                    let pos = Pos { x, y, z };
                    let Some(old) = region.read(pos) else {
                        continue;
                    };
                    let slot = &mut state_cache[(old as usize) & 7];
                    if slot.0 != old {
                        slot.0 = old;
                        slot.1 = host.sampling.terrain_state(old);
                    }
                    let Some(state) = slot.1 else {
                        continue;
                    };
                    self.apply_block(region, pos, old, state, blocks, style);
                }
            }
        }
    }

    #[inline]
    fn apply_block(
        &self,
        region: &mut Region<'_>,
        pos: Pos,
        old: u32,
        state: TerrainState,
        blocks: &Blocks,
        style: &mut styles::Style<'_>,
    ) {
        if let Kind::Stone { in_air, .. } = self.kind {
            let valid = if in_air {
                state.air
            } else {
                blocks.replace.contains(&state.default_state)
            };
            if valid {
                region.replace(pos, old, blocks.output);
            }
        } else if !state.unbreakable
            && (blocks.replace.contains(&state.default_state)
                || (state.replaceable && state.solid_render))
        {
            style.fill(region, pos, old, state);
        }
    }
}
