//! NetherObsidianSpikesModule and ObsidianSpikeGenerator, Quark 4.1-490.
use std::{collections::HashSet, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    resources::{self, Resources},
    worldgen_block_entities::{self, BlockEntities},
    worldgen_features::{self, Feature, Features, Placement, Region, Source, Step},
    worldgen_sampling::{self, Sampling},
};

use crate::{
    CONTENT,
    world_generation::{self, JavaRandom},
};

pub(crate) const TAG: u64 = 0x7370_696b_6500_0000;
const STEP: Step = Step::UndergroundDecoration;
const SIDES: [(i32, i32); 4] = [(0, -1), (0, 1), (-1, 0), (1, 0)];

struct Config {
    chance: f64,
    big: f64,
    crying: f64,
    tries: i32,
    depth: i32,
    spawners: bool,
    lantern: bool,
    dimensions: Vec<String>,
}

fn config(file: &str) -> serde_json::Value {
    std::fs::read_to_string(moddedmc_api::data_dir().join(file))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

impl Config {
    fn load() -> Option<Self> {
        let data = config("nether-obsidian-spikes.json");
        let chance = |key: &str, default| data[key].as_f64().unwrap_or(default).clamp(0., 1.);
        let count = |key: &str, default| {
            data[key]
                .as_i64()
                .and_then(|v| i32::try_from(v).ok())
                .unwrap_or(default)
        };
        let chance_per_chunk = chance("chancePerChunk", 0.1);
        let tries = count("triesPerChunk", 4).clamp(0, 256);
        let dimensions = world_generation::dimensions(&data["dimensions"], "minecraft:the_nether");
        if data["enabled"] == false || chance_per_chunk == 0. || tries == 0 || dimensions.is_empty()
        {
            return None;
        }

        Some(Self {
            chance: chance_per_chunk,
            tries,
            depth: count("spikeDepth", 5).max(1),
            big: chance("bigSpikeChance", 0.03),
            crying: chance("cryingObsidianChance", 0.05),
            spawners: data["bigSpikeSpawners"] != false,
            lantern: crate::compressed_properties::blaze_lantern_enabled(),
            dimensions,
        })
    }
}

struct Host {
    cfg: Config,
    features: Features,
    entities: BlockEntities,
    sampling: Sampling,
    resources: Resources,
}

struct States {
    lava: u32,
    obsidian: u32,
    crying: u32,
    light: u32,
    spawner: u32,
    chest: u32,
    blaze: Vec<u8>,
    loot: Vec<u8>,
    sea: i32,
}

static HOST: OnceLock<Host> = OnceLock::new();
static STATES: OnceLock<Option<States>> = OnceLock::new();

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    if let Some(cfg) = Config::load() {
        let _ = HOST.set(Host {
            cfg,
            features: worldgen_features::require()?,
            entities: worldgen_block_entities::require()?,
            sampling: worldgen_sampling::require()?,
            resources: resources::require()?,
        });
    }
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let Some(host) = HOST.get() else {
        return Ok(());
    };
    for (index, dimension) in host.cfg.dimensions.iter().enumerate() {
        let id = world_generation::feature_id("quark:nether_obsidian_spikes", index);
        let preceding = crate::stone_clusters::count_in(dimension)
            + u64::from(crate::monster_box::generates_in(dimension));
        host.features.register(
            reg,
            &Feature {
                id: &id,
                dimensions: &[dimension],
                biomes: &[],
                tag: TAG + preceding,
                order: 10,
                radius: 9,
                step: STEP,
                column_biome: false,
                below_base_surface: false,
            },
            world_generation::sources,
            world_generation::generate,
        )?;
    }
    Ok(())
}

pub(crate) fn handles(tag: u64) -> bool {
    (TAG..TAG + 256).contains(&tag)
}

