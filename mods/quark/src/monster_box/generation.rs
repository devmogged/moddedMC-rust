//! Zeta WorldGenHandler and Quark's MonsterBoxGenerator.
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    worldgen_features::{Feature, Placement, Region, Step},
};

use super::{HOST, ID};
use crate::{CONTENT, world_generation as generation};

pub(crate) const TAG: u64 = 0x6d6f_6e73_7465_7200;
const STAGE: Step = Step::UndergroundDecoration;
const CHUNK: i32 = 16;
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
    for (index, dimension) in config.dimensions.iter().enumerate() {
        let id = generation::feature_id(ID, index);
        host.features.register(
            reg,
            &Feature {
                id: &id,
                dimensions: &[dimension],
                biomes: &[],
                tag: TAG + crate::stone_clusters::count_in(dimension),
                order: 6,
                radius: 8,
                step: STAGE,
                column_biome: false,
                below_base_surface: false,
            },
            generation::sources,
            generation::generate,
        )?;
    }
    Ok(())
}

pub(crate) fn generates_in(dimension: &str) -> bool {
    HOST.get()
        .is_some_and(|host| host.config.dimensions.iter().any(|dim| dim == dimension))
}

pub(crate) fn handles(tag: u64) -> bool {
    (TAG..TAG + 256).contains(&tag)
}

pub(crate) fn generate(region: &mut Region<'_>, placement: Placement) {
    let src = placement.source;
    if (src.chunk_x, src.chunk_z) != (placement.chunk_x, placement.chunk_z) {
        return;
    }
    let Some(host) = HOST.get() else { return };
    let config = &host.config;
    let mut rng = generation::decoration_random(src, STAGE, src.tag.wrapping_sub(TAG) as i64);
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
