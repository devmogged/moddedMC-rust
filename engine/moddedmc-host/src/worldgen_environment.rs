//! Registry-backed biome and vegetation queries for native world generators.
use std::{ffi::c_void, io::Cursor};

use moddedmc_api::abi::{self, BiomeWeather, Pos, Str, WorldgenEnvironmentV1};
use pumpkin_core::data::datapack::dynamic_registry_manager::DynamicRegistryManager;
use pumpkin_data::{BlockStateId, biome::Biome};
use pumpkin_nbt::{
    Nbt,
    deserializer::{NbtReadHelperJava, NbtStreamReader},
};
use pumpkin_util::random::{
    RandomGenerator, RandomImpl, legacy_rand::LegacyRand, xoroshiro128::Xoroshiro,
};
use pumpkin_world::generation::feature::{
    configured_features::{BONE_MEAL_FEATURES, CONFIGURED_FEATURES, ConfiguredFeature},
    placed_features::{Feature, PLACED_FEATURES},
};

use crate::{content::block_pos, native::SERVER};

pub static TABLE: WorldgenEnvironmentV1 = WorldgenEnvironmentV1 {
    size: size_of::<WorldgenEnvironmentV1>(),
    weather,
    is_solid,
    legacy_random,
    region_random,
    next_int,
    next_float,
    bonemeal_plant,
    release_random,
};

fn biome_weather(manager: &DynamicRegistryManager, biome: &str) -> Option<BiomeWeather> {
    // The synced definition includes datapack overrides and freezes with the generator.
    let data = manager.get_entry_data("minecraft:worldgen/biome", biome)?;
    let mut cursor = Cursor::new(data);
    let mut reader = NbtReadHelperJava::new(NbtStreamReader(&mut cursor));
    let root = Nbt::read_unnamed(&mut reader).ok()?.root_tag;
    let temperature = root.get_numeric_float("temperature")?;
    let downfall = root.get_numeric_float("downfall")?;
    if !temperature.is_finite() || !downfall.is_finite() {
        return None;
    }
    Some(BiomeWeather {
        temperature,
        downfall,
        has_precipitation: root.get_bool("has_precipitation")?,
    })
}

unsafe extern "C" fn weather(biome: Str, out: *mut BiomeWeather) -> bool {
    let Some(server) = SERVER.get() else {
        return false;
    };
    if out.is_null() {
        return false;
    }
    let manager = &server.datapack_manager.dynamic_registry_manager;
    // SAFETY: the mod lends the identifier for the duration of this call.
    let Some(value) = biome_weather(manager, unsafe { biome.str() }) else {
        return false;
    };
    // SAFETY: the caller supplies writable storage and we checked for null.
    unsafe { out.write(value) };
    true
}

unsafe extern "C" fn legacy_random(seed: u64) -> *mut c_void {
    Box::into_raw(Box::new(RandomGenerator::Legacy(LegacyRand::from_seed(
        seed,
    ))))
    .cast()
}

unsafe extern "C" fn region_random(seed: u64, x: i32, z: i32) -> *mut c_void {
    // RandomState.getOrCreateRandomFactory(...).at(ChunkPos.getWorldPosition()).
    let random = Xoroshiro::from_seed(seed)
        .next_splitter()
        .split_string("minecraft:worldgen_region_random")
        .next_splitter()
        .split_pos(x.wrapping_mul(16), 0, z.wrapping_mul(16));
    Box::into_raw(Box::new(RandomGenerator::Xoroshiro(random))).cast()
}

unsafe extern "C" fn next_int(raw: *mut c_void, bound: i32) -> i32 {
    if bound <= 0 {
        return -1;
    }
    // SAFETY: the mod exclusively lends a live random handle for this call.
    unsafe { raw.cast::<RandomGenerator>().as_mut() }.map_or(-1, |rng| rng.next_bounded_i32(bound))
}

unsafe extern "C" fn next_float(raw: *mut c_void) -> f32 {
    // SAFETY: the mod exclusively lends a live random handle for this call.
    unsafe { raw.cast::<RandomGenerator>().as_mut() }.map_or(f32::NAN, RandomImpl::next_f32)
}

unsafe extern "C" fn release_random(raw: *mut c_void) {
    if !raw.is_null() {
        // SAFETY: the sole owner returns this host allocation exactly once.
        drop(unsafe { Box::from_raw(raw.cast::<RandomGenerator>()) });
    }
}

