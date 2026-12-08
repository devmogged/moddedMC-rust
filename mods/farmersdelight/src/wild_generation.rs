use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::Content,
    tags::{self, Tags},
    worldgen_features::{self, Feature, Features, Placement, Region, Source, Step},
};
use rand::{Rng, SeedableRng, rngs::StdRng};

use crate::crops::offset;

pub(super) const VILLAGE_COMPOST_HEAPS: [(&str, u32); 5] = [
    ("plains", 5),
    ("snowy", 3),
    ("savanna", 4),
    ("desert", 3),
    ("taiga", 4),
];

// Resolved from the 1.21.1 vanilla biome registry, NeoForge common tags, and
// Farmer's Delight 1.3.4 modifiers. Native feature registration uses biome IDs.
const BEACH: &[&str] = &["minecraft:beach", "minecraft:snowy_beach"];
const TEMPERATE: &[&str] = &[
    "minecraft:beach",
    "minecraft:birch_forest",
    "minecraft:cherry_grove",
    "minecraft:cold_ocean",
    "minecraft:dark_forest",
    "minecraft:deep_cold_ocean",
    "minecraft:deep_dark",
    "minecraft:deep_frozen_ocean",
    "minecraft:deep_lukewarm_ocean",
    "minecraft:deep_ocean",
    "minecraft:dripstone_caves",
    "minecraft:flower_forest",
    "minecraft:forest",
    "minecraft:lukewarm_ocean",
    "minecraft:mangrove_swamp",
    "minecraft:meadow",
    "minecraft:ocean",
    "minecraft:old_growth_birch_forest",
    "minecraft:plains",
    "minecraft:river",
    "minecraft:sunflower_plains",
    "minecraft:swamp",
    "minecraft:warm_ocean",
];
const COOL: &[&str] = &[
    "minecraft:old_growth_pine_taiga",
    "minecraft:old_growth_spruce_taiga",
    "minecraft:stony_shore",
    "minecraft:taiga",
    "minecraft:windswept_forest",
    "minecraft:windswept_gravelly_hills",
    "minecraft:windswept_hills",
];
const HOT_DRY: &[&str] = &[
    "minecraft:badlands",
    "minecraft:desert",
    "minecraft:eroded_badlands",
    "minecraft:mushroom_fields",
    "minecraft:savanna",
    "minecraft:savanna_plateau",
    "minecraft:stony_peaks",
    "minecraft:warm_ocean",
    "minecraft:windswept_savanna",
    "minecraft:wooded_badlands",
];
const WET: &[&str] = &[
    "minecraft:bamboo_jungle",
    "minecraft:beach",
    "minecraft:jungle",
    "minecraft:mangrove_swamp",
    "minecraft:sparse_jungle",
    "minecraft:swamp",
];
const MUSHROOM: &[&str] = &["minecraft:mushroom_fields"];
const SAND: &str = "minecraft:sand";
const DIRT: &str = "farmersdelight:dirt";
const TERRAIN: &str = "farmersdelight:terrain";
const MYCELIUM: &str = "minecraft:mycelium";
const SHRUB: &str = "farmersdelight:sandy_shrub";
const RICE: &str = "farmersdelight:wild_rice";
const PATCH_TRIES: usize = 64;
const RICE_TRIES: usize = 96;
const SPREAD: i32 = 6;
const RICE_SPREAD: i32 = 7;
const Y_SPREAD: i32 = 3;

struct Patch {
    feature: &'static str,
    block: &'static str,
    secondary: &'static str,
    floor: &'static str,
    biomes: &'static [&'static str],
    chance: u32,
}

