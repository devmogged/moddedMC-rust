use moddedmc_api::{Pos, content::World, worldgen_lookup::WorldgenLookup};

const SEARCH_STEP: i32 = 64;
const SEARCH_ATTEMPTS: usize = 128_000;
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

    fn move_column(self, pos: &mut [i32; 2]) {
        match self {
            Self::Center => {}
            Self::North => pos[1] -= SEARCH_STEP,
            Self::East => pos[0] += SEARCH_STEP,
            Self::South => pos[1] += SEARCH_STEP,
            Self::West => pos[0] -= SEARCH_STEP,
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
}

pub(super) enum Result {
    Pending,
    Found(Pos),
    Exhausted(i32),
    Unavailable,
}

impl Search {
    pub(super) fn new(origin: Pos) -> Self {
        Self {
            origin,
            column: [origin.x, origin.z],
            direction: Direction::Center,
            leg_length: 1,
            leg_samples: 0,
            attempts: 0,
        }
    }

    fn next_column(&mut self) -> [i32; 2] {
        self.direction.move_column(&mut self.column);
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
        let heights = search_heights(current_y, bottom + 1, top);
        let count = COLUMNS_PER_TICK.min(SEARCH_ATTEMPTS - self.attempts);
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
        if self.attempts == SEARCH_ATTEMPTS {
            let [x, z] = self.column;
            Result::Exhausted(
                f64::from(x - self.origin.x).hypot(f64::from(z - self.origin.z)) as i32,
            )
        } else {
            Result::Pending
        }
    }
}

fn search_heights(y: i32, min: i32, max: i32) -> Vec<i32> {
    if !(min..=max).contains(&y) {
        return Vec::new();
    }
    let mut heights = vec![y];
    let mut rise = i64::from(y) + i64::from(SEARCH_STEP);
    let mut drop = i64::from(y) - i64::from(SEARCH_STEP);
    while rise <= i64::from(max) || drop >= i64::from(min) {
        if rise <= i64::from(max) {
            heights.push(rise as i32);
            rise += i64::from(SEARCH_STEP);
        }
        if drop >= i64::from(min) {
            heights.push(drop as i32);
            drop -= i64::from(SEARCH_STEP);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_spiral_expands_after_each_leg() {
        let mut search = Search::new(Pos { x: -1, y: 0, z: 2 });
        assert_eq!(
            std::array::from_fn::<_, 9, _>(|_| search.next_column()),
            [
                [-1, 2],
                [-1, -62],
                [63, -62],
                [127, -62],
                [127, 2],
                [127, 66],
                [127, 130],
                [63, 130],
                [-1, 130],
            ],
        );
    }

    #[test]
    fn heights_sample_up_before_down_and_continue_at_the_limit() {
        assert_eq!(search_heights(63, -63, 320), [63, 127, -1, 191, 255, 319]);
    }
}
