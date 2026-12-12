//! Zeta WorldGenHandler and Quark's MonsterBoxGenerator.
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    worldgen_features::{Feature, Placement, Region, Source, Step},
};

use super::{HOST, ID};
use crate::{
    CONTENT,
    chorus_generation::{self, JavaRandom},
};

pub(crate) const TAG: u64 = 0x6d6f_6e73_7465_7200;
const STAGE: Step = Step::UndergroundDecoration;
const CHUNK: i32 = 16;
// Default Overworld order before MonsterBoxGenerator: four stone clusters,
// corundum, then permafrost. Vanilla stone clusters are disabled by default.
const PRECEDING_GENERATORS: i64 = 6;

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let Some(host) = HOST.get() else {
        return Ok(());
    };
    let config = &host.config;
    if config.chance <= 0.
        || config.search <= 0
        || config.max_y <= config.min_y
        || config.dimensions.is_empty()
    {
        return Ok(());
    }
    let dimensions: Vec<_> = config.dimensions.iter().map(String::as_str).collect();
    host.features.register(
        reg,
        &Feature {
            id: ID,
            dimensions: &dimensions,
            biomes: &[],
            tag: TAG,
            order: 6,
            radius: 8,
            step: STAGE,
            column_biome: false,
            below_base_surface: false,
        },
        chorus_generation::sources,
        chorus_generation::generate,
    )
}

fn random(src: Source) -> JavaRandom {
    let seed = src.world_seed as i64;
    let mut rng = JavaRandom::new(seed);
    let x = i64::from(src.chunk_x) * i64::from(CHUNK);
    let z = i64::from(src.chunk_z) * i64::from(CHUNK);
    let decoration = x
        .wrapping_mul(rng.next_long() | 1)
        .wrapping_add(z.wrapping_mul(rng.next_long() | 1))
        ^ seed;
    // Zeta starts the feature index at step * 10,000. WorldgenRandom adds
    // the same stage offset again in setFeatureSeed.
    JavaRandom::new(decoration.wrapping_add(20_000 * STAGE as i64 + PRECEDING_GENERATORS))
}

pub(crate) fn generate(region: &mut Region<'_>, placement: Placement) {
    let src = placement.source;
    if (src.chunk_x, src.chunk_z) != (placement.chunk_x, placement.chunk_z) {
        return;
    }
    let Some(host) = HOST.get() else { return };
    let config = &host.config;
    let mut rng = random(src);
    let mut chance = config.chance;
    let low = config.min_y.max(src.bottom_y);
    let high = config.max_y.min(src.top_y);
    if low >= high {
        return;
    }
    while chance > 0. && rng.next_double() <= chance {
        let mut pos = Pos {
            x: src.chunk_x * CHUNK + rng.next_int(CHUNK),
            y: low + rng.next_int(high - low),
            z: src.chunk_z * CHUNK + rng.next_int(CHUNK),
        };
        let Some(content) = CONTENT.get() else { return };
        let Some(box_state) = content.state(ID) else {
            return;
        };
        let Some(stone) = content
            .state("minecraft:stone")
            .and_then(|s| host.states.get(s))
        else {
            return;
        };
        for _ in 0..config.search.min(pos.y - low) {
            if let Some(old) = region.read(pos)
                && host
                    .states
                    .get(old)
                    .is_some_and(|s| s.replaceable && !s.liquid)
                && let Some(base) = region
                    .read(pos.offset(0, -1, 0))
                    .and_then(|s| host.states.get(s))
                && base.face_sturdy(1)
                && (base.instrument == "basedrum" || base.map_color == stone.map_color)
            {
                region.replace(pos, old, box_state);
                break;
            }
            pos.y -= 1;
        }
        chance -= 1.;
    }
}
