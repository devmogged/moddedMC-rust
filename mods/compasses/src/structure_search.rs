//! Resumable single-target Explorer's Compass search.
use moddedmc_api::{Pos, worldgen_lookup::Lookup};

// Count cheap distance-only entries in batches while making at most one
// potentially expensive structure-start request per advance.
const RING_ENTRIES_PER_ADVANCE: usize = 64;

#[derive(Debug)]
struct Ring {
    radius: i32,
    x: i32,
    z: i32,
}

impl Ring {
    fn new() -> Self {
        Self {
            radius: 0,
            x: 0,
            z: 0,
        }
    }
    fn current(&self) -> (i32, i32) {
        (self.x, self.z)
    }
    fn next(&mut self) {
        if self.z < self.radius {
            if self.x.abs() == self.radius {
                self.z += 1;
            } else {
                self.z = self.radius;
            }
        } else if self.x < self.radius {
            self.x += 1;
            self.z = -self.radius;
        } else {
            self.radius += 1;
            self.x = -self.radius;
            self.z = -self.radius;
        }
    }
}

#[derive(Debug)]
pub struct Search {
    origin: Pos,
    previous: Vec<Pos>,
    placements: Vec<(u32, i32)>,
    index: usize,
    ring: Ring,
    spread_candidate: Option<Pos>,
    concentric: Option<Vec<Pos>>,
    closest: Option<(i64, Pos)>,
    found: Option<Pos>,
    cursor: usize,
    samples: u32,
    last_distance_sq: i64,
    furthest_distance_sq: i64,
    max_radius: i32,
    max_samples: u32,
}

pub trait Resolver {
    fn candidate(&mut self, placement: u32, x: i32, z: i32) -> Option<Pos>;
    fn rings(&mut self, placement: u32) -> Lookup<Vec<Pos>>;
    fn start(&mut self, placement: u32, x: i32, z: i32) -> Lookup<Pos>;
    /// Called only for a non-ignored start that becomes the worker's best match.
    fn accept(&mut self, _position: Pos) {}
}

impl Search {
    pub fn with_limits(
        origin: Pos,
        previous: Vec<Pos>,
        placements: Vec<(u32, i32)>,
        max_radius: i32,
        max_samples: u32,
    ) -> Self {
        Self {
            origin,
            previous,
            placements,
            index: 0,
            ring: Ring::new(),
            spread_candidate: None,
            concentric: None,
            closest: None,
            found: None,
            cursor: 0,
            samples: 0,
            last_distance_sq: 0,
            furthest_distance_sq: 0,
            max_radius,
            max_samples,
        }
    }

    fn next_placement(&mut self) {
        self.index += 1;
        if self.index == self.placements.len() {
            // Retain the final worker's sample/radius totals until discarded.
            return;
        }
        self.ring = Ring::new();
        self.spread_candidate = None;
        self.concentric = None;
        self.closest = None;
        self.cursor = 0;
        self.samples = 0;
        self.last_distance_sq = 0;
        self.furthest_distance_sq = 0;
    }

    /// The source updates the held compass only when crossing a new radius threshold.
    pub fn progress(&self) -> (u32, Option<i32>) {
        (
            self.samples,
            Some(distance_blocks(self.furthest_distance_sq)),
        )
    }

    /// Exhaustion records the last scanned position, including for concentric rings.
    pub fn failure_progress(&self) -> (u32, Option<i32>) {
        (self.samples, Some(distance_blocks(self.last_distance_sq)))
    }