impl States {
    fn resolve(host: &Host) -> Option<Self> {
        let content = CONTENT.get()?;
        // Vanilla 26.3 worldgen/noise_settings/nether.json supplies 32 unless a pack overrides it.
        let sea = host
            .resources
            .read("minecraft:worldgen/noise_settings/nether.json")
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .and_then(|data| i32::try_from(data["sea_level"].as_i64()?).ok())
            .unwrap_or(32);
        Some(Self {
            sea,
            lava: content.state("minecraft:lava")?,
            obsidian: content.state("minecraft:obsidian")?,
            crying: content.state("minecraft:crying_obsidian")?,
            light: content.state(if host.cfg.lantern {
                "quark:blaze_lantern"
            } else {
                "minecraft:glowstone"
            })?,
            spawner: content.state("minecraft:spawner")?,
            chest: content.state("minecraft:chest")?,
            blaze: fastnbt::to_bytes(
                &fastnbt::nbt!({"SpawnData":{"entity":{"id":"minecraft:blaze"}}}),
            )
            .ok()?,
            loot: fastnbt::to_bytes(&fastnbt::nbt!({"LootTable":"minecraft:chests/nether_bridge"}))
                .ok()?,
        })
    }
}

fn random(source: Source) -> Option<JavaRandom> {
    let host = HOST.get()?;
    let mut rng = world_generation::decoration_random(source, STEP, (source.tag - TAG) as i64);
    (f64::from(rng.next_float()) < host.cfg.chance).then_some(rng)
}

pub(crate) fn candidate(source: Source) -> bool {
    random(source).is_some()
}

pub(crate) fn generate(region: &mut Region<'_>, placement: Placement) {
    let src = placement.source;
    let Some(host) = HOST.get() else { return };
    let Some(mut rng) = random(src) else { return };
    let Some(states) = STATES.get_or_init(|| States::resolve(host)) else {
        return;
    };
    let sea = states.sea.min(src.top_y - 1);
    let bottom = sea.saturating_sub(10).max(src.bottom_y + 1);
    if bottom >= sea {
        return;
    }
    let mut builder = Builder {
        region,
        host,
        states,
        target: (placement.chunk_x, placement.chunk_z),
        bottom_y: src.bottom_y,
        rng: &mut rng,
        written: HashSet::new(),
    };
    for _ in 0..host.cfg.tries {
        let x = src.chunk_x * 16 + builder.rng.next_int(16);
        let z = src.chunk_z * 16 + builder.rng.next_int(16);
        for y in (bottom + 1..=sea).rev() {
            let pos = Pos { x, y, z };
            let Some((id, state)) = builder.read(pos) else {
                continue;
            };
            if state.default_state == states.lava {
                let shape = Spike::roll(host, builder.rng);
                builder.place(pos, shape);
                break;
            }
            // The source chunk may have finished first. Recover its lava
            // height only where this roll predicts the existing tip.
            if builder.neighbor_stone(pos, id) {
                let mut preview = builder.rng.clone();
                let shape = Spike::roll(host, &mut preview);
                let tip = pos.offset(0, shape.height() - 1, 0);
                if builder
                    .read(tip)
                    .is_some_and(|(id, _)| builder.neighbor_stone(tip, id))
                    && builder.replaceable(tip.offset(0, 1, 0))
                    && builder.valid(pos, &shape)
                {
                    *builder.rng = preview;
                    builder.build(pos, shape);
                    break;
                }
            }
        }
    }
}

struct Spike {
    bottom: i32,
    middle: i32,
    top: i32,
    reward: bool,
}

impl Spike {
    fn roll(host: &Host, rng: &mut JavaRandom) -> Self {
        let mut bottom = 3 + rng.next_int(3);
        let mut middle = 2 + rng.next_int(4);
        let mut top = 2 + rng.next_int(3);
        let large = f64::from(rng.next_float()) < host.cfg.big;
        if large {
            bottom += 7;
            middle += 8;
            top += 4;
        }
        Self {
            bottom,
            middle,
            top,
            reward: large && host.cfg.spawners,
        }
    }

    fn height(&self) -> i32 {
        self.bottom + self.middle + self.top
    }

    fn contains(&self, x: i32, y: i32, z: i32) -> bool {
        if y <= self.bottom {
            x.abs() <= 1 && z.abs() <= 1
        } else if y < self.bottom + self.middle {
            x.abs() + z.abs() <= 1
        } else {
            y < self.height() && x == 0 && z == 0
        }
    }
}

struct Builder<'a, 'w> {
    region: &'a mut Region<'w>,
    host: &'a Host,
    states: &'a States,
    target: (i32, i32),
    bottom_y: i32,
    rng: &'a mut JavaRandom,
    // A neighboring source can place multiple spikes. Reproduce its earlier
    // writes for this pass without mutating an already generated neighbor.
    written: HashSet<Pos>,
}