fn plant(biome: &Biome, pos: Pos, random: &mut RandomGenerator) -> Option<u32> {
    // Match GrassBlock's ordered feature selection, including location-dependent providers.
    let mut providers = biome
        .features
        .iter()
        .flat_map(|step| step.iter())
        .filter_map(|key| PLACED_FEATURES.get(key))
        .filter_map(|feature| match &feature.feature {
            Feature::Named(key) if BONE_MEAL_FEATURES.contains(key) => Some(key),
            Feature::Named(_) | Feature::Inlined(_) => None,
        });
    let count = i32::try_from(providers.clone().count()).ok()?;
    if count == 0 {
        return None;
    }
    let key = providers.nth(random.next_bounded_i32(count) as usize)?;
    let ConfiguredFeature::SimpleBlock(feature) = CONFIGURED_FEATURES.get(key)? else {
        return None;
    };
    let block = feature.to_place.get_for_bonemeal(random, block_pos(pos))?;
    Some(block.id.as_u32())
}

unsafe extern "C" fn bonemeal_plant(raw: *mut c_void, biome: Str, pos: Pos) -> u32 {
    // SAFETY: the mod exclusively lends a live random handle for this call.
    let Some(random) = (unsafe { raw.cast::<RandomGenerator>().as_mut() }) else {
        return abi::UNLOADED_STATE;
    };
    // SAFETY: the mod lends the identifier for the duration of this call.
    Biome::from_name(unsafe { biome.str() })
        .and_then(|biome| plant(biome, pos, random))
        .unwrap_or(abi::UNLOADED_STATE)
}

unsafe extern "C" fn is_solid(state: u32) -> bool {
    BlockStateId::from_runtime_id(state).is_some_and(|id| id.to_state().is_solid())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::Block;

    #[test]
    fn read_unadjusted_climate_from_synced_registry() {
        let manager = DynamicRegistryManager::default();
        assert_eq!(
            biome_weather(&manager, "minecraft:snowy_taiga"),
            Some(BiomeWeather {
                temperature: -0.5,
                downfall: 0.4,
                has_precipitation: true
            })
        );
        assert_eq!(
            biome_weather(&manager, "minecraft:desert"),
            Some(BiomeWeather {
                temperature: 2.0,
                downfall: 0.0,
                has_precipitation: false
            })
        );
        assert_eq!(biome_weather(&manager, "example:missing"), None);
    }

    #[test]
    fn forest_flower_provider_and_empty_biomes() {
        let pos = Pos {
            x: -2,
            y: 70,
            z: 10,
        };
        // Java Random, nextInt(1) followed by nextInt(3) in flower_default.
        for (seed, block) in [(0, &Block::POPPY), (3, &Block::DANDELION)] {
            // SAFETY: we lend only static identifiers and return our live handle once.
            unsafe {
                let raw = (TABLE.legacy_random)(seed);
                assert_eq!(
                    (TABLE.bonemeal_plant)(raw, Str::from("minecraft:the_end"), pos),
                    abi::UNLOADED_STATE
                );
                assert_eq!(
                    (TABLE.bonemeal_plant)(raw, Str::from("minecraft:forest"), pos),
                    block.default_state.id.as_u32()
                );
                (TABLE.release_random)(raw);
            }
        }
        // SAFETY: only scalar values cross the ABI.
        unsafe {
            assert!((TABLE.is_solid)(Block::GLASS.default_state.id.as_u32()));
            assert!(!(TABLE.is_solid)(abi::UNLOADED_STATE));
        }
    }

    #[test]
    fn region_stream_matches_java_for_negative_chunk() {
        // Java 26.3 XoroshiroRandomSource forked at the chunk's northwest corner.
        // SAFETY: all draws use the same live host allocation until its release.
        unsafe {
            let raw = (TABLE.region_random)(12345, -19, 32);
            assert_eq!((TABLE.next_int)(raw, 0), -1);
            assert_eq!((TABLE.next_int)(raw, 5), 2);
            assert_eq!((TABLE.next_float)(raw), 0.22244364);
            assert_eq!((TABLE.next_int)(raw, 4), 0);
            assert_eq!((TABLE.next_int)(raw, 2), 0);
            assert_eq!((TABLE.next_float)(raw), 0.4005137);
            (TABLE.release_random)(raw);
        }
    }
}