const PATCHES: &[Patch] = &[
    Patch {
        feature: "patch_brown_mushroom_colony",
        block: "brown_mushroom_colony",
        secondary: "minecraft:brown_mushroom",
        floor: MYCELIUM,
        biomes: MUSHROOM,
        chance: 15,
    },
    Patch {
        feature: "patch_red_mushroom_colony",
        block: "red_mushroom_colony",
        secondary: "minecraft:red_mushroom",
        floor: MYCELIUM,
        biomes: MUSHROOM,
        chance: 15,
    },
    Patch {
        feature: "patch_wild_beetroots",
        block: "wild_beetroots",
        secondary: SHRUB,
        floor: SAND,
        biomes: BEACH,
        chance: 30,
    },
    Patch {
        feature: "patch_wild_cabbages",
        block: "wild_cabbages",
        secondary: SHRUB,
        floor: SAND,
        biomes: BEACH,
        chance: 30,
    },
    Patch {
        feature: "patch_wild_carrots",
        block: "wild_carrots",
        secondary: "minecraft:short_grass",
        floor: DIRT,
        biomes: TEMPERATE,
        chance: 120,
    },
    Patch {
        feature: "patch_wild_onions",
        block: "wild_onions",
        secondary: "minecraft:allium",
        floor: DIRT,
        biomes: TEMPERATE,
        chance: 120,
    },
    Patch {
        feature: "patch_wild_potatoes",
        block: "wild_potatoes",
        secondary: "minecraft:fern",
        floor: DIRT,
        biomes: COOL,
        chance: 100,
    },
    Patch {
        feature: "patch_wild_rice",
        block: "wild_rice",
        secondary: "",
        floor: DIRT,
        biomes: WET,
        chance: 20,
    },
    Patch {
        feature: "patch_wild_tomatoes",
        block: "wild_tomatoes",
        secondary: "minecraft:dead_bush",
        floor: TERRAIN,
        biomes: HOT_DRY,
        chance: 100,
    },
];

struct Host {
    generation: Features,
    tags: Tags,
}
static HOST: OnceLock<Host> = OnceLock::new();

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    let generation = worldgen_features::require()?;
    generation.require_terrain()?;
    generation.require_pool_templates()?;
    let _ = HOST.set(Host {
        generation,
        tags: tags::require()?,
    });
    Ok(())
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
    // VillageStructures adds one weighted compost heap to each vanilla house pool.
    if crate::config::get().world.generate_village_compost_heaps {
        for (biome, weight) in VILLAGE_COMPOST_HEAPS {
            host.generation.add_pool_template(
                reg,
                &format!("minecraft:village/{biome}/houses"),
                &format!("farmersdelight:village/houses/{biome}_compost_pile"),
                weight,
                false,
            )?;
        }
    }
    for (index, patch) in PATCHES.iter().enumerate() {
        host.generation.register(
            reg,
            &Feature {
                id: &format!("farmersdelight:{}", patch.feature),
                dimensions: &["minecraft:overworld"],
                biomes: &[],
                tag: index as u64,
                order: index as i32,
                radius: if patch.block == "wild_rice" {
                    RICE_SPREAD as u16
                } else {
                    SPREAD as u16
                },
                step: Step::VegetalDecoration,
                column_biome: false,
                below_base_surface: false,
            },
            sources,
            generate,
        )?;
    }
    Ok(())
}

fn source_anchor(source: Source, patch: &Patch, rng: &mut StdRng) -> Option<Pos> {
    rng.random_ratio(1, patch.chance).then(|| Pos {
        x: source.chunk_x * 16 + rng.random_range(0..16),
        y: source.top_y - 1,
        z: source.chunk_z * 16 + rng.random_range(0..16),
    })
}

fn sources(source: Source) -> Vec<Pos> {
    let Some(patch) = PATCHES.get(source.tag as usize) else {
        return Vec::new();
    };
    source_anchor(source, patch, &mut StdRng::seed_from_u64(source.seed))
        .into_iter()
        .collect()
}

fn attempt(rng: &mut StdRng, origin: Pos, xz: i32) -> Pos {
    let mut delta = |spread| rng.random_range(0..=spread) - rng.random_range(0..=spread);
    offset(origin, delta(xz), delta(Y_SPREAD), delta(xz))
}

fn matches(content: Content, state: u32, ids: &[String]) -> bool {
    content.describe_state(state).is_some_and(|selector| {
        let id = selector.split('[').next().unwrap_or(&selector);
        ids.iter().any(|allowed| id == allowed)
    })
}

