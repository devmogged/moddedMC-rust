//! The raw ocean-trench pieces in Alex's Caves 2.0.2.
use std::{collections::HashMap, sync::OnceLock};

use moddedmc_api::{
    Pos,
    abi::{ProceduralStructureStart, StructureTerrainCell},
    tags::{self, Tags},
    worldgen_procedural_structures::{Piece, PieceContext, Start},
};

use super::{
    caves::{CHUNK_SIZE, DIRECTIONS, biome_distance, div_ceil, smooth_min},
    noise::{surface_noise, surface_noise_2d},
};

pub(super) const ID: &str = "alexscaves:ocean_trench";
const BIOME: &str = "alexscaves:abyssal_chasm";
const TRENCH_BOTTOM: i32 = -64;
const TRENCH_TOP: i32 = 100;
const CENTER_Y: i32 = -16;
const PAYLOAD_SIZE: usize = 19;
const WALLS: [[i32; 2]; 5] = [[0, 0], [0, -1], [1, 0], [0, 1], [-1, 0]];

pub(super) fn start(region: &mut Start<'_>, context: ProceduralStructureStart) -> Option<Pos> {
    let center = Pos {
        x: context.chunk_x * CHUNK_SIZE,
        y: CENTER_Y,
        z: context.chunk_z * CHUNK_SIZE,
    };
    let below = biome_distance(region, center, DIRECTIONS[0], 64, BIOME) + 16;
    let ground = Pos {
        y: CENTER_Y - below + 2,
        ..center
    };
    let radius = DIRECTIONS[2..]
        .iter()
        .map(|&dxz| biome_distance(region, ground, dxz, 150, BIOME) + 32)
        .sum::<i32>()
        / 4;
    let width_chunks = div_ceil(radius + CHUNK_SIZE, 2 * CHUNK_SIZE) + 3;
    let bottom = TRENCH_BOTTOM.max(context.bottom_y);
    let top = TRENCH_TOP.min(context.top_y - 1);
    if bottom > top {
        return None;
    }
    let tags = tags::require().ok()?;
    let frozen_biomes = tags.values("worldgen/biome", "alexscaves:trench_ignores_stone_in")?;
    for a in -width_chunks..=width_chunks {
        for b in -width_chunks..=width_chunks {
            let min = Pos {
                x: center.x + CHUNK_SIZE * a,
                y: bottom,
                z: center.z + CHUNK_SIZE * b,
            };
            let max = Pos {
                x: min.x + 15,
                y: top,
                z: min.z + 15,
            };
            let mut frozen = 0u16;
            for x in 0..4 {
                for z in 0..4 {
                    let quart = Pos {
                        x: (min.x >> 2) + x,
                        y: (context.sea_level + 5) >> 2,
                        z: (min.z >> 2) + z,
                    };
                    if region
                        .biome(quart)
                        .is_some_and(|id| frozen_biomes.iter().any(|s| s == id))
                    {
                        frozen |= 1 << (x * 4 + z);
                    }
                }
            }
            let mut payload = [0; PAYLOAD_SIZE];
            payload[0] = 1;
            // The release retains a vertical radius in its superclass, but the
            // trench's carve uses only world/sea height and its horizontal profile.
            let (words, _) = payload[1..17].as_chunks_mut::<4>();
            for (word, value) in
                words
                    .iter_mut()
                    .zip([center.x, center.z, radius, context.sea_level])
            {
                *word = value.to_le_bytes();
            }
            payload[17..].copy_from_slice(&frozen.to_le_bytes());
            if !region.add_piece(min, max, &payload) {
                return None;
            }
        }
    }
    Some(Pos {
        x: center.x + 8,
        z: center.z + 8,
        ..center
    })
}

struct States {
    water: u32,
    bedrock: u32,
    tuff: u32,
    magma: u32,
    stone: u32,
    deepslate: u32,
    abyssmarine: u32,
    muck: u32,
}

fn states() -> Option<&'static States> {
    static STATES: OnceLock<Option<States>> = OnceLock::new();
    STATES
        .get_or_init(|| {
            let content = crate::CONTENT.get()?;
            Some(States {
                water: content.state("minecraft:water[level=0]")?,
                bedrock: content.state("minecraft:bedrock")?,
                tuff: content.state("minecraft:tuff")?,
                magma: content.state("minecraft:magma_block")?,
                stone: content.state("minecraft:stone")?,
                deepslate: content.state("minecraft:deepslate")?,
                abyssmarine: content.state("alexscaves:abyssmarine")?,
                muck: content.state("alexscaves:muck")?,
            })
        })
        .as_ref()
}

#[derive(Clone, Copy, Default)]
struct BlockRules {
    ignored: bool,
    carver_replaceable: bool,
    unmovable: bool,
    water_block: bool,
    lava_block: bool,
}