impl Builder<'_, '_> {
    fn read(&self, pos: Pos) -> Option<(u32, worldgen_sampling::TerrainState)> {
        let id = if self.written.contains(&pos) {
            self.states.obsidian
        } else {
            self.region.read(pos)?
        };
        Some((id, self.host.sampling.terrain_state(id)?))
    }

    fn replaceable(&self, pos: Pos) -> bool {
        self.read(pos).is_some_and(|(_, state)| state.replaceable)
    }

    fn neighbor_stone(&self, pos: Pos, id: u32) -> bool {
        (pos.x >> 4, pos.z >> 4) != self.target
            && !self.written.contains(&pos)
            && (id == self.states.obsidian || id == self.states.crying)
    }

    fn valid(&self, base: Pos, shape: &Spike) -> bool {
        // An adjacent chunk may already contain its own slice of the same
        // spike. Only accept that material inside the exact rolled outline.
        (-2..=2).all(|x| {
            (-2..=2).all(|z| {
                (0..shape.height() + 2).all(|y| {
                    let pos = base.offset(x, y, z);
                    let Some((id, state)) = self.read(pos) else {
                        return false;
                    };
                    if state.replaceable {
                        return true;
                    }
                    if !shape.contains(x, y, z) || (pos.x >> 4, pos.z >> 4) == self.target {
                        return false;
                    }
                    if shape.reward && x == 0 && z == 0 {
                        match y - shape.bottom - shape.middle {
                            0 => return id == self.states.light,
                            -1 => return state.default_state == self.states.spawner,
                            -2 => return state.default_state == self.states.chest,
                            _ => {}
                        }
                    }
                    self.neighbor_stone(pos, id)
                })
            })
        })
    }

    fn stone(&mut self, pos: Pos) {
        let next = if f64::from(self.rng.next_float()) < self.host.cfg.crying {
            self.states.crying
        } else {
            self.states.obsidian
        };
        if (pos.x >> 4, pos.z >> 4) != self.target {
            self.written.insert(pos);
        } else if let Some(old) = self.region.read(pos) {
            self.region.replace(pos, old, next);
        }
    }

    fn base(&mut self, pos: Pos, height: i32) {
        let mut depth = 0;
        for y in (self.bottom_y + 1..=pos.y + height).rev() {
            let mut open = false;
            for x in -1..=1 {
                for z in -1..=1 {
                    let cell = Pos {
                        x: pos.x + x,
                        y,
                        z: pos.z + z,
                    };
                    if let Some((_, state)) = self.read(cell) {
                        open |=
                            state.replaceable || (!open && self.replaceable(cell.offset(0, -1, 0)));
                        if !state.unbreakable {
                            self.stone(cell);
                        }
                    }
                }
            }
            depth = if open { 0 } else { depth + 1 };
            if depth >= self.host.cfg.depth {
                break;
            }
        }
    }

    fn reward(&mut self, cap: Pos) {
        if (cap.x >> 4, cap.z >> 4) != self.target {
            return;
        }
        if let Some(old) = self.region.read(cap) {
            self.region.replace(cap, old, self.states.light);
        }
        for (dy, id, data) in [
            (-1, self.states.spawner, &self.states.blaze),
            (-2, self.states.chest, &self.states.loot),
        ] {
            let cell = cap.offset(0, dy, 0);
            if let Some(old) = self.region.read(cell) {
                self.host
                    .entities
                    .replace_generated(self.region, cell, old, id, data);
            }
        }
    }

    fn place(&mut self, pos: Pos, shape: Spike) {
        if self.valid(pos, &shape) {
            self.build(pos, shape);
        }
    }

    fn build(&mut self, pos: Pos, shape: Spike) {
        let Spike {
            bottom,
            middle,
            top,
            reward,
        } = shape;
        self.base(pos, bottom);
        for i in 0..middle {
            let layer = pos.offset(0, bottom + i, 0);
            self.stone(layer);
            for (dx, dz) in SIDES {
                self.stone(layer.offset(dx, 0, dz));
            }
        }
        for i in 0..top {
            let cap = pos.offset(0, bottom + middle + i, 0);
            self.stone(cap);
            if i == 0 && reward {
                self.reward(cap)
            }
        }
    }
}
