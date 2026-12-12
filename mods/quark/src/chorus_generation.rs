//! The outer End's multi-chunk Chorus Vegetation patches.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    worldgen_features::{self, Feature, Features, MAX_RADIUS, Placement, Region, Source, Step},
};

use crate::{CONTENT, module_enabled};

const HIGHLANDS: &str = "minecraft:end_highlands";
const MIDLANDS: &str = "minecraft:end_midlands";
const SEED_XOR: i64 = 2093;
const INNER_END_RADIUS: i64 = 1050;
const CHUNK_WIDTH: u16 = 16;
const SEARCH_TOP: i32 = 100;
const SEARCH_BOTTOM: i32 = 40;
const DITHER_START_SQUARED: f64 = 36.0;

struct Config {
    rarity: i32,
    radius: u16,
    chunk_attempts: u32,
    highlands_chance: f64,
    midlands_chance: f64,
    other_end_biomes_chance: f64,
}

impl Config {
    fn load() -> Self {
        let data = std::fs::read_to_string(moddedmc_api::data_dir().join("chorus-vegetation.json"))
            .ok()
            .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok());
        let field = |name| data.as_ref().and_then(|config| config.get(name));
        let chance = |name, default| {
            field(name)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(default)
        };
        let radius = field("radius")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(7);
        if radius > i64::from(MAX_RADIUS) {
            moddedmc_api::error(&format!(
                "quark: chorus vegetation radius {radius} exceeds {MAX_RADIUS}; using {MAX_RADIUS}"
            ));
        }
        Self {
            rarity: field("rarity")
                .and_then(serde_json::Value::as_i64)
                .and_then(|rarity| i32::try_from(rarity).ok())
                .unwrap_or(150),
            radius: radius.clamp(0, i64::from(MAX_RADIUS)) as u16,
            chunk_attempts: field("chunkAttempts")
                .and_then(serde_json::Value::as_u64)
                .and_then(|attempts| u32::try_from(attempts).ok())
                .unwrap_or(120),
            highlands_chance: chance("highlandsChance", 1.0),
            midlands_chance: chance("midlandsChance", 0.2),
            other_end_biomes_chance: chance("otherEndBiomesChance", 0.0),
        }
    }

    fn chance(&self, biome: &str) -> f64 {
        match biome {
            HIGHLANDS => self.highlands_chance,
            MIDLANDS => self.midlands_chance,
            _ => self.other_end_biomes_chance,
        }
    }
}

struct Host {
    features: Features,
    config: Config,
}

static HOST: OnceLock<Host> = OnceLock::new();

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    if module_enabled("chorus-vegetation.json") {
        let config = Config::load();
        if config.radius == 0 || config.rarity <= 0 {
            return Ok(());
        }
        let features = worldgen_features::require()?;
        features.require_generator_biomes()?;
        let _ = HOST.set(Host { features, config });
    }
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let Some(host) = HOST.get() else {
        return Ok(());
    };
    host.features.register(
        registry,
        &Feature {
            id: "quark:chorus_vegetation",
            dimensions: &["minecraft:the_end"],
            biomes: &[],
            tag: 0,
            order: 0,
            radius: host.config.radius.next_multiple_of(CHUNK_WIDTH),
            step: Step::VegetalDecoration,
            column_biome: false,
            below_base_surface: false,
        },
        sources,
        generate,
    )
}

pub(crate) fn chunk_seeds(world_seed: i64, salt: i64) -> impl Fn(i32, i32) -> i64 {
    let mut world_random = JavaRandom::new(world_seed);
    let x_seed = world_random.next_long();
    let z_seed = world_random.next_long();
    move |x, z| {
        x_seed
            .wrapping_mul(i64::from(x))
            .wrapping_add(z_seed.wrapping_mul(i64::from(z)))
            ^ world_seed
            ^ salt
    }
}

pub(crate) fn sources(source: Source) -> Vec<Pos> {
    if source.tag == crate::spiral_spires::TAG && !crate::spiral_spires::candidate(source) {
        return Vec::new();
    }
    vec![Pos {
        x: source.chunk_x * 16 + 8,
        y: source.bottom_y,
        z: source.chunk_z * 16 + 8,
    }]
}

