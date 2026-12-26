//! Immutable samples available before a live world exists.
use std::{ffi::c_void, sync::OnceLock};

use moddedmc_api::abi::{TerrainState, WorldgenSamplingV1};
use pumpkin_data::{BlockStateId, fluid::Fluid};
use pumpkin_util::{noise::simplex::OctaveSimplexNoiseSampler, random::legacy_rand::LegacyRand};

pub static TABLE: WorldgenSamplingV1 = WorldgenSamplingV1 {
    size: size_of::<WorldgenSamplingV1>(),
    create_simplex,
    sample_simplex,
    release_simplex,
    terrain_state,
};

unsafe extern "C" fn create_simplex(seed: i64, first: i32, last: i32) -> *mut c_void {
    if first < -16 || last > 16 || first > last {
        return std::ptr::null_mut();
    }
    let mut random = LegacyRand::from_seed(seed.cast_unsigned());
    let octaves: Vec<_> = (first..=last).collect();
    let noise = OctaveSimplexNoiseSampler::new(&mut random, &octaves);
    Box::into_raw(Box::new(noise)).cast()
}

unsafe extern "C" fn sample_simplex(raw: *const c_void, x: f64, y: f64, use_origin: bool) -> f64 {
    // SAFETY: v1 lends a live host sampler for the duration of this call.
    let Some(noise) = (unsafe { raw.cast::<OctaveSimplexNoiseSampler>().as_ref() }) else {
        return f64::NAN;
    };
    noise.sample(x, y, use_origin)
}

unsafe extern "C" fn release_simplex(raw: *mut c_void) {
    if !raw.is_null() {
        // SAFETY: the owner returns our Box exactly once after the last shared read.
        drop(unsafe { Box::from_raw(raw.cast::<OctaveSimplexNoiseSampler>()) });
    }
}

fn compute_terrain_state(id: BlockStateId) -> TerrainState {
    let block = id.to_state();
    TerrainState {
        default_state: id.to_block().default_state.id.as_u32(),
        air: block.is_air(),
        replaceable: block.is_air() || block.replaceable(),
        solid_render: id.is_solid_render(),
        can_occlude: id.can_occlude(),
        unbreakable: id.to_block().hardness == -1.0,
        water_source: Fluid::of_block_state(id).id == Fluid::WATER.id
            && Fluid::fluid_state_of(id).1.is_source,
    }
}

fn vanilla_terrain_table() -> &'static [TerrainState] {
    static TABLE: OnceLock<Box<[TerrainState]>> = OnceLock::new();
    TABLE.get_or_init(|| {
        (0u16..u16::MAX)
            .map_while(BlockStateId::new)
            .map(compute_terrain_state)
            .collect::<Vec<_>>()
            .into_boxed_slice()
    })
}

unsafe extern "C" fn terrain_state(state: u32, out: *mut TerrainState) -> bool {
    if out.is_null() {
        return false;
    }
    let Some(id) = BlockStateId::from_runtime_id(state) else {
        return false;
    };
    let value = if id.is_vanilla() {
        vanilla_terrain_table()
            .get(usize::from(id.as_u16()))
            .copied()
            .unwrap_or_else(|| compute_terrain_state(id))
    } else {
        compute_terrain_state(id)
    };
    // SAFETY: the caller supplies writable storage for this value.
    unsafe { out.write(value) };
    true
}

#[cfg(test)]
mod tests {
    use std::mem::MaybeUninit;

    use pumpkin_data::Block;

    use super::*;

    #[test]
    fn simplex_matches_java_positive_and_negative_octaves() {
        // Minecraft 1.21.1 PerlinSimplexNoise, including reseeding above octave zero.
        // SAFETY: we use only the live handle returned by this table and release it once.
        let (plain, shifted) = unsafe {
            assert!((TABLE.create_simplex)(0, -17, 0).is_null());
            assert!((TABLE.create_simplex)(0, 2, 1).is_null());
            let raw = (TABLE.create_simplex)(-1_504_156_436, -4, 4);
            assert!(!raw.is_null());
            let plain = (TABLE.sample_simplex)(raw, -23.75, 292.8125, false);
            let shifted = (TABLE.sample_simplex)(raw, 0.375, -5.25, true);
            (TABLE.release_simplex)(raw);
            (plain, shifted)
        };
        assert!((plain - -0.328_338_579_653_619_4).abs() < 1e-12, "{plain}");
        assert!(
            (shifted - 0.258_827_848_693_489_9).abs() < 1e-12,
            "{shifted}"
        );
    }

    #[test]
    fn terrain_recognizes_sources_and_rejects_unloaded_cells() {
        let mut result = MaybeUninit::uninit();
        // SAFETY: result is writable and only read after a successful lookup.
        unsafe {
            assert!(!(TABLE.terrain_state)(u32::MAX, result.as_mut_ptr()));
            let water = Block::WATER.default_state.id.as_u32();
            assert!((TABLE.terrain_state)(water, result.as_mut_ptr()));
            let source = result.assume_init();
            assert!(source.water_source && source.replaceable && !source.air);
            let bedrock = Block::BEDROCK.default_state.id.as_u32();
            assert!((TABLE.terrain_state)(bedrock, result.as_mut_ptr()));
            let floor = result.assume_init();
            assert!(floor.unbreakable && floor.solid_render && !floor.replaceable);
        }
    }

    #[test]
    fn vanilla_terrain_table_matches_direct_computation() {
        let table = vanilla_terrain_table();
        assert!(!table.is_empty());
        for (raw, cached) in table.iter().enumerate() {
            let id = BlockStateId::new(raw as u16);
            assert!(id.is_some());
            let Some(id) = id else { continue };
            let direct = compute_terrain_state(id);
            assert_eq!(cached.default_state, direct.default_state);
            assert_eq!(cached.air, direct.air);
            assert_eq!(cached.replaceable, direct.replaceable);
            assert_eq!(cached.solid_render, direct.solid_render);
            assert_eq!(cached.can_occlude, direct.can_occlude);
            assert_eq!(cached.unbreakable, direct.unbreakable);
            assert_eq!(cached.water_source, direct.water_source);
        }
    }
}
