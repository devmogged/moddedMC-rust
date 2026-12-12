//! Quark 4.1-490 SpiralSpireGenerator. Zeta rolls neighboring source chunks
//! independently, then uses one random stream to decorate each target chunk.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    worldgen_features::{self, Feature, Features, Placement, Region, Source, Step},
};

use crate::chorus_generation::{self, JavaRandom, chunk_seeds};

pub(crate) const TAG: u64 = 1892;
const CHUNK: i32 = 16;
// The native region writes one chunk at a time. Replay the same spike from
// the eight adjacent chunks to carry its base and crystal trail across seams.
const REACH: u16 = 24;

struct Config {
    features: Features,
    radius: i32,
    rarity: i32,
}

static CONFIG: OnceLock<Config> = OnceLock::new();
static RENEWABLE: OnceLock<bool> = OnceLock::new();

pub(crate) fn renewable() -> bool {
    RENEWABLE.get() == Some(&true)
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let data = std::fs::read_to_string(moddedmc_api::data_dir().join("spiral-spires.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .unwrap_or_default();
    let _ = RENEWABLE.set(data["enabled"] != false && data["renewableMyalite"] != false);
    let number = |key: &str, default| {
        data[key]
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .unwrap_or(default)
    };
    let radius = number("radius", 15);
    let rarity = number("rarity", 200);
    if data["enabled"] == false || radius <= 0 || rarity <= 0 {
        return Ok(());
    }
    let features = worldgen_features::require()?;
    features.require_generator_biomes()?;
    let _ = CONFIG.set(Config {
        features,
        radius: radius.min(i32::from(worldgen_features::MAX_RADIUS)),
        rarity,
    });
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let Some(config) = CONFIG.get() else {
        return Ok(());
    };
    config.features.register(
        registry,
        &Feature {
            id: "quark:spiral_spires",
            dimensions: &["minecraft:the_end"],
            biomes: &[],
            tag: TAG,
            order: 0,
            radius: REACH,
            step: Step::SurfaceStructures,
            column_biome: false,
            below_base_surface: false,
        },
        chorus_generation::sources,
        chorus_generation::generate,
    )
}

fn seeds(src: Source, config: &Config) -> impl Iterator<Item = (i32, i32)> {
    let seed = chunk_seeds(src.world_seed as i64, TAG as i64);
    let n = (config.radius + CHUNK - 1) / CHUNK;
    (-n..=n)
        .flat_map(move |dx| (-n..=n).map(move |dz| (dx, dz)))
        .filter(move |&(dx, dz)| {
            let (x, z) = (src.chunk_x + dx, src.chunk_z + dz);
            i64::from(x * CHUNK).pow(2) + i64::from(z * CHUNK).pow(2) >= 1050_i64.pow(2)
                && JavaRandom::new(seed(x, z)).next_int(config.rarity) == 0
        })
}

pub(crate) fn candidate(src: Source) -> bool {
    CONFIG
        .get()
        .is_some_and(|config| seeds(src, config).next().is_some())
}

struct Blocks {
    air: [u32; 3],
    end: u32,
    obsidian: [u32; 2],
    normal: u32,
    dusky: u32,
    crystal: u32,
}

impl Blocks {
    fn resolve() -> Option<Self> {
        let content = crate::CONTENT.get()?;
        let dusky = content.state("quark:dusky_myalite")?;
        Some(Self {
            air: [
                content.state("minecraft:air")?,
                content.state("minecraft:cave_air")?,
                content.state("minecraft:void_air")?,
            ],
            end: content.state("minecraft:end_stone")?,
            obsidian: [
                content.state("minecraft:obsidian")?,
                content.state("minecraft:crying_obsidian")?,
            ],
            normal: content.state("quark:myalite").unwrap_or(dusky),
            dusky,
            crystal: content.state("quark:myalite_crystal")?,
        })
    }
}

pub(crate) fn generate(region: &mut Region<'_>, placement: Placement) {
    let src = placement.source;
    if src.chunk_x.abs_diff(placement.chunk_x) > 1 || src.chunk_z.abs_diff(placement.chunk_z) > 1 {
        return;
    }
    let Some((config, blocks)) = CONFIG.get().zip(Blocks::resolve()) else {
        return;
    };
    let seed = chunk_seeds(src.world_seed as i64, TAG as i64);
    let mut random = JavaRandom::new(seed(src.chunk_x, src.chunk_z));
    for (dx, dz) in seeds(src, config) {
        let distance = f64::from(dx * dx + dz * dz) / f64::from(config.radius).powi(2);
        if distance > 0.5 && random.next_double() < 1.5 - distance {
            continue;
        }
        let mut pos = Pos {
            x: src.chunk_x * CHUNK + random.next_int(CHUNK),
            y: 256.min(src.top_y - 1),
            z: src.chunk_z * CHUNK + random.next_int(CHUNK),
        };
        if region.noise_biome_at(pos).as_deref() != Some("minecraft:end_highlands") {
            continue;
        }
        if let Some(top) = region.surface_height(pos.x, pos.z) {
            pos.y = pos.y.min(top - 1);
        }
        while pos.y >= 10 {
            let Some(s) = region.read(pos) else {
                break;
            };
            if s == blocks.end
                || (s == blocks.dusky || s == blocks.normal)
                    && (src.chunk_x, src.chunk_z) != (placement.chunk_x, placement.chunk_z)
            {
                spike(region, placement, &mut random, pos, &blocks);
                break;
            }
            pos.y -= 1;
        }
    }
}

fn spike(
    region: &mut Region<'_>,
    placement: Placement,
    random: &mut JavaRandom,
    base: Pos,
    blocks: &Blocks,
) {
    let height = 50 + random.next_int(20);
    let taper = 5.0 + random.next_double();
    let mut foundation = [false; 5];
    let replay = (placement.source.chunk_x, placement.source.chunk_z)
        != (placement.chunk_x, placement.chunk_z);
    for y in -5..height {
        let Some(state) = region.read(Pos {
            y: base.y + y,
            ..base
        }) else {
            return;
        };
        let stone = state == blocks.end
            || blocks.obsidian.contains(&state)
            || replay && (state == blocks.dusky || state == blocks.normal);
        if !stone && state != blocks.crystal && !blocks.air.contains(&state) {
            return;
        }
        if y < 0 {
            foundation[(y + 5) as usize] = stone;
        }
    }
    let mut put = |dx: i32, dy: i32, dz: i32, state| {
        let pos = Pos {
            x: base.x + dx,
            y: base.y + dy,
            z: base.z + dz,
        };
        if pos.x >> 4 == placement.chunk_x
            && pos.z >> 4 == placement.chunk_z
            && let Some(old) = region.read(pos)
        {
            region.replace(pos, old, state);
        }
    };
    for y in -5..height {
        if y < 0 && !foundation[(y + 5) as usize] {
            continue;
        }
        let angle = ((f64::from(y.max(0)) + 0.5) / (f64::from(height) / taper)).atan();
        let radius = ((std::f64::consts::FRAC_PI_2 - angle) * 4.0).abs().ceil() as i32;
        for x in 1 - radius..radius {
            for z in 1 - radius..radius {
                if x * x + z * z > radius * radius {
                    continue;
                }
                let edge = x.abs() == radius - 1 || z.abs() == radius - 1;
                let state = if edge && f64::from(random.next_float()) < 0.2 {
                    blocks.normal
                } else {
                    blocks.dusky
                };
                put(x, y, z, state);
            }
        }
    }
    let steps = (80 + random.next_int(30)) * 10;
    let fade = ((0.5 + random.next_double() * 0.3) * f64::from(steps)) as i32;
    let mut twist = 0.12 + random.next_double() * 0.16;
    let spread = 0.12 + random.next_double() * 0.04;
    let rise = random.next_double() * 0.2;
    if random.next_boolean() {
        twist = -twist;
    }
    for i in 0..steps {
        let chance = if i > fade {
            1.0 - (i - fade) as f32 / (steps - fade) as f32
        } else {
            1.0
        };
        if random.next_float() < chance {
            let t = f64::from(i);
            let angle = t * twist / 10.0;
            let x = (angle.sin() * t * spread / 10.0) as i32;
            let z = (angle.cos() * t * spread / 10.0) as i32;
            let y = height + (t / 10.0 * rise).round() as i32;
            put(x, y, z, blocks.crystal);
        }
    }
}