struct Trench<'a> {
    states: &'a States,
    rules: HashMap<u32, BlockRules>,
    tags: Tags,
    center: [i32; 2],
    radius: f32,
    sea: i32,
    bottom: i32,
}

impl Trench<'_> {
    fn rules(&mut self, state: u32) -> BlockRules {
        *self.rules.entry(state).or_insert_with(|| {
            let Some(id) = super::block_id(state) else {
                return BlockRules::default();
            };
            let has = |tag| self.tags.contains("block", tag, &id);
            BlockRules {
                ignored: has("alexscaves:trench_generation_ignores"),
                carver_replaceable: has("minecraft:overworld_carver_replaceables"),
                unmovable: has("alexscaves:unmovable"),
                water_block: id == "minecraft:water",
                lava_block: id == "minecraft:lava",
            }
        })
    }

    fn seafloor(&mut self, piece: &Piece<'_>, x: i32, z: i32, frozen: bool) -> Option<i32> {
        let mut y = piece.ocean_floor(x, z)?;
        while y >= self.bottom {
            let cell = piece.terrain(Pos { x, y, z })?;
            let rules = self.rules(cell.state);
            if !(cell.air
                || cell.water
                || cell.lava
                || rules.ignored
                || frozen && y > self.sea - 5 && rules.carver_replaceable)
            {
                break;
            }
            y -= 1;
        }
        Some(y)
    }

    fn replace(&self, piece: &mut Piece<'_>, pos: Pos, state: u32) {
        if let Some(old) = piece.read(pos).filter(|&old| old != state) {
            piece.replace(pos, old, state);
        }
    }

    fn dig_column(&mut self, piece: &mut Piece<'_>, x: i32, z: i32, floor: i32) -> Option<i32> {
        let column = Column::new(self, x, z, floor);
        let bottom = (self.bottom as f32
            + 2.0
            + (1.0 + surface_noise_2d([x - 800, z - 212], 20.0)) * 5.0) as i32;
        let mut first_solid = None;
        for y in (bottom..=(floor + 3).min(self.sea - 2)).rev() {
            let pos = Pos { x, y, z };
            if !column.digs(y) {
                continue;
            }
            if column.seamount.blocks(y) {
                if piece
                    .read(pos)
                    .is_some_and(|state| state != self.states.bedrock)
                {
                    self.replace(piece, pos, self.states.tuff);
                }
            } else {
                first_solid = Some(y - 1);
                self.replace(piece, pos, self.states.water);
            }
        }
        first_solid
    }

    fn decorate(&mut self, piece: &mut Piece<'_>, pos: Pos, mount: Seamount) {
        if pos.y >= self.sea - 32 || mount.blocks(pos.y) {
            return;
        }
        self.replace(piece, pos, self.states.muck);
        let mut below = pos;
        let mut depth = 0;
        while depth < 1 + piece.next_int(2).unwrap_or_default() {
            below.y -= 1;
            let Some(cell) = piece.terrain(below) else {
                break;
            };
            let rules = self.rules(cell.state);
            if rules.unmovable || rules.ignored {
                break;
            }
            let replace = if cell.lava {
                self.states.deepslate
            } else {
                self.states.muck
            };
            self.replace(piece, below, replace);
            depth += 1;
        }
    }

    fn wall(&mut self, piece: &mut Piece<'_>, floor: i32, pos: Pos, column: &Column) {
        let Some(cell) = piece.terrain(pos) else {
            return;
        };
        if column.digs(pos.y) || self.rules(cell.state).ignored || self.source_water(cell) {
            return;
        }
        let mut hit_mount = false;
        for y in self.bottom + 2..floor - 1 {
            let wall = Pos { y, ..pos };
            let blocks = column.seamount.blocks(y);
            let Some(cell) = piece.terrain(wall) else {
                continue;
            };
            let rules = self.rules(cell.state);
            if !(cell.state == self.states.bedrock
                || (hit_mount && self.source_water(cell))
                || rules.ignored
                || blocks)
            {
                let jitter = piece.next_int(2).unwrap_or_default();
                let depth = floor - y;
                let next = if rules.lava_block {
                    self.states.magma
                } else if depth > 12 + jitter {
                    self.states.abyssmarine
                } else if depth > 5 + jitter || y < 0 {
                    self.states.deepslate
                } else {
                    self.states.stone
                };
                self.replace(piece, wall, next);
            }
            hit_mount |= blocks;
        }
    }
    fn source_water(&mut self, cell: StructureTerrainCell) -> bool {
        // A waterlogged block's water is also a source in the release.
        cell.state == self.states.water || cell.water && !self.rules(cell.state).water_block
    }
}

struct Column {
    radial: f64,
    radius_sq: f64,
    sea: i32,
    seafloor: i32,
    sea_depth_factor: f32,
    deep_noise: f32,
    edge_noise: f32,
    seamount: Seamount,
}