    pub fn advance(&mut self, resolver: &mut impl Resolver) -> Lookup<Pos> {
        if let Some(pos) = self.found {
            return Lookup::Found(pos);
        }
        let Some(&(placement, spacing)) = self.placements.get(self.index) else {
            return Lookup::Absent;
        };
        if self.max_radius <= 0
            || self.samples >= self.max_samples
            || (spacing != 0 && distance_blocks(self.last_distance_sq) >= self.max_radius)
        {
            self.next_placement();
            return Lookup::Pending;
        }
        if spacing == 0 {
            if self.concentric.is_none() {
                match resolver.rings(placement) {
                    Lookup::Found(chunks) => {
                        self.concentric = Some(chunks);
                    }
                    Lookup::Pending => return Lookup::Pending,
                    Lookup::Absent => {
                        self.next_placement();
                        return Lookup::Pending;
                    }
                    Lookup::Unavailable => return Lookup::Unavailable,
                }
            }
            let chunks = self.concentric.as_ref().unwrap();
            if self.cursor >= chunks.len() {
                self.next_placement();
                return Lookup::Pending;
            }
            // Java visits the original ring order and counts every entry,
            // even when a farther/equidistant chunk needs no start lookup.
            let mut queried = false;
            for _ in 0..RING_ENTRIES_PER_ADVANCE {
                let candidate = chunks[self.cursor];
                let distance = distance_sq(self.origin, candidate);
                if self.closest.is_none_or(|(best, _)| distance < best) {
                    if queried {
                        return Lookup::Pending;
                    }
                    queried = true;
                    match resolver.start(placement, candidate.x, candidate.z) {
                        Lookup::Pending => return Lookup::Pending,
                        Lookup::Unavailable => return Lookup::Unavailable,
                        Lookup::Found(pos) if !self.previous.contains(&pos) => {
                            self.closest = Some((distance, pos));
                            resolver.accept(pos);
                        }
                        _ => {}
                    }
                }
                self.samples += 1;
                self.cursor += 1;
                self.last_distance_sq = distance;
                self.furthest_distance_sq = self.furthest_distance_sq.max(distance);
                if self.samples >= self.max_samples || self.cursor == chunks.len() {
                    if let Some((_, pos)) = self.closest {
                        self.found = Some(pos);
                        return Lookup::Found(pos);
                    }
                    return Lookup::Pending;
                }
            }
            return Lookup::Pending;
        }
        let candidate = if let Some(candidate) = self.spread_candidate {
            candidate
        } else {
            let (x, z) = self.ring.current();
            let Some(x) = x
                .checked_mul(spacing)
                .and_then(|x| x.checked_add(self.origin.x >> 4))
            else {
                return Lookup::Unavailable;
            };
            let Some(z) = z
                .checked_mul(spacing)
                .and_then(|z| z.checked_add(self.origin.z >> 4))
            else {
                return Lookup::Unavailable;
            };
            let Some(candidate) = resolver.candidate(placement, x, z) else {
                return Lookup::Unavailable;
            };
            self.spread_candidate = Some(candidate);
            candidate
        };
        let found = match resolver.start(placement, candidate.x, candidate.z) {
            Lookup::Pending => return Lookup::Pending,
            Lookup::Unavailable => return Lookup::Unavailable,
            Lookup::Found(pos) if !self.previous.contains(&pos) => Some(pos),
            _ => None,
        };
        self.samples += 1;
        self.spread_candidate = None;
        let distance = distance_sq(self.origin, candidate);
        self.last_distance_sq = distance;
        self.furthest_distance_sq = self.furthest_distance_sq.max(distance);
        self.ring.next();
        if let Some(pos) = found {
            self.found = Some(pos);
            resolver.accept(pos);
            return Lookup::Found(pos);
        }
        Lookup::Pending
    }
}

fn distance_blocks(distance_sq: i64) -> i32 {
    // StructureUtils.getHorizontalDistanceToLocation uses Mth.sqrt(float)
    // followed by truncation to an integer.
    (distance_sq as f32).sqrt() as i32
}

fn distance_sq(origin: Pos, chunk: Pos) -> i64 {
    let dx = i64::from(chunk.x) * 16 + 8 - i64::from(origin.x);
    let dz = i64::from(chunk.z) * 16 + 8 - i64::from(origin.z);
    dx.saturating_mul(dx).saturating_add(dz.saturating_mul(dz))
}