fn generate(region: &mut Region<'_>, placement: Placement) {
    let Some(patch) = PATCHES.get(placement.source.tag as usize) else {
        return;
    };
    let Some((&content, host)) = crate::CONTENT.get().zip(HOST.get()) else {
        return;
    };
    let Some(air) = content.state("minecraft:air") else {
        return;
    };
    let mut rng = StdRng::seed_from_u64(placement.source.seed);
    let Some(mut origin) = source_anchor(placement.source, patch, &mut rng) else {
        return;
    };
    let Some(y) = region.motion_blocking_height(origin.x, origin.z) else {
        return;
    };
    origin.y = y;
    if !region
        .biome_at(origin)
        .is_some_and(|biome| patch.biomes.contains(&biome.as_str()))
    {
        return;
    }
    let mut floors = if patch.floor == MYCELIUM {
        vec![MYCELIUM.to_owned()]
    } else {
        host.tags.values("block", patch.floor).unwrap_or_default()
    };
    if patch.block == "wild_rice" {
        floors.extend(host.tags.values("block", SAND).unwrap_or_default());
        let Some(floor) = region.ocean_floor_height(origin.x, origin.z) else {
            return;
        };
        origin.y = floor;
        rice(region, content, air, &floors, &mut rng, origin);
        return;
    }
    let id = format!("farmersdelight:{}", patch.block);
    let primary: [Option<u32>; 4] = if patch.floor == MYCELIUM {
        std::array::from_fn(|age| content.state(&format!("{id}[age={age}]")))
    } else {
        [content.state(&id); 4]
    };
    let Some(secondary) = content.state(patch.secondary) else {
        return;
    };
    if patch.block == "wild_carrots" {
        let Some(coarse_dirt) = content.state("minecraft:coarse_dirt") else {
            return;
        };
        let replaceable = host
            .tags
            .values("block", "minecraft:replaceable")
            .unwrap_or_default();
        for _ in 0..PATCH_TRIES {
            let floor = attempt(&mut rng, origin, SPREAD);
            let Some(old) = region.read(floor) else {
                continue;
            };
            if matches(content, old, &floors)
                && region
                    .read(offset(floor, 0, 1, 0))
                    .is_some_and(|state| state == air || matches(content, state, &replaceable))
            {
                region.replace(floor, old, coarse_dirt);
            }
        }
    }
    for (spread, variants) in [(SPREAD - 2, primary), (SPREAD, [Some(secondary); 4])] {
        for _ in 0..PATCH_TRIES {
            let pos = attempt(&mut rng, origin, spread);
            let age = if spread == SPREAD - 2 && patch.floor == MYCELIUM {
                rng.random_range(0..4)
            } else {
                0
            };
            if let Some(next) = variants[age]
                && region.read(pos) == Some(air)
                && region
                    .read(offset(pos, 0, -1, 0))
                    .is_some_and(|floor| matches(content, floor, &floors))
            {
                region.replace(pos, air, next);
            }
        }
    }
}

fn rice(
    region: &mut Region<'_>,
    content: Content,
    air: u32,
    floors: &[String],
    rng: &mut StdRng,
    origin: Pos,
) {
    let Some((water, lower, upper)) = content
        .state("minecraft:water[level=0]")
        .zip(content.state(&format!("{RICE}[half=lower,waterlogged=true]")))
        .zip(content.state(&format!("{RICE}[half=upper,waterlogged=false]")))
        .map(|((water, lower), upper)| (water, lower, upper))
    else {
        return;
    };
    for _ in 0..RICE_TRIES {
        let pos = attempt(rng, origin, RICE_SPREAD);
        let top = offset(pos, 0, 1, 0);
        if region.read(pos) != Some(water)
            || region.read(top) != Some(air)
            || !region
                .read(offset(pos, 0, -1, 0))
                .is_some_and(|floor| matches(content, floor, floors))
        {
            continue;
        }
        if region.replace(pos, water, lower) && !region.replace(top, air, upper) {
            region.replace(pos, lower, water);
        }
    }
}