impl Column {
    fn new(trench: &Trench<'_>, x: i32, z: i32, seafloor: i32) -> Self {
        let [cx, cz] = trench.center;
        let young = surface_noise_2d([x, z], 30.0);
        let old = surface_noise_2d([x + 1000, z - 1000], 100.0);
        let radius_scale = 0.8 + 0.2 * (1.0 + young + old) * 0.5;
        Self {
            // Vec3i.distToLowCornerSqr(center.x, cursor.y - 1, center.z).
            radial: f64::from(x - cx).powi(2) + f64::from(z - cz).powi(2) + 1.0,
            radius_sq: f64::from(radius_scale * trench.radius * trench.radius),
            sea: trench.sea,
            seafloor,
            sea_depth_factor: smooth_min((trench.sea - seafloor) as f32 / 120.0, 1.0, 0.2),
            deep_noise: 0.6 * surface_noise([x, 0, z], 100.0),
            edge_noise: 0.25 * surface_noise([x - 450, 0, z + 450], 300.0),
            seamount: Seamount::new(x, z),
        }
    }

    fn digs(&self, y: i32) -> bool {
        if y < TRENCH_BOTTOM || y > self.sea || self.seafloor >= self.sea - 3 {
            return false;
        }
        let vertical = smooth_min((y - TRENCH_BOTTOM) as f32 / 50.0 - 0.1, 1.0, 0.2);
        let depth = smooth_min(
            self.sea_depth_factor * (vertical - self.deep_noise) - self.edge_noise,
            0.9,
            0.2,
        ) - self.edge_noise;
        let margin = self.radius_sq - self.radial;
        let taper = if margin > 0.0 && margin <= 100.0 {
            (margin / 100.0) as f32
        } else {
            1.0
        };
        self.radial <= f64::from(depth) * f64::from(taper) * self.radius_sq
    }
}

#[derive(Clone, Copy)]
struct Seamount {
    height: f32,
    body: f32,
}

impl Seamount {
    fn new(x: i32, z: i32) -> Self {
        Self {
            height: 20.0
                + 10.0 * surface_noise([x - 440, 0, z + 412], 30.0)
                + 3.0 * surface_noise([x - 110, 0, z + 110], 10.0),
            body: surface_noise([x, 0, z], 50.0)
                + 0.2 * surface_noise([x - 440, 0, z + 412], 11.0)
                + 0.3 * surface_noise([x - 100, 0, z - 400], 100.0)
                - 0.1,
        }
    }

    fn blocks(self, y: i32) -> bool {
        let taper = (self.height - (y - TRENCH_BOTTOM) as f32) / (self.height + 15.0);
        self.body >= 0.4 * (1.0 - taper).max(0.0)
    }
}

pub(super) fn carve(piece: &mut Piece<'_>, context: PieceContext<'_>) {
    let Ok(&[1, bytes @ ..]) = <&[u8; PAYLOAD_SIZE]>::try_from(context.payload) else {
        return;
    };
    let ([cx, cz, radius, sea], [f0, f1]) = bytes.as_chunks::<4>() else {
        return;
    };
    let [cx, cz, radius, sea] = [*cx, *cz, *radius, *sea].map(i32::from_le_bytes);
    let frozen_bits = u16::from_le_bytes([*f0, *f1]);
    let (Some(states), Ok(tags)) = (states(), tags::require()) else {
        return;
    };
    let [min, max] = context.bounds;
    let [chunk_min, chunk_max] = context.chunk_bounds;
    let mut trench = Trench {
        states,
        tags,
        rules: HashMap::new(),
        center: [cx, cz],
        radius: radius as f32,
        sea,
        bottom: min.y,
    };
    let mut flooded_chunk = false;
    for x in min.x.max(chunk_min.x)..=max.x.min(chunk_max.x) {
        for z in min.z.max(chunk_min.z)..=max.z.min(chunk_max.z) {
            let bit = ((x - min.x) >> 2) * 4 + ((z - min.z) >> 2);
            let frozen = frozen_bits & (1 << bit) != 0;
            let Some(floor) = trench.seafloor(piece, x, z, frozen) else {
                continue;
            };
            let Some(y) = trench.dig_column(piece, x, z, floor) else {
                continue;
            };
            flooded_chunk = true;
            trench.decorate(piece, Pos { x, y, z }, Seamount::new(x, z));
            for [dx, dz] in WALLS {
                let (x, z) = (x + dx, z + dz);
                // The shared piece ABI only writes to its active chunk.
                if (chunk_min.x..=chunk_max.x).contains(&x)
                    && (chunk_min.z..=chunk_max.z).contains(&z)
                {
                    let wall = Column::new(&trench, x, z, floor);
                    trench.wall(piece, floor, Pos { x, y: CENTER_Y, z }, &wall);
                }
            }
        }
    }
    if flooded_chunk {
        piece.fill_biome_sections(chunk_min.y, sea - 16 - 8, BIOME);
    }
}