pub(crate) fn generate(region: &mut Region<'_>, placement: Placement) {
    if placement.source.tag == crate::monster_box::TAG {
        return crate::monster_box::generate(region, placement);
    }
    if placement.source.tag == crate::spiral_spires::TAG {
        return crate::spiral_spires::generate(region, placement);
    }
    let src = placement.source;
    // Zeta shares one random stream among all sources that decorate the target chunk.
    if (src.chunk_x, src.chunk_z) != (placement.chunk_x, placement.chunk_z) {
        return;
    }
    let Some((content, host)) = CONTENT.get().zip(HOST.get()) else {
        return;
    };
    let [Some(end_stone), Some(weeds), Some(twist)] = [
        "minecraft:end_stone",
        "quark:chorus_weeds",
        "quark:chorus_twist",
    ]
    .map(|id| content.state(id)) else {
        return;
    };
    let air =
        ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"].map(|id| content.state(id));
    let chunk_seed = chunk_seeds(src.world_seed as i64, SEED_XOR);
    let mut random = JavaRandom::new(chunk_seed(src.chunk_x, src.chunk_z));
    let chunk_radius = i32::from(host.config.radius.div_ceil(CHUNK_WIDTH));
    for x in src.chunk_x - chunk_radius..=src.chunk_x + chunk_radius {
        for z in src.chunk_z - chunk_radius..=src.chunk_z + chunk_radius {
            let corner = Pos {
                x: x * 16,
                y: src.top_y - 1,
                z: z * 16,
            };
            if i64::from(corner.x).pow(2) + i64::from(corner.z).pow(2) < INNER_END_RADIUS.pow(2)
                || JavaRandom::new(chunk_seed(x, z)).next_int(host.config.rarity) != 0
                || region.noise_biome_at(corner).as_deref() != Some(HIGHLANDS)
            {
                continue;
            }
            for _ in 0..host.config.chunk_attempts {
                let mut place = Pos {
                    x: src.chunk_x * 16 + random.next_int(16),
                    y: src.top_y - 1,
                    z: src.chunk_z * 16 + random.next_int(16),
                };
                let Some(biome) = region.noise_biome_at(place) else {
                    continue;
                };
                let mut chance = host.config.chance(&biome);
                let distance =
                    f64::from(place.x - corner.x).powi(2) + f64::from(place.z - corner.z).powi(2);
                if distance > DITHER_START_SQUARED {
                    chance *= 1.0
                        - ((distance - DITHER_START_SQUARED) / 50.0).atan()
                            / std::f64::consts::FRAC_PI_2;
                }
                if chance <= 0.0 || random.next_double() >= chance {
                    continue;
                }
                place.y = SEARCH_TOP;
                while place.y > SEARCH_BOTTOM && region.read(place) != Some(end_stone) {
                    place.y -= 1;
                }
                if region.read(place) == Some(end_stone) {
                    place.y += 1;
                    if let Some(old) = region.read(place).filter(|old| air.contains(&Some(*old))) {
                        let plant = if random.next_double() < 0.1 {
                            twist
                        } else {
                            weeds
                        };
                        region.replace(place, old, plant);
                    }
                }
            }
        }
    }
}

pub(crate) struct JavaRandom(u64);

impl JavaRandom {
    const MULTIPLIER: u64 = 0x5deece66d;
    const MASK: u64 = (1 << 48) - 1;

    pub(crate) fn new(seed: i64) -> Self {
        Self((seed as u64 ^ Self::MULTIPLIER) & Self::MASK)
    }

    fn next(&mut self, bits: u32) -> u32 {
        self.0 = self.0.wrapping_mul(Self::MULTIPLIER).wrapping_add(11) & Self::MASK;
        (self.0 >> (48 - bits)) as u32
    }

    pub(crate) fn next_int(&mut self, bound: i32) -> i32 {
        if bound & (bound - 1) == 0 {
            return ((i64::from(bound) * i64::from(self.next(31))) >> 31) as i32;
        }
        loop {
            let bits = self.next(31) as i32;
            let value = bits % bound;
            if (bits - value).wrapping_add(bound - 1) >= 0 {
                return value;
            }
        }
    }

    pub(crate) fn next_long(&mut self) -> i64 {
        let high = i64::from(self.next(32) as i32) << 32;
        high.wrapping_add(i64::from(self.next(32) as i32))
    }

    pub(crate) fn next_float(&mut self) -> f32 {
        self.next(24) as f32 / (1u32 << 24) as f32
    }

    pub(crate) fn next_boolean(&mut self) -> bool {
        self.next(1) != 0
    }

    pub(crate) fn next_double(&mut self) -> f64 {
        let bits = (u64::from(self.next(26)) << 27) | u64::from(self.next(27));
        bits as f64 / (1u64 << 53) as f64
    }
}
