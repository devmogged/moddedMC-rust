use moddedmc_api::{Pos, content::World, worldgen_lookup::WorldgenLookup};

const COLUMNS_PER_TICK: usize = 16;
const MAX_BIOME_BATCH: usize = 256;
const WORLD_LIMIT: u32 = 30_000_000;

#[derive(Clone, Copy)]
enum Direction {
    Center,
    North,
    East,
    South,
    West,
}

impl Direction {
    fn next(self) -> Self {
        match self {
            Self::Center | Self::West => Self::North,
            Self::North => Self::East,
            Self::East => Self::South,
            Self::South => Self::West,
        }
    }

    fn move_column(self, pos: &mut [i32; 2], step: i32) {
        match self {
            Self::Center => {}
            Self::North => pos[1] -= step,
            Self::East => pos[0] += step,
            Self::South => pos[1] += step,
            Self::West => pos[0] -= step,
        }
    }
}

pub(super) struct Search {
    origin: Pos,
    column: [i32; 2],
    direction: Direction,
    leg_length: usize,
    leg_samples: usize,
    attempts: usize,
    max_attempts: usize,
    step: i32,
}

pub(super) enum Result {
    Pending,
    Found(Pos),
    Exhausted(i32),
    Unavailable,
}

impl Search {
    pub(super) fn new(origin: Pos, max_attempts: usize, step: i32) -> Self {
        Self {
            origin,
            column: [origin.x, origin.z],
            direction: Direction::Center,
            leg_length: 1,
            leg_samples: 0,
            attempts: 0,
            max_attempts,
            step,
        }
    }

    fn next_column(&mut self) -> [i32; 2] {
        self.direction.move_column(&mut self.column, self.step);
        self.attempts += 1;
        self.leg_samples += 1;
        if self.leg_samples == self.leg_length {
            if !matches!(self.direction, Direction::Center) {
                self.leg_length += 1;
            }
            self.direction = self.direction.next();
            self.leg_samples = 0;
        }
        self.column
    }

    pub(super) fn advance(
        &mut self,
        lookup: WorldgenLookup,
        world: World<'_>,
        current_y: i32,
        target: &str,
    ) -> Result {
        let Some((bottom, top)) = lookup.height_bounds(world) else {
            return Result::Unavailable;
        };
        let heights = search_heights(current_y, bottom + 1, top, self.step);
        let count = COLUMNS_PER_TICK.min(self.max_attempts - self.attempts);
        if !heights.is_empty() {
            let mut samples = Vec::with_capacity(count * heights.len());
            for _ in 0..count {
                let [x, z] = self.next_column();
                if x.unsigned_abs() <= WORLD_LIMIT && z.unsigned_abs() <= WORLD_LIMIT {
                    samples.extend(heights.iter().map(|&y| Pos { x, y, z }));
                }
            }
            let batch_size = (MAX_BIOME_BATCH / heights.len()) * heights.len();
            if batch_size == 0 {
                return Result::Unavailable;
            }
            for batch in samples.chunks(batch_size) {
                let quart = batch.iter().copied().map(to_quart).collect::<Vec<_>>();
                let Some(biomes) = lookup.noise_biomes(world, &quart) else {
                    return Result::Unavailable;
                };
                for (index, biome) in biomes.iter().enumerate() {
                    if biome != target {
                        continue;
                    }
                    // The worker keeps the last matching height in the first matching column.
                    let pos = batch[index];
                    let last = biomes[index..]
                        .iter()
                        .zip(&batch[index..])
                        .take_while(|(_, p)| p.x == pos.x && p.z == pos.z)
                        .filter(|(biome, _)| *biome == target)
                        .map(|(_, p)| *p)
                        .last();
                    return Result::Found(last.unwrap_or(pos));
                }
            }
        } else {
            for _ in 0..count {
                self.next_column();
            }
        }
        if self.attempts == self.max_attempts {
            let [x, z] = self.column;
            Result::Exhausted(
                f64::from(x - self.origin.x).hypot(f64::from(z - self.origin.z)) as i32,
            )
        } else {
            Result::Pending
        }
    }
}

fn search_heights(y: i32, min: i32, max: i32, step: i32) -> Vec<i32> {
    if !(min..=max).contains(&y) {
        return Vec::new();
    }
    let mut heights = vec![y];
    let mut rise = i64::from(y) + i64::from(step);
    let mut drop = i64::from(y) - i64::from(step);
    while rise <= i64::from(max) || drop >= i64::from(min) {
        if rise <= i64::from(max) {
            heights.push(rise as i32);
            rise += i64::from(step);
        }
        if drop >= i64::from(min) {
            heights.push(drop as i32);
            drop -= i64::from(step);
        }
    }
    heights
}

pub(super) const fn to_quart(pos: Pos) -> Pos {
    Pos {
        x: pos.x >> 2,
        y: pos.y >> 2,
        z: pos.z >> 2,
    }
}
