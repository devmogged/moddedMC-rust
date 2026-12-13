//! Quark surface features. Sources are replayed in every fresh chunk they touch.
use std::{collections::HashSet, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::state_properties::{self, StateProperties},
    tags::{self, Tags},
    worldgen_environment::{self, Environment},
    worldgen_features::{self, Feature, Features, Placement, Region, Source, Step},
    worldgen_sampling::{self, Sampling, TerrainState},
};

use crate::{
    CONTENT,
    world_generation::{self, JavaRandom},
};

mod fairy_rings;
mod fallen_logs;

const RING: u64 = 0x7269_6e67_0000_0000;
const LOG: u64 = RING + 1;
const STEP: Step = Step::TopLayerModification;

struct Host {
    features: Features,
    environment: Environment,
    sampling: Sampling,
    properties: StateProperties,
    tags: Tags,
    rings: fairy_rings::Rings,
    logs: fallen_logs::Logs,
}

static HOST: OnceLock<Host> = OnceLock::new();

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let features = worldgen_features::require()?;
    features.require_generator_biomes()?;
    features.require_terrain()?;
    features.require_pool_templates()?;
    let _ = HOST.set(Host {
        features,
        environment: worldgen_environment::require()?,
        sampling: worldgen_sampling::require()?,
        properties: state_properties::require()?,
        tags: tags::require()?,
        rings: fairy_rings::Rings::load(),
        logs: fallen_logs::Logs::load(),
    });
    Ok(())
}

fn dimensions(value: &serde_json::Value) -> Vec<String> {
    if value["enabled"] == false {
        return Vec::new();
    }
    world_generation::dimensions(&value["dimensions"], "minecraft:overworld")
}

pub(crate) fn preceding(dimension: &str) -> usize {
    HOST.get().map_or(0, |host| {
        [&host.rings.dimensions, &host.logs.dimensions]
            .iter()
            .filter(|dims| dims.iter().any(|d| d == dimension))
            .count()
    })
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let Some(host) = HOST.get() else {
        return Ok(());
    };
    for (name, dims, tag, order, radius) in [
        ("quark:fairy_rings", &host.rings.dimensions, RING, 0, 3),
        ("quark:fallen_logs", &host.logs.dimensions, LOG, 1, 4),
    ] {
        for (index, dim) in dims.iter().enumerate() {
            let tag = tag + u64::from(tag == LOG && host.rings.dimensions.contains(dim));
            host.features.register(
                reg,
                &Feature {
                    id: &world_generation::feature_id(name, index),
                    dimensions: &[dim],
                    biomes: &[],
                    tag,
                    order,
                    radius,
                    step: STEP,
                    column_biome: false,
                    below_base_surface: false,
                },
                world_generation::sources,
                world_generation::generate,
            )?;
        }
    }
    Ok(())
}

pub(crate) fn handles(tag: u64) -> bool {
    (RING..=LOG + 1).contains(&tag)
}

fn candidate(src: Source) -> (Pos, JavaRandom) {
    let preceding = src.tag.saturating_sub(LOG);
    let mut rng = world_generation::decoration_random(src, STEP, preceding as i64);
    let pos = Pos {
        x: src.chunk_x * 16 + rng.next_int(16),
        y: 128,
        z: src.chunk_z * 16 + rng.next_int(16),
    };
    (pos, rng)
}

pub(crate) fn source(src: Source) -> Option<Pos> {
    let host = HOST.get()?;
    let (center, mut random) = candidate(src);
    let selected = if src.tag == RING {
        random.next_double() < host.rings.forest.max(host.rings.plains)
    } else {
        host.logs.candidate(random)
    };
    selected.then_some(center)
}

pub(crate) fn generate(region: &mut Region<'_>, placement: Placement) {
    let Some(host) = HOST.get() else { return };
    let Some(biome) = region.noise_biome_at(placement.anchor) else {
        return;
    };
    let (_, random) = candidate(placement.source);
    if placement.source.tag == RING {
        host.rings.generate(host, region, placement, &biome, random);
    } else {
        host.logs.generate(host, region, placement, &biome, random);
    }
}

impl Host {
    fn blocks(&self, tag: &str) -> Option<HashSet<u32>> {
        let content = CONTENT.get()?;
        Some(
            self.tags
                .values("block", tag)?
                .iter()
                .filter_map(|id| content.state(id))
                .collect(),
        )
    }

    fn state(&self, region: &Region<'_>, pos: Pos) -> Option<TerrainState> {
        self.sampling.terrain_state(region.read(pos)?)
    }

    fn tagged(&self, biome: &str, tag: &str) -> bool {
        self.tags.contains("worldgen/biome", tag, biome)
    }
}

fn write(region: &mut Region<'_>, placement: Placement, pos: Pos, state: u32) {
    if pos.x >> 4 == placement.chunk_x
        && pos.z >> 4 == placement.chunk_z
        && let Some(old) = region.read(pos)
        && old != state
    {
        region.replace(pos, old, state);
    }
}
